#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use semver::Version;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const SKILL: &[u8] = include_bytes!("../../../SKILL.md");
const RELEASE_SKILL: &[u8] = b"fixture release skill\n";

struct Fixture {
    _temp: TempDir,
    home: PathBuf,
    bin: PathBuf,
    skill: PathBuf,
    next: Version,
    release: Value,
}

impl Fixture {
    fn new() -> Self {
        let temp = TempDir::new().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let bin = home.join(".local/bin/welink");
        let skill = home.join(".agents/skills/welink/SKILL.md");
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::create_dir_all(skill.parent().unwrap()).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_welink"), &bin).unwrap();
        fs::write(&skill, SKILL).unwrap();
        let gh = home.join("gh");
        fs::write(
            &gh,
            r#"#!/bin/sh
for route in "$@"; do :; done
case "$route" in
    repos/lichen-zeng/welink/releases/latest) exec /bin/cat "$HOME/release.json" ;;
    repos/lichen-zeng/welink/releases/assets/42) exec /bin/cat "$HOME/package.tar.gz" ;;
    *) exit 3 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(gh, fs::Permissions::from_mode(0o755)).unwrap();
        let mut next = Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        next.patch += 1;
        fs::write(
            home.join("welink"),
            format!("#!/bin/sh\necho 'welink {next}'\n"),
        )
        .unwrap();
        fs::write(home.join("SKILL.md"), RELEASE_SKILL).unwrap();
        assert!(Command::new("/usr/bin/tar")
            .current_dir(&home)
            .args(["-czf", "package.tar.gz", "welink", "SKILL.md"])
            .env("COPYFILE_DISABLE", "1")
            .status()
            .unwrap()
            .success());
        let archive = fs::read(home.join("package.tar.gz")).unwrap();
        let release = json!({
            "tag_name":format!("v{next}"), "draft":false, "prerelease":false,
            "assets":[{"id":42, "name":format!("welink-v{next}-macos-arm64.tar.gz"),
                       "size":archive.len(), "digest":format!("sha256:{:x}", Sha256::digest(archive))}]
        });
        Self {
            _temp: temp,
            home,
            bin,
            skill,
            next,
            release,
        }
    }

    fn update(&self, args: &[&str]) -> Output {
        fs::write(self.home.join("release.json"), self.release.to_string()).unwrap();
        Command::new(&self.bin)
            .arg("update")
            .args(args)
            .env("HOME", &self.home)
            .env_remove("SUDO_USER")
            .env(
                "PATH",
                std::env::join_paths([
                    self.home.as_path(),
                    Path::new("/usr/bin"),
                    Path::new("/bin"),
                ])
                .unwrap(),
            )
            .output()
            .unwrap()
    }

    fn version(&self) -> Version {
        let out = Command::new(&self.bin).arg("--version").output().unwrap();
        assert!(out.status.success());
        Version::parse(
            std::str::from_utf8(&out.stdout)
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap(),
        )
        .unwrap()
    }
}

#[test]
fn check_then_install_updates_the_executable_and_its_official_skill() {
    let f = Fixture::new();
    let check = f.update(&["--check"]);
    assert!(check.status.success());
    assert!(String::from_utf8(check.stdout)
        .unwrap()
        .contains(&f.next.to_string()));
    assert_eq!(f.version().to_string(), env!("CARGO_PKG_VERSION"));
    assert_eq!(fs::read(&f.skill).unwrap(), SKILL);

    let update = f.update(&[]);
    assert!(
        update.status.success(),
        "{}",
        String::from_utf8_lossy(&update.stderr)
    );
    assert_eq!(f.version(), f.next);
    assert_eq!(fs::read(&f.skill).unwrap(), RELEASE_SKILL);
}

#[test]
fn custom_and_symlinked_skills_survive_replacement() {
    for linked in [false, true] {
        let f = Fixture::new();
        if linked {
            fs::remove_file(&f.skill).unwrap();
            let target = f.home.join("my-skill");
            fs::write(&target, SKILL).unwrap();
            symlink(target, &f.skill).unwrap();
        } else {
            fs::write(&f.skill, b"edited").unwrap();
        }
        assert!(f.update(&[]).status.success());
        assert_eq!(f.version(), f.next);
        assert_eq!(f.skill.is_symlink(), linked);
        assert_eq!(
            fs::read(&f.skill).unwrap(),
            if linked { SKILL } else { b"edited" }
        );
    }
}

#[test]
fn same_or_older_release_never_downloads_an_asset() {
    let mut f = Fixture::new();
    for version in [env!("CARGO_PKG_VERSION"), "0.0.0"] {
        f.release["tag_name"] = json!(format!("v{version}"));
        f.release["assets"] = json!([]);
        assert!(f.update(&[]).status.success());
        assert_eq!(f.version().to_string(), env!("CARGO_PKG_VERSION"));
    }
}

#[test]
fn invalid_releases_preserve_the_installed_pair() {
    let mut f = Fixture::new();
    let valid = f.release.clone();
    for issue in ["prerelease", "missing", "digest", "size", "version"] {
        f.release = valid.clone();
        match issue {
            "prerelease" => f.release["prerelease"] = json!(true),
            "missing" => f.release["assets"] = json!([]),
            "digest" => {
                f.release["assets"][0]["digest"] = json!(format!("sha256:{}", "00".repeat(32)))
            }
            "size" => f.release["assets"][0]["size"] = json!(1),
            "version" => {
                let mut wrong = f.next.clone();
                wrong.patch += 1;
                f.release["tag_name"] = json!(format!("v{wrong}"));
                f.release["assets"][0]["name"] =
                    json!(format!("welink-v{wrong}-macos-arm64.tar.gz"));
            }
            _ => unreachable!(),
        }
        assert!(!f.update(&[]).status.success(), "{issue}");
        assert_eq!(
            f.version().to_string(),
            env!("CARGO_PKG_VERSION"),
            "{issue}"
        );
        assert_eq!(fs::read(&f.skill).unwrap(), SKILL, "{issue}");
    }
}
