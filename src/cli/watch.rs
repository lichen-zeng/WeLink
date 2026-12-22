//! `welink watch` — 轮询 session 变更并打印新消息事件

use super::new_messages::Checkpoint;
use super::output::{print_value, OutputOpts};
use super::transport;
use crate::ipc::Request;
use anyhow::Result;
use std::thread;
use std::time::Duration;

fn file_mtime_ns(p: &std::path::Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .map(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
        })
        .unwrap_or(0)
}

/// 取 session.db / -wal / -shm 的最大 mtime。
/// WeChat 常只 append WAL，主文件 mtime 可能长时间不变。
fn session_source_mtime() -> u64 {
    let Ok(cfg) = crate::config::load_config() else {
        return 0;
    };
    let base = cfg.db_dir.join("session/session.db");
    let wal = cfg.db_dir.join("session/session.db-wal");
    let shm = cfg.db_dir.join("session/session.db-shm");
    file_mtime_ns(&base)
        .max(file_mtime_ns(&wal))
        .max(file_mtime_ns(&shm))
}

pub(super) fn cmd_watch(
    progress: super::new_messages::Progress,
    mut privacy: crate::ipc::selection::Privacy,
    jsonl: bool,
    interval_ms: u64,
    limit: usize,
    opts: OutputOpts,
) -> Result<()> {
    super::selection::load_privacy(&mut privacy)?;
    let interval = Duration::from_millis(interval_ms.max(200));
    let path = progress.path("watch_state.json");
    anyhow::ensure!(limit > 0, "limit 必须为正");
    let mut last_mtime = 0;
    let mut retry_at = None;
    eprintln!(
        "watching session.db(+wal) (poll {}ms). Ctrl+C 退出…",
        interval.as_millis()
    );

    // 首次：若无 state，只同步快照不刷屏
    let mut state = match Checkpoint::load(&path)? {
        Some(c) => c,
        None => {
            let mut resp = transport::send(Request::NewMessages {
                baseline: true,
                state: None,
                limit,
                with_meta: false,
                debug_source: false,
            })?;
            let c = Checkpoint::take(&mut resp.data)?;
            progress.save(&c, &path)?;
            eprintln!("已建立 baseline（{} 会话），等待新消息…", c.sessions.len());
            c
        }
    };

    loop {
        thread::sleep(interval);
        let mt = session_source_mtime();
        if mt != 0 && mt == last_mtime && retry_at.is_none_or(|t| std::time::Instant::now() < t) {
            continue;
        }

        // 偶发错误（daemon 重启中 / 单次查询失败）不应带崩整个 watch 循环
        let mut resp = match transport::send(Request::NewMessages {
            baseline: false,
            state: Some(state.sessions.clone()),
            limit,
            with_meta: false,
            debug_source: false,
        }) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("watch 查询失败（继续轮询）: {:#}", e);
                continue;
            }
        };

        let next = Checkpoint::take(&mut resp.data)?;
        super::output::emit_warnings(&resp.data);
        let mut messages = resp.data["messages"].take();
        let rows = messages
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("响应缺少 messages 数组"))?;
        super::selection::visible_rows(rows, &privacy);
        if jsonl {
            write_events(std::io::stdout().lock(), rows)?;
        } else if !rows.is_empty() && opts.json {
            print_value(&messages, &super::output::resolve(true))?;
        } else {
            // 逐条打印一行摘要
            if let Some(arr) = messages.as_array() {
                for m in arr {
                    let time = m.get("time").and_then(|v| v.as_str()).unwrap_or("");
                    let chat = m.get("chat").and_then(|v| v.as_str()).unwrap_or("");
                    let sender = m.get("sender").and_then(|v| v.as_str()).unwrap_or("");
                    let content = m.get("content").and_then(|v| v.as_str()).unwrap_or("");
                    let one_line: String = content.chars().take(80).collect();
                    if sender.is_empty() {
                        println!("{time} [{chat}] {one_line}");
                    } else {
                        println!("{time} [{chat}] {sender}: {one_line}");
                    }
                }
            }
        }
        // Only advance after successful output. Drain full batches without waiting for another write.
        std::io::Write::flush(&mut std::io::stdout())?;
        last_mtime = if resp.data["has_more"] == true { 0 } else { mt };
        retry_at = (resp.data["meta"]["pending_sessions"]
            .as_u64()
            .unwrap_or_default()
            > 0)
        .then(|| std::time::Instant::now() + Duration::from_secs(30));
        if state.sessions != next.sessions {
            progress.save(&next, &path)?;
            state = next;
        }
    }
}

fn write_events(sink: impl std::io::Write, rows: &mut [serde_json::Value]) -> Result<()> {
    for message in rows.iter_mut() {
        let obj = message
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("无效的消息事件"))?;
        obj.insert("event".into(), serde_json::json!("message"));
    }
    super::selection::write_lines(sink, rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn jsonl_event_is_single_line_and_writer_errors_propagate() {
        let mut rows = [json!({"content":"line1\nline2","username":"test"})];
        let mut sink = vec![];
        write_events(&mut sink, &mut rows).unwrap();
        assert_eq!(sink.iter().filter(|b| **b == b'\n').count(), 1);
        let event: serde_json::Value = serde_json::from_slice(&sink).unwrap();
        assert_eq!(event["event"], "message");
        assert_eq!(event["content"], "line1\nline2");
        assert!(write_events(&mut [0u8; 1][..], &mut rows).is_err());
    }
}

#[cfg(test)]
#[test]
fn checkpoint_distinguishes_missing_empty_and_corrupt_snapshots() {
    let dir = std::env::temp_dir().join(format!(
        "welink-checkpoint-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("state.json");
    assert!(Checkpoint::load(&path).unwrap().is_none());
    for bytes in [
        "{",
        "{}",
        "{\"sessions\":{\"a\":-1}}",
        "{\"sessions\":{\"a\":false}}",
    ] {
        std::fs::write(&path, bytes).unwrap();
        assert!(Checkpoint::load(&path).is_err());
    }
    let mut data = serde_json::json!({"new_state":{},"messages":[]});
    let c = Checkpoint::take(&mut data).unwrap();
    assert!(data.get("new_state").is_none());
    c.save(&path).unwrap();
    assert!(Checkpoint::load(&path)
        .unwrap()
        .unwrap()
        .sessions
        .is_empty());
    assert!(Checkpoint::take(&mut data).is_err());
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(dir).unwrap();
}
