use super::ipc_client;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config;
use crate::ipc::{Request, Response};

/// daemon 启动/就绪等待上限。
///
/// 首次冷启动时 daemon 需要全量解密大库（大库上可能需要 ~120s），
/// 15s 的旧超时会让用户误判为启动失败并反复重启，进而造成双 daemon 竞态。
const STARTUP_TIMEOUT_SECS: u64 = 120;
#[cfg(unix)]
const STOP_TIMEOUT_MS: u64 = 2_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PidFile {
    pid: u32,
    #[serde(default)]
    exe: Option<PathBuf>,
}

pub fn is_alive() -> Result<bool> {
    ipc_client::probe().running()
}

/// 确保 daemon 运行，必要时自动启动
pub fn ensure_daemon() -> Result<()> {
    if is_alive()? {
        return Ok(());
    }
    eprintln!("启动 welink-daemon...");
    start_daemon()?;
    Ok(())
}

/// 停止 daemon（如果正在运行）
pub fn stop_daemon() -> Result<()> {
    let pid_path = config::pid_path();
    let pid_file = read_pid_file(&pid_path)?;
    let daemon_alive = is_alive()?;

    match pid_file {
        Some(pid_file) => {
            let belongs = pid_belongs_to_daemon(&pid_file)?;
            if daemon_alive && !belongs {
                bail!(
                    "daemon 正在运行，但 {} 指向的 PID {} 无法确认属于当前 welink-daemon",
                    pid_path.display(),
                    pid_file.pid
                );
            }
            if belongs {
                terminate_pid(pid_file.pid)?;
            }
        }
        None if daemon_alive => {
            bail!(
                "daemon 正在运行，但 {} 缺失或损坏，无法安全停止",
                pid_path.display()
            );
        }
        None => {}
    }

    cleanup_ipc_files();
    Ok(())
}

/// 只在明确选择 daemon 且服务缺失时检查写权限。
fn preflight_cli_dir_writable() -> Result<()> {
    let dir = config::cli_dir();
    std::fs::create_dir_all(&dir)?;
    let probe = dir.join(format!(".daemon_probe_{}", std::process::id()));
    std::fs::File::create_new(&probe)
        .with_context(|| "无法创建 daemon 文件，受限环境可用 --backend direct 查询")?;
    std::fs::remove_file(probe)?;
    Ok(())
}

/// 启动 daemon 进程（自身二进制，设置 WELINK_DAEMON_MODE=1）
fn start_daemon() -> Result<()> {
    let exe = std::env::current_exe().context("无法获取当前可执行文件路径")?;

    // 预检：当前用户是否能写 ~/.welink/。如果不能，给出可操作的错误信息，
    // 而不是 spawn 一个注定失败的 daemon 然后长时间超时。
    preflight_cli_dir_writable()?;

    let mut child: std::process::Child;

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // 日志文件：~/.welink/daemon.log
        let log_path = config::log_path();
        // 确保父目录存在
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let (stdout_stdio, stderr_stdio) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .and_then(|f| f.try_clone().map(|g| (f, g)))
            .map(|(f, g)| (std::process::Stdio::from(f), std::process::Stdio::from(g)))
            .unwrap_or_else(|_| (std::process::Stdio::null(), std::process::Stdio::null()));
        let mut cmd = std::process::Command::new(&exe);
        cmd.env("WELINK_DAEMON_MODE", "1")
            .stdin(std::process::Stdio::null())
            .stdout(stdout_stdio)
            .stderr(stderr_stdio);
        // SAFETY: setsid() 在 fork 后的子进程中调用，使 daemon 脱离控制终端
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        child = cmd.spawn().context("无法启动 daemon 进程")?;
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let log_path = config::log_path();
        if let Some(parent) = log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let (stdout_stdio, stderr_stdio) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .and_then(|f| f.try_clone().map(|g| (f, g)))
            .map(|(f, g)| (std::process::Stdio::from(f), std::process::Stdio::from(g)))
            .unwrap_or_else(|_| (std::process::Stdio::null(), std::process::Stdio::null()));
        child = std::process::Command::new(&exe)
            .env("WELINK_DAEMON_MODE", "1")
            .stdin(std::process::Stdio::null())
            .stdout(stdout_stdio)
            .stderr(stderr_stdio)
            .creation_flags(0x00000008) // DETACHED_PROCESS
            .spawn()
            .context("无法启动 daemon 进程")?;
    }

    let child_pid = child.id();

    // 等待 daemon 就绪（最多 STARTUP_TIMEOUT_SECS 秒）
    let mut hinted = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(STARTUP_TIMEOUT_SECS);
    let start = std::time::Instant::now();
    // 子进程退出时刻：daemon 启动即退（缺 config / keys 文件、权限等），
    // 或让位给已有实例（单实例锁）。前者要快速失败，后者要继续等它就绪。
    let mut child_exited_at: Option<std::time::Instant> = None;
    while std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(300));
        if !hinted && start.elapsed() >= Duration::from_secs(20) {
            hinted = true;
            eprintln!("等待 welink-daemon 就绪（首次冷启动需解密数据库，可能耗时 1-2 分钟）…");
        }
        if is_alive()? {
            // 仅当本进程启动的 daemon 仍在运行时才写 pid 文件；
            // 若已退出则是让位给已有实例，避免用死 PID 覆盖。
            let child_running = child_exited_at.is_none() && matches!(child.try_wait(), Ok(None));
            if child_running {
                write_pid_file(child_pid, &exe)?;
            }
            return Ok(());
        }
        if child_exited_at.is_none() && matches!(child.try_wait(), Ok(Some(_))) {
            child_exited_at = Some(std::time::Instant::now());
        }
        // 启动即退出且 10s 内没有任何实例就绪：快速失败
        if let Some(t0) = child_exited_at {
            if t0.elapsed() >= Duration::from_secs(10) {
                bail!(
                    "welink-daemon 启动后立即退出\n请先运行 welink init 初始化，并查看日志: {}",
                    config::log_path().display()
                )
            }
        }
    }

    bail!(
        "welink-daemon 启动超时（>{}s）\n请查看日志: {}",
        STARTUP_TIMEOUT_SECS,
        config::log_path().display()
    )
}

fn write_pid_file(pid: u32, exe: &Path) -> Result<()> {
    if let Some(parent) = config::pid_path().parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建 {} 失败", parent.display()))?;
    }
    let pid_file = PidFile {
        pid,
        exe: Some(exe.to_path_buf()),
    };
    let content = serde_json::to_string(&pid_file)?;
    std::fs::write(config::pid_path(), content)
        .with_context(|| format!("写入 {} 失败", config::pid_path().display()))?;
    Ok(())
}

fn read_pid_file(path: &Path) -> Result<Option<PidFile>> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).with_context(|| format!("读取 {} 失败", path.display())),
    };
    if let Ok(pid_file) = serde_json::from_str::<PidFile>(&content) {
        return Ok(Some(pid_file));
    }
    if let Ok(pid) = content.trim().parse::<u32>() {
        return Ok(Some(PidFile {
            pid,
            exe: std::env::current_exe().ok(),
        }));
    }
    bail!("{} 不是合法的 PID 文件", path.display())
}

fn cleanup_ipc_files() {
    let _ = std::fs::remove_file(config::sock_path());
    let _ = std::fs::remove_file(config::pid_path());
}

fn pid_belongs_to_daemon(pid_file: &PidFile) -> Result<bool> {
    let expected_exe = pid_file
        .exe
        .clone()
        .or_else(|| std::env::current_exe().ok());
    #[cfg(unix)]
    {
        unix_pid_matches_daemon(pid_file.pid, expected_exe.as_deref())
    }
    #[cfg(windows)]
    {
        windows_pid_matches_daemon(pid_file.pid, expected_exe.as_deref())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = expected_exe;
        Ok(true)
    }
}

#[cfg(unix)]
fn unix_pid_matches_daemon(pid: u32, expected_exe: Option<&Path>) -> Result<bool> {
    let Some(expected_exe) = expected_exe else {
        return Ok(false);
    };
    let output = std::process::Command::new("ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .with_context(|| format!("读取 PID {} 的 command 失败", pid))?;
    if !output.status.success() {
        return Ok(false);
    }
    let command = String::from_utf8_lossy(&output.stdout);
    let expected = expected_exe.to_string_lossy();
    if command.contains(expected.as_ref()) {
        return Ok(true);
    }
    let Some(exe_name) = expected_exe.file_name().and_then(|name| name.to_str()) else {
        return Ok(false);
    };
    Ok(command
        .split_whitespace()
        .any(|part| part == exe_name || part.ends_with(&format!("/{}", exe_name))))
}

#[cfg(windows)]
fn windows_pid_matches_daemon(pid: u32, expected_exe: Option<&Path>) -> Result<bool> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    let Some(expected_exe) = expected_exe else {
        return Ok(false);
    };
    let handle = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(handle) => handle,
        Err(_) => return Ok(false),
    };

    let mut buf = vec![0u16; 260];
    let mut len = buf.len() as u32;
    let actual = unsafe {
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result
    };
    if actual.is_err() {
        return Ok(false);
    }

    let actual_path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
    Ok(normalize_exe_path(&actual_path) == normalize_exe_path(expected_exe))
}

#[cfg(windows)]
fn normalize_exe_path(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

fn terminate_pid(pid: u32) -> Result<()> {
    #[cfg(unix)]
    {
        terminate_pid_unix(pid)
    }
    #[cfg(windows)]
    {
        terminate_pid_windows(pid)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = pid;
        Ok(())
    }
}

#[cfg(unix)]
fn terminate_pid_unix(pid: u32) -> Result<()> {
    let rc = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        bail!("停止 PID {} 失败: {}", pid, err);
    }

    let deadline = std::time::Instant::now() + Duration::from_millis(STOP_TIMEOUT_MS);
    while std::time::Instant::now() < deadline {
        if !unix_process_exists(pid) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    bail!("等待 PID {} 退出超时", pid)
}

#[cfg(unix)]
fn unix_process_exists(pid: u32) -> bool {
    let rc = unsafe { libc::kill(pid as i32, 0) };
    if rc == 0 {
        return true;
    }
    let err = std::io::Error::last_os_error();
    err.raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn terminate_pid_windows(pid: u32) -> Result<()> {
    let status = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .status()
        .with_context(|| format!("执行 taskkill /PID {} 失败", pid))?;
    if !status.success() {
        bail!("停止 PID {} 失败: taskkill exit {:?}", pid, status.code());
    }
    Ok(())
}

/// 一次 CLI 调用（含 watch 的多轮请求）共享用户选择。
#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Backend {
    #[default]
    Auto,
    Direct,
    Daemon,
}

#[derive(Default)]
struct Options {
    backend: Backend,
    with_meta: bool,
}
static OPTIONS: std::sync::OnceLock<Options> = std::sync::OnceLock::new();

pub(super) fn configure(backend: Backend, with_meta: bool) {
    OPTIONS.get_or_init(|| Options { backend, with_meta });
}

/// auto 只在业务请求发出前选择后端。权限问题不触发自启，业务错误绝不重放。
pub fn send(req: Request) -> Result<Response> {
    let opts = OPTIONS.get_or_init(Options::default);
    if matches!(req, Request::Ping | Request::ReloadConfig) {
        ensure_daemon()?;
        return ipc_client::send(&req);
    }
    let started = std::time::Instant::now();
    let mut fallback = None;
    let direct = match opts.backend {
        Backend::Direct => true,
        Backend::Daemon => {
            ensure_daemon()?;
            false
        }
        Backend::Auto => {
            let probe = ipc_client::probe();
            if probe.allows_direct() {
                fallback = Some(probe);
                true
            } else {
                probe.running()?;
                false
            }
        }
    };
    let source = match &req {
        Request::Sessions { .. } | Request::Unread { .. } => Some("session"),
        Request::Contacts { .. } => Some("contact"),
        Request::Favorites { .. } => Some("favorite"),
        Request::SnsFeed { .. } | Request::SnsSearch { .. } | Request::SnsNotifications { .. } => {
            Some("sns")
        }
        Request::BizArticles { .. } => Some("biz_message"),
        Request::NewMessages { .. } | Request::Attachments { .. } => Some("message_tables"),
        Request::Extract { .. } => Some("message_resource"),
        _ => None,
    };
    let mut resp = if direct {
        crate::daemon::direct::run(req).map_err(|err| match fallback {
            Some(probe) => anyhow::anyhow!("{probe}；direct 查询失败：{err:#}"),
            None => anyhow::anyhow!("direct 查询失败：{err:#}"),
        })?
    } else {
        ipc_client::send(&req)?
    };
    if opts.with_meta || resp.data.get("meta").is_some() {
        anyhow::ensure!(resp.data.is_object(), "查询响应格式异常");
        let meta = &mut resp.data["meta"];
        anyhow::ensure!(meta.is_null() || meta.is_object(), "查询元数据格式异常");
        meta["execution_backend"] = json!(if direct { "direct" } else { "daemon" });
        meta["daemon_used"] = json!(!direct);
        if direct {
            meta["database_read_only"] = json!(true);
        }
        meta["elapsed_ms"] = json!(started.elapsed().as_millis());
        if let Some(probe) = fallback {
            meta["daemon_probe"] = json!(probe);
        }
        if let Some(source) = source {
            meta["source"] = json!(source);
        }
        if meta["session_cap_reached"] == true {
            meta["partial_reason"] = json!("recent_sessions_window");
        }
    }
    Ok(resp)
}
