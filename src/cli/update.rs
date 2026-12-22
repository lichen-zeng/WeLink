//! `welink update`：从 GitHub Release 下载最新正式版并原地替换当前可执行文件。
//!
//! 流程：查询 `releases/latest` → 选出当前平台的发布资产 → 下载到可执行文件所在目录
//! → 核对大小与 GitHub 提供的 SHA-256 → 运行新程序的 `--version` 确认版本号
//! → 停止旧版 daemon → 原子替换。任何一步失败都会放弃更新，旧程序保持不变。
//!
//! 仓库公开，匿名访问即可。若设置了 `GH_TOKEN` / `GITHUB_TOKEN` 或已登录 GitHub CLI（`gh`），
//! 会优先使用它们以避开匿名频率限制，失败时自动回落到匿名访问。

use anyhow::{bail, Context, Result};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::cli::transport;

const REPO: &str = "lichen-zeng/welink";
/// 调试 / fork 用：覆盖发布仓库（格式 owner/name）。
const REPO_ENV: &str = "WELINK_UPDATE_REPO";
const API_BASE: &str = "https://api.github.com";
const JSON_ACCEPT: &str = "application/vnd.github+json";
const BINARY_ACCEPT: &str = "application/octet-stream";
/// 发布资产的大小上限，防止异常响应把磁盘写满。
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
/// 网络请求（连接 / 下载）的最多尝试次数。
const HTTP_ATTEMPTS: u32 = 3;
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    UpToDate,
    Ahead,
    UpdateAvailable,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Status::UpToDate => "up_to_date",
            Status::Ahead => "ahead",
            Status::UpdateAvailable => "update_available",
        }
    }
}

#[derive(Debug, Serialize)]
struct UpdateReport {
    /// up_to_date / ahead / update_available / updated
    status: &'static str,
    current_version: String,
    latest_version: String,
    latest_tag: String,
    release_url: String,
    executable: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    asset: Option<String>,
}

pub fn cmd_update(check: bool, force: bool, json: bool) -> Result<()> {
    // 顶层只打印最外层错误，这里把原因链拼进去，方便排查网络/权限问题。
    run_update(check, force, json).map_err(|err| anyhow::anyhow!("{err:#}"))
}

fn run_update(check: bool, force: bool, json: bool) -> Result<()> {
    let current = current_version()?;
    let exe = current_executable()?;

    if !check && !force && looks_like_cargo_build(&exe) {
        bail!(
            "{} 是源码构建产物。请在源码目录运行 `git pull && cargo build --release` 更新；\
             确认要用发布版覆盖它时，加 --force",
            display_path(&exe)
        );
    }

    if !json {
        eprintln!("正在查询 {} 的最新正式版…", repo());
    }
    let (source, release) = Source::latest_release()?;
    let latest = release_version(&release)?;
    let status = compare(&current, &latest);

    let mut report = UpdateReport {
        status: status.as_str(),
        current_version: current.to_string(),
        latest_version: latest.to_string(),
        latest_tag: release.tag_name.clone(),
        release_url: release.html_url.clone(),
        executable: display_path(&exe),
        asset: platform_asset_name().map(str::to_string),
    };

    if check || (status != Status::UpdateAvailable && !force) {
        print_report(&report, json, check)?;
        return Ok(());
    }

    let asset_name = platform_asset_name().with_context(|| {
        format!(
            "当前平台（{}-{}）没有预编译的发布包，请从 https://github.com/{}/releases 获取，或从源码构建",
            std::env::consts::OS,
            std::env::consts::ARCH,
            repo()
        )
    })?;
    let asset = release
        .assets
        .iter()
        .find(|a| a.name == asset_name)
        .with_context(|| format!("{} 缺少发布资产 {}", release.tag_name, asset_name))?;
    let expected_digest = parse_sha256_digest(asset.digest.as_deref()).with_context(|| {
        format!(
            "发布资产 {} 没有可用的 SHA-256 摘要，为安全起见放弃更新",
            asset.name
        )
    })?;
    if asset.size == 0 || asset.size > MAX_ASSET_BYTES {
        bail!("发布资产 {} 的大小异常（{} 字节）", asset.name, asset.size);
    }

    let exe_dir = exe
        .parent()
        .context("无法确定当前可执行文件所在目录")?
        .to_path_buf();
    let mut staged = StagedFile::create(&exe_dir)?;

    if !json {
        eprintln!(
            "正在下载 {}（{}，{}）…",
            asset.name,
            release.tag_name,
            human_size(asset.size)
        );
    }
    source.download(asset, staged.file_mut())?;
    staged.finish_write()?;
    verify_file(staged.path(), asset.size, &expected_digest)?;
    make_executable(staged.path(), &exe)?;

    let staged_version = binary_version(staged.path())?;
    if staged_version != latest {
        bail!(
            "下载的程序版本为 {}，与发布标签 {} 不一致，已放弃更新",
            staged_version,
            release.tag_name
        );
    }
    if !json {
        eprintln!("已核对 SHA-256 与版本号");
    }

    stop_running_daemon(json);
    install(&mut staged, &exe)?;

    report.status = "updated";
    print_report(&report, json, false)?;
    Ok(())
}

fn print_report(report: &UpdateReport, json: bool, check: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(report)?);
        return Ok(());
    }
    match report.status {
        "updated" => {
            println!(
                "✓ 已更新：welink {} → {}（{}）",
                report.current_version, report.latest_version, report.executable
            );
            println!("下次查询时会自动启动新版本的 welink-daemon。");
        }
        "update_available" => {
            println!(
                "发现新版本：welink {} → {}",
                report.current_version, report.latest_version
            );
            if check {
                println!("运行 `welink update` 即可安装。");
            }
            if !report.release_url.is_empty() {
                println!("发行说明：{}", report.release_url);
            }
        }
        "ahead" => println!(
            "当前版本 {} 比最新正式版 {} 更新，无需更新。",
            report.current_version, report.latest_tag
        ),
        _ => println!(
            "已是最新版本：welink {}（最新正式版 {}）",
            report.current_version, report.latest_tag
        ),
    }
    Ok(())
}

// ── 版本与平台 ─────────────────────────────────────────────

fn current_version() -> Result<Version> {
    Version::parse(env!("CARGO_PKG_VERSION")).context("无法解析当前版本号")
}

fn release_version(release: &Release) -> Result<Version> {
    if release.draft || release.prerelease {
        bail!("GitHub 返回的 {} 不是正式版", release.tag_name);
    }
    let tag = release.tag_name.trim();
    let raw = tag.strip_prefix('v').unwrap_or(tag);
    let version =
        Version::parse(raw).with_context(|| format!("无法解析发布标签 {}", release.tag_name))?;
    if !version.pre.is_empty() {
        bail!("GitHub 返回的 {} 不是正式版", release.tag_name);
    }
    Ok(version)
}

fn compare(current: &Version, latest: &Version) -> Status {
    match current.cmp_precedence(latest) {
        Ordering::Less => Status::UpdateAvailable,
        Ordering::Equal => Status::UpToDate,
        Ordering::Greater => Status::Ahead,
    }
}

fn platform_asset_name() -> Option<&'static str> {
    asset_name_for(std::env::consts::OS, std::env::consts::ARCH)
}

/// 与 `.github/workflows/release.yml` 的 `asset` 矩阵保持一致。
fn asset_name_for(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("welink-macos-arm64"),
        ("macos", "x86_64") => Some("welink-macos-x86_64"),
        ("linux", "x86_64") => Some("welink-linux-x86_64"),
        ("linux", "aarch64") => Some("welink-linux-arm64"),
        ("windows", "x86_64") => Some("welink-windows-x86_64.exe"),
        _ => None,
    }
}

/// GitHub 资产摘要形如 `sha256:<64 位 hex>`。
fn parse_sha256_digest(digest: Option<&str>) -> Option<[u8; 32]> {
    let hex = digest?.trim().strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// 识别 `target/{debug,release}` 或 `target/<triple>/{debug,release}` 下的 cargo 产物。
fn looks_like_cargo_build(exe: &Path) -> bool {
    let dirs: Vec<&str> = exe
        .parent()
        .into_iter()
        .flat_map(|p| p.ancestors())
        .take(3)
        .map(|p| p.file_name().and_then(|n| n.to_str()).unwrap_or(""))
        .collect();
    match dirs.as_slice() {
        [profile, parent, grandparent, ..] if is_profile(profile) => {
            *parent == "target" || *grandparent == "target"
        }
        [profile, parent, ..] if is_profile(profile) => *parent == "target",
        _ => false,
    }
}

fn is_profile(name: &str) -> bool {
    matches!(name, "debug" | "release")
}

fn parse_version_output(stdout: &str) -> Option<Version> {
    let mut words = stdout.split_whitespace();
    if words.next()? != "welink" {
        return None;
    }
    Version::parse(words.next()?).ok()
}

// ── 下载来源 ───────────────────────────────────────────────

enum Source {
    /// 已登录的 GitHub CLI，凭据由 gh 自己管理。
    Gh,
    /// 直接访问 GitHub API；token 为空时匿名访问（仅适用于公开仓库）。
    Http {
        agent: ureq::Agent,
        token: Option<String>,
    },
}

impl Source {
    /// 依次尝试 token → gh → 匿名访问，第一个成功的来源同时用于下载。
    ///
    /// 即使 token 无关 / 过期或 gh 未登录，也会回落到匿名访问。全部失败时汇总每种方式的原因。
    fn latest_release() -> Result<(Source, Release)> {
        let endpoint = format!("repos/{}/releases/latest", repo());
        let mut failures: Vec<String> = Vec::new();

        if let Some(token) = env_token() {
            let source = Source::http(Some(token));
            match source.fetch_json(&endpoint) {
                Ok(release) => return Ok((source, release)),
                Err(err) => failures.push(format!("GH_TOKEN / GITHUB_TOKEN：{err:#}")),
            }
        }

        match gh_api(&endpoint, JSON_ACCEPT).output() {
            Ok(out) if out.status.success() => match serde_json::from_slice(&out.stdout) {
                Ok(release) => return Ok((Source::Gh, release)),
                Err(err) => failures.push(format!("GitHub CLI：无法解析返回的发布信息（{err}）")),
            },
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let first = stderr.lines().next().unwrap_or("").trim();
                failures.push(format!("GitHub CLI：{first}"));
            }
            Err(_) => {} // 未安装 gh
        }

        let source = Source::http(None);
        match source.fetch_json(&endpoint) {
            Ok(release) => Ok((source, release)),
            Err(err) if failures.is_empty() => Err(err),
            Err(err) => {
                failures.push(format!("匿名访问：{err:#}"));
                bail!("无法读取发布信息：\n  - {}", failures.join("\n  - "))
            }
        }
    }

    fn http(token: Option<String>) -> Source {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .tls_config(tls)
            // 资产下载会 302 跳转到 objects.githubusercontent.com，不能把 token 带过去。
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::Never)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .user_agent(concat!("welink/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Source::Http { agent, token }
    }

    fn fetch_json(&self, endpoint: &str) -> Result<Release> {
        let Source::Http { .. } = self else {
            unreachable!("fetch_json 仅用于 HTTP 来源");
        };
        let mut response = self.http_get(endpoint, JSON_ACCEPT)?;
        let body = response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_vec()
            .context("读取 GitHub 响应失败")?;
        serde_json::from_slice(&body).context("无法解析 GitHub 返回的发布信息")
    }

    fn http_get(
        &self,
        endpoint: &str,
        accept: &str,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let Source::Http { agent, token } = self else {
            unreachable!("http_get 仅用于 HTTP 来源");
        };
        let url = format!("{API_BASE}/{endpoint}");
        let mut last_error = None;
        for attempt in 1..=HTTP_ATTEMPTS {
            let mut request = agent
                .get(&url)
                .header("Accept", accept)
                .header("X-GitHub-Api-Version", "2022-11-28");
            if let Some(token) = token {
                request = request.header("Authorization", format!("Bearer {token}"));
            }
            match request.call() {
                Ok(response) => return Ok(response),
                Err(ureq::Error::StatusCode(code)) => {
                    bail!(http_status_hint(code, token.is_some()))
                }
                // 代理 / 不稳定网络下偶发连接超时，短暂重试即可恢复。
                Err(err) => {
                    if attempt < HTTP_ATTEMPTS {
                        eprintln!("连接 GitHub 失败（{err}），正在重试 {attempt}/{}…", HTTP_ATTEMPTS - 1);
                    }
                    last_error = Some(err);
                }
            }
        }
        bail!(
            "连接 GitHub 失败：{}。请检查网络；如需代理，请设置 HTTPS_PROXY 后重试",
            last_error.map(|e| e.to_string()).unwrap_or_default()
        )
    }

    fn download(&self, asset: &Asset, file: &mut File) -> Result<()> {
        let endpoint = format!("repos/{}/releases/assets/{}", repo(), asset.id);
        match self {
            Source::Gh => {
                let status = gh_api(&endpoint, BINARY_ACCEPT)
                    .stdout(file.try_clone()?)
                    .stderr(Stdio::inherit())
                    .status()
                    .context("运行 GitHub CLI 失败")?;
                if !status.success() {
                    bail!("GitHub CLI 下载 {} 失败（{status}）", asset.name);
                }
            }
            Source::Http { .. } => {
                for attempt in 1..=HTTP_ATTEMPTS {
                    file.set_len(0)?;
                    file.seek(SeekFrom::Start(0))?;
                    let response = self.http_get(&endpoint, BINARY_ACCEPT)?;
                    let mut reader = response
                        .into_body()
                        .into_with_config()
                        .limit(MAX_ASSET_BYTES)
                        .reader();
                    match io::copy(&mut reader, file) {
                        Ok(_) => break,
                        Err(err) if attempt < HTTP_ATTEMPTS => {
                            eprintln!("下载中断（{err}），正在重试 {attempt}/{}…", HTTP_ATTEMPTS - 1);
                        }
                        Err(err) => {
                            return Err(err).with_context(|| format!("下载 {} 中断", asset.name))
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn repo() -> String {
    match std::env::var(REPO_ENV) {
        Ok(v) if is_valid_repo(v.trim()) => v.trim().to_string(),
        _ => REPO.to_string(),
    }
}

fn is_valid_repo(s: &str) -> bool {
    let mut parts = s.split('/');
    let ok = |p: Option<&str>| {
        p.is_some_and(|p| {
            !p.is_empty()
                && p != "."
                && p != ".."
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

fn env_token() -> Option<String> {
    ["GH_TOKEN", "GITHUB_TOKEN"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .map(|v| v.trim().to_string())
        .find(|v| !v.is_empty())
}

fn gh_api(endpoint: &str, accept: &str) -> Command {
    let mut cmd = Command::new("gh");
    cmd.args(["api", "--hostname", "github.com", "-H"])
        .arg(format!("Accept: {accept}"))
        .arg(endpoint)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null());
    cmd
}

fn http_status_hint(code: u16, with_token: bool) -> String {
    match (code, with_token) {
        (401 | 403 | 404, true) => format!(
            "GitHub 返回 HTTP {code}。请确认 GH_TOKEN / GITHUB_TOKEN 有效且未过期，或取消设置后匿名重试"
        ),
        (404, false) => format!(
            "GitHub 返回 HTTP 404，找不到 {} 的正式版发布信息，请稍后重试或访问 https://github.com/{}/releases",
            repo(),
            repo()
        ),
        (403 | 429, false) => format!(
            "GitHub 返回 HTTP {code}，匿名访问可能超出了频率限制（每小时 60 次）。\
             请稍后重试，或设置 GH_TOKEN 后重试"
        ),
        _ => format!("GitHub 返回 HTTP {code}，请稍后重试"),
    }
}

// ── 暂存、校验与替换 ───────────────────────────────────────

/// 下载中的新程序。未成功替换时在 drop 中删除。
struct StagedFile {
    path: PathBuf,
    file: Option<File>,
    /// 目标目录不可写（Unix 上通常是 /usr/local/bin），替换时需要 sudo。
    needs_elevation: bool,
    persisted: bool,
}

impl StagedFile {
    fn create(exe_dir: &Path) -> Result<Self> {
        let name = format!(
            ".welink-update-{}{}",
            std::process::id(),
            std::env::consts::EXE_SUFFIX
        );
        let in_place = exe_dir.join(&name);
        match File::create(&in_place) {
            Ok(file) => Ok(Self {
                path: in_place,
                file: Some(file),
                needs_elevation: false,
                persisted: false,
            }),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                if cfg!(windows) {
                    bail!(
                        "当前用户无权写入 {}。请以管理员身份打开 PowerShell 后重新运行 `welink update`",
                        display_path(exe_dir)
                    );
                }
                let fallback = std::env::temp_dir().join(&name);
                let file = File::create(&fallback)
                    .with_context(|| format!("创建 {} 失败", fallback.display()))?;
                Ok(Self {
                    path: fallback,
                    file: Some(file),
                    needs_elevation: true,
                    persisted: false,
                })
            }
            Err(err) => Err(err).with_context(|| format!("创建 {} 失败", in_place.display())),
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("staged file already closed")
    }

    fn finish_write(&mut self) -> Result<()> {
        if let Some(file) = self.file.take() {
            file.sync_all().context("写入下载文件失败")?;
        }
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        self.file.take();
        if !self.persisted {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn verify_file(path: &Path, expected_size: u64, expected_digest: &[u8; 32]) -> Result<()> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size != expected_size {
        bail!(
            "下载文件大小为 {} 字节，与 GitHub 记录的 {} 字节不一致，已放弃更新",
            size,
            expected_size
        );
    }
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)?;
    if hasher.finalize()[..] != expected_digest[..] {
        bail!("下载文件未通过 SHA-256 校验，已放弃更新");
    }
    Ok(())
}

#[cfg(unix)]
fn make_executable(staged: &Path, exe: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(exe)
        .map(|m| m.permissions().mode() & 0o777)
        .unwrap_or(0o755)
        | 0o111;
    fs::set_permissions(staged, fs::Permissions::from_mode(mode))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_executable(_staged: &Path, _exe: &Path) -> Result<()> {
    Ok(())
}

/// 运行下载的程序 `--version`，确认它能在本机启动且版本号正确。
fn binary_version(path: &Path) -> Result<Version> {
    let mut child = Command::new(path)
        .arg("--version")
        .env_remove("WELINK_DAEMON_MODE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("无法运行下载的 welink，已放弃更新")?;
    let deadline = Instant::now() + VERSION_PROBE_TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("下载的 welink 运行 --version 超时，已放弃更新");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut stdout = String::new();
    if let Some(mut out) = child.stdout.take() {
        out.read_to_string(&mut stdout)?;
    }
    if !status.success() {
        bail!("下载的 welink 无法正常运行（{status}），已放弃更新");
    }
    parse_version_output(&stdout)
        .with_context(|| format!("无法识别下载程序的版本输出：{}", stdout.trim()))
}

/// 替换前停止旧版 daemon，否则后续查询仍会连到旧进程。
fn stop_running_daemon(quiet: bool) {
    match transport::is_alive() {
        Ok(true) => {}
        Ok(false) => return,
        Err(err) => {
            eprintln!("警告：{err}，跳过 daemon 操作");
            return;
        }
    }
    match transport::stop_daemon() {
        Ok(()) => {
            if !quiet {
                eprintln!("已停止旧版 welink-daemon");
            }
        }
        Err(err) => eprintln!(
            "警告：无法自动停止旧版 welink-daemon（{err}）。更新完成后请运行 `welink daemon stop`"
        ),
    }
}

#[cfg(unix)]
fn install(staged: &mut StagedFile, exe: &Path) -> Result<()> {
    if !staged.needs_elevation {
        fs::rename(&staged.path, exe)
            .with_context(|| format!("替换 {} 失败", exe.display()))?;
        staged.persisted = true;
        return Ok(());
    }

    use std::io::IsTerminal;
    let interactive = io::stdin().is_terminal();
    eprintln!(
        "{} 需要管理员权限才能写入，正在通过 sudo 替换…",
        display_path(exe.parent().unwrap_or(exe))
    );
    let mut cmd = Command::new("sudo");
    if !interactive {
        cmd.arg("-n");
    }
    let status = cmd
        .args(["install", "-m", "755"])
        .arg(&staged.path)
        .arg(exe)
        .status()
        .context("无法运行 sudo")?;
    if !status.success() {
        bail!(
            "sudo 替换 {} 失败。请在本机终端中运行 `welink update`，按提示输入密码；\
             或把 welink 重新安装到当前用户可写的目录（如 ~/.local/bin）",
            exe.display()
        );
    }
    Ok(())
}

/// Windows 不能覆盖正在运行的 exe，但可以重命名它：先把旧文件挪到 `welink.exe.old`，
/// 再把新文件放到原位置。旧文件在下次运行 welink 时清理。
#[cfg(windows)]
fn install(staged: &mut StagedFile, exe: &Path) -> Result<()> {
    let backup = backup_path(exe);
    let _ = fs::remove_file(&backup);
    fs::rename(exe, &backup).with_context(|| format!("无法移动旧版 {}", exe.display()))?;
    if let Err(err) = fs::rename(&staged.path, exe) {
        let _ = fs::rename(&backup, exe);
        return Err(err).with_context(|| format!("替换 {} 失败，已恢复旧版", exe.display()));
    }
    staged.persisted = true;
    let _ = fs::remove_file(&backup);
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn install(_staged: &mut StagedFile, _exe: &Path) -> Result<()> {
    bail!("当前平台不支持自动更新")
}

#[cfg(windows)]
fn backup_path(exe: &Path) -> PathBuf {
    let mut name = exe.as_os_str().to_os_string();
    name.push(".old");
    PathBuf::from(name)
}

/// 删除上次 Windows 更新留下的 `welink.exe.old`。仅在更新流程清理，普通查询不写程序目录。
pub fn cleanup_previous_update() {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        let backup = backup_path(&exe);
        if backup.exists() {
            let _ = fs::remove_file(backup);
        }
    }
}

fn current_executable() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("无法获取当前可执行文件路径")?;
    // 跟随符号链接，替换真正的文件而不是链接本身。
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

fn display_path(path: &Path) -> String {
    let s = path.display().to_string();
    // Windows canonicalize 会带上 \\?\ 前缀，展示时去掉。
    s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s)
}

fn human_size(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.to_string(),
            html_url: String::new(),
            draft: false,
            prerelease: false,
            assets: Vec::new(),
        }
    }

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    #[test]
    fn release_tags_parse_with_or_without_v_prefix() {
        assert_eq!(release_version(&release("v0.2.1")).unwrap(), v("0.2.1"));
        assert_eq!(release_version(&release("0.3.0")).unwrap(), v("0.3.0"));
        assert!(release_version(&release("latest")).is_err());
    }

    #[test]
    fn prerelease_and_draft_releases_are_rejected() {
        assert!(release_version(&release("v0.2.1-dev.5")).is_err());
        let mut r = release("v0.2.1");
        r.prerelease = true;
        assert!(release_version(&r).is_err());
        let mut r = release("v0.2.1");
        r.draft = true;
        assert!(release_version(&r).is_err());
    }

    #[test]
    fn dev_builds_compare_by_semver_precedence() {
        // 开发版高于上一个正式版，低于同号正式版。
        assert_eq!(compare(&v("0.2.1-dev.5"), &v("0.2.0")), Status::Ahead);
        assert_eq!(compare(&v("0.2.1-dev.5"), &v("0.2.1")), Status::UpdateAvailable);
        assert_eq!(compare(&v("0.2.0"), &v("0.2.1")), Status::UpdateAvailable);
        assert_eq!(compare(&v("0.2.1"), &v("0.2.1")), Status::UpToDate);
        assert_eq!(compare(&v("0.10.0"), &v("0.9.9")), Status::Ahead);
    }

    #[test]
    fn current_version_is_valid_semver() {
        current_version().unwrap();
    }

    #[test]
    fn asset_names_match_release_matrix() {
        assert_eq!(asset_name_for("macos", "aarch64"), Some("welink-macos-arm64"));
        assert_eq!(asset_name_for("macos", "x86_64"), Some("welink-macos-x86_64"));
        assert_eq!(asset_name_for("linux", "x86_64"), Some("welink-linux-x86_64"));
        assert_eq!(asset_name_for("linux", "aarch64"), Some("welink-linux-arm64"));
        assert_eq!(
            asset_name_for("windows", "x86_64"),
            Some("welink-windows-x86_64.exe")
        );
        assert_eq!(asset_name_for("windows", "aarch64"), None);
        assert_eq!(asset_name_for("freebsd", "x86_64"), None);
    }

    #[test]
    fn release_workflow_publishes_every_supported_asset() {
        let workflow = include_str!("../../.github/workflows/release.yml");
        for (os, arch) in [
            ("macos", "aarch64"),
            ("macos", "x86_64"),
            ("linux", "x86_64"),
            ("linux", "aarch64"),
            ("windows", "x86_64"),
        ] {
            let name = asset_name_for(os, arch).unwrap();
            assert!(
                workflow.contains(&format!("asset: {name}")),
                "release.yml 未发布 {name}"
            );
        }
    }

    #[test]
    fn sha256_digest_parsing() {
        let hex = "5d3eea1988388bbf123327807c18d9ff234ba605e1ac56cd240d7363f24373b5";
        let parsed = parse_sha256_digest(Some(&format!("sha256:{hex}"))).unwrap();
        assert_eq!(parsed[0], 0x5d);
        assert_eq!(parsed[31], 0xb5);
        assert!(parse_sha256_digest(None).is_none());
        assert!(parse_sha256_digest(Some(hex)).is_none());
        assert!(parse_sha256_digest(Some("sha256:abcd")).is_none());
        assert!(parse_sha256_digest(Some(&format!("sha256:{}", "zz".repeat(32)))).is_none());
        assert!(parse_sha256_digest(Some(&format!("sha512:{hex}"))).is_none());
    }

    #[test]
    fn verify_file_checks_size_and_digest() {
        let dir = std::env::temp_dir().join(format!("welink-update-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("asset");
        fs::write(&path, b"welink").unwrap();
        let digest: [u8; 32] = Sha256::digest(b"welink").into();
        verify_file(&path, 6, &digest).unwrap();
        assert!(verify_file(&path, 7, &digest).is_err());
        let wrong: [u8; 32] = Sha256::digest(b"other!").into();
        assert!(verify_file(&path, 6, &wrong).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn staged_file_is_removed_unless_persisted() {
        let dir = std::env::temp_dir().join(format!("welink-stage-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = {
            let mut staged = StagedFile::create(&dir).unwrap();
            io::Write::write_all(staged.file_mut(), b"partial").unwrap();
            staged.finish_write().unwrap();
            assert!(!staged.needs_elevation);
            staged.path().to_path_buf()
        };
        assert!(!path.exists(), "未完成的下载应被清理");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn version_output_parsing() {
        assert_eq!(parse_version_output("welink 0.2.1\n"), Some(v("0.2.1")));
        assert_eq!(
            parse_version_output("welink 0.2.1-dev.5"),
            Some(v("0.2.1-dev.5"))
        );
        assert_eq!(parse_version_output("wx 0.2.1"), None);
        assert_eq!(parse_version_output(""), None);
        assert_eq!(parse_version_output("welink"), None);
    }

    #[test]
    fn cargo_build_outputs_are_detected() {
        let p = |s: &str| PathBuf::from(s);
        assert!(looks_like_cargo_build(&p("/src/welink/target/release/welink")));
        assert!(looks_like_cargo_build(&p("/src/welink/target/debug/welink")));
        assert!(looks_like_cargo_build(&p(
            "/src/welink/target/aarch64-apple-darwin/release/welink"
        )));
        assert!(!looks_like_cargo_build(&p("/usr/local/bin/welink")));
        assert!(!looks_like_cargo_build(&p("/home/u/.local/bin/welink")));
        assert!(!looks_like_cargo_build(&p("/opt/release/welink")));
    }

    #[test]
    fn repo_override_must_be_owner_slash_name() {
        assert!(is_valid_repo("lichen-zeng/welink"));
        assert!(is_valid_repo("a.b/c_d-e"));
        assert!(!is_valid_repo("welink"));
        assert!(!is_valid_repo("a/b/c"));
        assert!(!is_valid_repo("a/"));
        assert!(!is_valid_repo("../x"));
        assert!(!is_valid_repo("a/b?x=1"));
    }

    #[test]
    fn http_hints_match_failure_cause() {
        assert!(http_status_hint(404, false).contains("/releases"));
        assert!(http_status_hint(401, true).contains("GH_TOKEN"));
        assert!(http_status_hint(403, false).contains("频率限制"));
        assert!(http_status_hint(429, false).contains("GH_TOKEN"));
        assert!(http_status_hint(502, false).contains("稍后重试"));
    }
}
