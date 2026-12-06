use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::{NamedTempFile, TempDir};
use wx_paths::AppPaths;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const REPO: &str = "repos/lichen-zeng/welink";
const BUNDLED_SKILL: &[u8] = include_bytes!("../../../../SKILL.md");

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    digest: Option<String>,
}

impl Release {
    fn version(&self) -> Result<Version> {
        let tag = self
            .tag_name
            .strip_prefix('v')
            .ok_or("invalid release tag")?;
        let version = Version::parse(tag)?;
        if self.draft || self.prerelease || !version.pre.is_empty() {
            return Err("GitHub did not return a stable release".into());
        }
        Ok(version)
    }

    fn mac_asset(&self) -> Result<&Asset> {
        let name = format!("welink-{}-macos-arm64.tar.gz", self.tag_name);
        self.assets
            .iter()
            .find(|asset| asset.name == name)
            .ok_or_else(|| format!("release is missing {name}").into())
    }
}

// Let gh handle its own credentials. An installation without gh can use the
// GitHub API directly, anonymously for public releases or with an explicit token.
enum GitHub {
    Cli,
    Http(ureq::Agent),
}

fn gh_api(endpoint: &str, accept: &str) -> Command {
    let mut cmd = Command::new("gh");
    cmd.args([
        "api",
        "--hostname",
        "github.com",
        "-H",
        &format!("Accept: {accept}"),
        &format!("{REPO}/{endpoint}"),
    ])
    .env("GH_PROMPT_DISABLED", "1")
    .env("GH_NO_UPDATE_NOTIFIER", "1")
    .stdin(Stdio::null());
    cmd
}

fn api_get(agent: &ureq::Agent, endpoint: &str, accept: &str) -> Result<ureq::Response> {
    let mut request = agent
        .get(&format!("https://api.github.com/{REPO}/{endpoint}"))
        .set("Accept", accept);
    if let Some(token) = ["GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|v| !v.is_empty())
    {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    request.call().map_err(|err| match err {
        ureq::Error::Status(code, _) => format!(
            "GitHub returned HTTP {code}. For a private release, sign in with gh or supply GH_TOKEN with repository contents read access."
        ).into(),
        ureq::Error::Transport(err) => format!("GitHub connection failed ({:?})", err.kind()).into(),
    })
}

impl GitHub {
    fn latest() -> Result<(Self, Release)> {
        if let Ok(output) = gh_api("releases/latest", "application/vnd.github+json").output() {
            if output.status.success() {
                return Ok((Self::Cli, serde_json::from_slice(&output.stdout)?));
            }
        }
        let agent = ureq::AgentBuilder::new()
            .https_only(true)
            .try_proxy_from_env(true)
            .redirect_auth_headers(ureq::RedirectAuthHeaders::Never)
            .timeout_connect(Duration::from_secs(10))
            .timeout(Duration::from_secs(180))
            .user_agent(concat!("welink/", env!("CARGO_PKG_VERSION")))
            .build();
        let release =
            api_get(&agent, "releases/latest", "application/vnd.github+json")?.into_json()?;
        Ok((Self::Http(agent), release))
    }

    fn download(&self, asset: &Asset, path: &Path) -> Result<()> {
        let expected = asset
            .digest
            .as_deref()
            .and_then(|s| s.strip_prefix("sha256:"))
            .and_then(|hex| hex::decode(hex).ok())
            .filter(|digest| digest.len() == 32)
            .ok_or("release asset has no valid SHA-256 digest")?;
        let endpoint = format!("releases/assets/{}", asset.id);
        let mut file = File::create(path)?;
        match self {
            Self::Cli => {
                let status = gh_api(&endpoint, "application/octet-stream")
                    .stdout(file)
                    .status()?;
                if !status.success() {
                    return Err(format!("GitHub asset download failed ({status})").into());
                }
            }
            Self::Http(agent) => {
                let response = api_get(agent, &endpoint, "application/octet-stream")?;
                io::copy(
                    &mut response.into_reader().take(asset.size.saturating_add(1)),
                    &mut file,
                )?;
            }
        }
        let mut file = File::open(path)?;
        if file.metadata()?.len() != asset.size {
            return Err("downloaded release size does not match GitHub".into());
        }
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash)?;
        if hash.finalize()[..] != expected[..] {
            return Err("downloaded release failed SHA-256 verification".into());
        }
        Ok(())
    }
}

fn executable_version(path: &Path) -> Result<Version> {
    let out = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .output()?;
    if out.status.success() {
        let mut words = std::str::from_utf8(&out.stdout)?.split_whitespace();
        if words.next() == Some("welink") {
            if let Some(value) = words.next() {
                return Ok(Version::parse(value)?);
            }
        }
    }
    Err("could not verify the version of the WeLink executable".into())
}

fn extract(archive: &Path, member: &str, to: &File) -> Result<()> {
    // Extract only the requested member to an already opened regular file.
    let status = Command::new("/usr/bin/tar")
        .arg("-xzOf")
        .arg(archive)
        .arg(member)
        .stdin(Stdio::null())
        .stdout(to.try_clone()?)
        .status()?;
    if !status.success() {
        return Err(format!("could not read {member} from the release").into());
    }
    to.sync_all()?;
    Ok(())
}

struct SkillUpdate {
    path: PathBuf,
    new: NamedTempFile,
    old: NamedTempFile,
}

impl SkillUpdate {
    fn stage(home: &Path, archive: &Path) -> Result<Option<Self>> {
        let dir = home.join(".agents/skills/welink");
        let path = dir.join("SKILL.md");
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(meta) if !meta.is_file() || dir.canonicalize()? != dir => {
                eprintln!("Keeping the linked WeLink Skill at {}", path.display());
                return Ok(None);
            }
            Ok(_) => {}
        }
        let current = fs::read(&path)?;
        if current != BUNDLED_SKILL {
            eprintln!(
                "Keeping the locally edited WeLink Skill at {}",
                path.display()
            );
            return Ok(None);
        }
        let mut new = NamedTempFile::new_in(&dir)?;
        extract(archive, "SKILL.md", new.as_file())?;
        if current == fs::read(new.path())? {
            return Ok(None);
        }
        let mut old = NamedTempFile::new_in(&dir)?;
        old.write_all(&current)?;
        old.as_file().sync_all()?;
        let perms = fs::metadata(&path)?.permissions();
        new.as_file_mut().set_permissions(perms.clone())?;
        old.as_file().set_permissions(perms)?;
        Ok(Some(Self { path, new, old }))
    }
}

pub(crate) fn cmd_update(check: bool) -> Result<()> {
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let (source, release) = GitHub::latest()?;
    let latest = release.version()?;
    if current.cmp_precedence(&latest).is_ge() {
        println!("WeLink {current} is up to date (latest stable: {latest}).");
        return Ok(());
    }
    if check {
        println!("WeLink {current} → {latest}. Run `welink update` to install.");
        return Ok(());
    }
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return Err("prebuilt updates are available for macOS arm64".into());
    }
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = exe.parent().ok_or("executable has no parent directory")?;
    let stage = TempDir::new_in(dir)?;
    let archive = stage.path().join("release.tar.gz");
    let staged_exe = stage.path().join("welink");
    println!("Downloading WeLink {latest}…");
    source.download(release.mac_asset()?, &archive)?;
    {
        let file = File::create(&staged_exe)?;
        extract(&archive, "welink", &file)?;
        let mode = fs::metadata(&exe)?.permissions().mode() & 0o777;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    if executable_version(&staged_exe)? != latest {
        return Err("verified archive contains the wrong WeLink version".into());
    }

    // Lock a stable inode across renames. Another updater may have won during the download.
    let lock = File::open(dir)?;
    lock.lock()?;
    let installed = executable_version(&exe)?;
    if installed.cmp_precedence(&latest).is_ge() {
        println!("WeLink {installed} is already installed.");
        return Ok(());
    }
    if installed != current {
        return Err(
            "the installed executable changed during the download. Run welink update again".into(),
        );
    }

    let paths = AppPaths::new()?;
    let default_install = paths
        .home()
        .join(".local/bin/welink")
        .canonicalize()
        .ok()
        .as_deref()
        == Some(&exe);
    let previous = stage.path().join("previous-welink");
    if default_install {
        fs::hard_link(&exe, &previous)?;
    }
    let skill = if default_install {
        SkillUpdate::stage(paths.home(), &archive)?
    } else {
        None
    };
    let mut old_skill = None;
    if let Some(SkillUpdate { path, new, old }) = skill {
        new.persist(&path)?;
        old_skill = Some((path, old));
    }
    if let Err(e) = fs::rename(&staged_exe, &exe) {
        if let Some((path, old)) = old_skill {
            old.persist(path)?;
        }
        return Err(e.into());
    }
    if default_install {
        if let Err(error) = super::server::manager::refresh_after_update(&paths, &exe, &previous) {
            fs::rename(&previous, &exe)?;
            if let Some((path, old)) = old_skill {
                old.persist(path)?;
            }
            return Err(format!("update rolled back: {error}").into());
        }
    }
    println!("Installed WeLink {latest} at {}.", exe.display());
    Ok(())
}
