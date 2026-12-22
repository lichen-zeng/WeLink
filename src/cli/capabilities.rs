//! 仅返回能力和错误类别。探测不向 daemon 请求业务数据，不输出路径或消息。
use super::{ipc_client, output};
use crate::{config, daemon};
use anyhow::Result;
use serde_json::{json, Value};
use std::fs::File;

pub(super) fn run(as_json: bool) -> Result<()> {
    let probe = ipc_client::probe();
    let connected = probe.connection_state == ipc_client::State::Running;
    let mut caps = json!({
        "config_readable": false,
        "keys_readable": false,
        "database_readable": false,
        "wal_readable": false,
        "shm_readable": false,
        "cache_dir_readable": std::fs::read_dir(config::cache_dir()).is_ok(),
        "direct_query_verified": false,
        "ipc_connectable": connected || matches!(probe.stage, "read" | "write" | "protocol" | "ping"),
        "ipc_errno": probe.errno,
    });
    let verified = match verify(&mut caps) {
        Ok(()) => true,
        Err(stage) => {
            caps["failed_stage"] = json!(stage);
            false
        }
    };
    caps["direct_query_verified"] = json!(verified);
    let backend = if connected {
        Some("daemon")
    } else if verified {
        Some("direct")
    } else {
        None
    };
    let mut state = serde_json::to_value(probe)?;
    state["process_state"] = json!(if connected { "running" } else { "unknown" });
    let report = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "capabilities": caps,
        "daemon": state,
        "recommended_backend": backend,
    });
    output::print_value(&report, &output::resolve(as_json))
}

// 所有已知普通分片逐一验证，辅助文件缺失与 SQLite 实际能否读取分别报告。
pub(super) fn verify(caps: &mut Value) -> Result<(), &'static str> {
    let cfg = config::load_config().map_err(|_| "config")?;
    caps["config_readable"] = json!(true);
    let bytes = std::fs::read(&cfg.keys_file).map_err(|_| "keys_file")?;
    caps["keys_readable"] = json!(true);
    let raw = serde_json::from_slice(&bytes).map_err(|_| "keys_format")?;
    let keys = daemon::extract_keys(&raw);
    let messages = daemon::collect_db_keys(&keys, daemon::is_msg_db_key);
    caps["known_message_shards"] = json!(messages.len());
    caps["unknown_message_shards"] =
        json!(daemon::meta::discover_unknown_shards(&cfg.db_dir, &messages).len());
    let mut files = vec!["contact/contact.db", "session/session.db"];
    files.extend(messages.iter().map(String::as_str));
    for (suffix, metric) in [
        ("", "database_readable"),
        ("-wal", "wal_readable"),
        ("-shm", "shm_readable"),
    ] {
        caps[metric] = json!(files
            .iter()
            .all(|file| File::open(cfg.db_dir.join(format!("{file}{suffix}"))).is_ok()));
    }
    if messages.is_empty() {
        return Err("no_known_message_shards");
    }
    let db = daemon::cache::DbCache::direct(cfg.db_dir, keys);
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .map_err(|_| "runtime")?;
    rt.block_on(async {
        for rel in files {
            let (stage, sql) = match rel {
                "contact/contact.db" => ("contact", "SELECT username FROM contact LIMIT 1"),
                "session/session.db" => {
                    ("session", "SELECT last_timestamp FROM SessionTable LIMIT 1")
                }
                _ => (
                    "message_shard",
                    "SELECT name FROM sqlite_master WHERE type='table' LIMIT 1",
                ),
            };
            let (conn, _) = db
                .open_query_conn(rel)
                .await
                .map_err(|e| {
                    if let Some(rusqlite::Error::SqliteFailure(code, _)) =
                        e.downcast_ref::<rusqlite::Error>()
                    {
                        caps["sqlite_code"] = json!(code.extended_code);
                    }
                    stage
                })?
                .ok_or(stage)?;
            conn.prepare(sql)
                .and_then(|mut stmt| stmt.exists([]))
                .map_err(|_| stage)?;
        }
        Ok(())
    })
}
