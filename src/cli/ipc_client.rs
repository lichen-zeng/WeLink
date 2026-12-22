//! 仅处理 IPC。连接、协议与业务错误分开，不能用探测失败推断进程已退出。
use crate::ipc::{Request, Response};
use anyhow::{bail, Result};
use serde::Serialize;
use std::{fmt, io, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Running,
    Missing,
    Refused,
    PermissionDenied,
    Timeout,
    ProtocolError,
    IoError,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub(super) struct Probe {
    pub connection_state: State,
    pub stage: &'static str,
    pub errno: Option<i32>,
}

impl Probe {
    fn io(stage: &'static str, err: io::Error) -> Self {
        use io::ErrorKind::*;
        let connection_state = match err.kind() {
            PermissionDenied => State::PermissionDenied,
            NotFound if stage == "connect" => State::Missing,
            ConnectionRefused if stage == "connect" => State::Refused,
            TimedOut | WouldBlock => State::Timeout,
            _ => State::IoError,
        };
        Self {
            connection_state,
            stage,
            errno: err.raw_os_error(),
        }
    }
    pub fn running(self) -> Result<bool> {
        match self.connection_state {
            State::Running => Ok(true),
            State::Missing | State::Refused => Ok(false),
            _ => bail!("{self}"),
        }
    }
    pub fn allows_direct(self) -> bool {
        matches!(
            self.connection_state,
            State::Missing | State::Refused | State::PermissionDenied | State::Timeout
        )
    }
}

impl fmt::Display for Probe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match self.connection_state {
            State::Running => "运行中",
            State::Missing => "端点不存在",
            State::Refused => "连接被拒绝",
            State::PermissionDenied => {
                "IPC 权限受限，无法确认进程状态，查询可使用 --backend direct"
            }
            State::Timeout => "通信超时",
            State::ProtocolError => "响应协议异常，请核对版本",
            State::IoError => "通信失败",
        };
        write!(f, "welink-daemon {reason} ({})", self.stage)?;
        if let Some(code) = self.errno {
            write!(f, "，{}", io::Error::from_raw_os_error(code))?;
        }
        Ok(())
    }
}

fn exchange(req: &Request, seconds: u64) -> std::result::Result<Response, Probe> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Probe::io("runtime", e))?;
    rt.block_on(async {
        let timeout = Duration::from_secs(seconds);
        let deadline = tokio::time::Instant::now() + timeout;
        let timed_out = |stage| Probe {
            connection_state: State::Timeout,
            stage,
            errno: None,
        };
        #[cfg(unix)]
        let connect = tokio::net::UnixStream::connect(crate::config::sock_path());
        #[cfg(windows)]
        let connect = {
            use interprocess::local_socket::{
                tokio::{prelude::*, Stream},
                GenericNamespaced,
            };
            let name = "welink-daemon"
                .to_ns_name::<GenericNamespaced>()
                .map_err(|e| Probe::io("pipe_name", e))?;
            Stream::connect(name)
        };
        let mut stream = tokio::time::timeout_at(deadline, connect)
            .await
            .map_err(|_| timed_out("connect"))?
            .map_err(|e| Probe::io("connect", e))?;
        let protocol = Probe {
            connection_state: State::ProtocolError,
            stage: "protocol",
            errno: None,
        };
        let mut packet = serde_json::to_vec(req).map_err(|_| protocol)?;
        packet.push(b'\n');
        tokio::time::timeout_at(deadline, stream.write_all(&packet))
            .await
            .map_err(|_| timed_out("write"))?
            .map_err(|e| Probe::io("write", e))?;
        let mut line = String::new();
        tokio::time::timeout_at(deadline, BufReader::new(stream).read_line(&mut line))
            .await
            .map_err(|_| timed_out("read"))?
            .map_err(|e| Probe::io("read", e))?;
        serde_json::from_str(&line).map_err(|_| protocol)
    })
}

pub(super) fn probe() -> Probe {
    match exchange(&Request::Ping, 2) {
        Ok(resp) if resp.ok && resp.data["pong"] == true => Probe {
            connection_state: State::Running,
            stage: "ping",
            errno: None,
        },
        Ok(_) => Probe {
            connection_state: State::ProtocolError,
            stage: "ping",
            errno: None,
        },
        Err(e) => e,
    }
}

pub(super) fn send(req: &Request) -> Result<Response> {
    let resp = exchange(req, 120).map_err(|e| anyhow::anyhow!("{e}"))?;
    if !resp.ok {
        bail!("{}", resp.error.as_deref().unwrap_or("daemon 查询失败"));
    }
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_and_timed_out_never_mean_stopped() {
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::TimedOut,
            io::ErrorKind::WouldBlock,
        ] {
            let probe = Probe::io("connect", kind.into());
            assert!(probe.running().is_err());
            assert!(probe.allows_direct());
        }
        for kind in [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused] {
            let missing = Probe::io("connect", kind.into());
            assert!(!missing.running().unwrap());
            assert!(missing.allows_direct());
            let failed = Probe::io("read", kind.into());
            assert!(failed.running().is_err());
            assert!(!failed.allows_direct());
        }
    }

    #[cfg(unix)]
    #[test]
    fn retains_sandbox_errno() {
        for code in [libc::EPERM, libc::EACCES] {
            let result = Probe::io("connect", io::Error::from_raw_os_error(code));
            assert_eq!(result.connection_state, State::PermissionDenied);
            assert_eq!(result.errno, Some(code));
        }
    }
}
