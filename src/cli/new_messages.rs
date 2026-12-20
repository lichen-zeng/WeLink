use super::output::{emit_warnings, print_response, OutputOpts};
use super::transport;
use crate::ipc::Request;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::Path;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Checkpoint {
    pub sessions: HashMap<String, i64>,
}

impl Checkpoint {
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let checkpoint: Self = serde_json::from_slice(&bytes)
            .with_context(|| format!("进度文件损坏，未重置：{}", path.display()))?;
        anyhow::ensure!(
            checkpoint
                .sessions
                .iter()
                .all(|(u, t)| !u.trim().is_empty() && *t >= 0),
            "进度文件有无效会话或时间"
        );
        Ok(Some(checkpoint))
    }

    pub fn take(data: &mut serde_json::Value) -> Result<Self> {
        let state = data
            .as_object_mut()
            .and_then(|v| v.remove("new_state"))
            .context("响应缺少进度")?;
        Ok(Self {
            sessions: serde_json::from_value(state)?,
        })
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        std::fs::create_dir_all(path.parent().context("无效进度路径")?)?;
        super::export::save_output(path, |sink| {
            serde_json::to_writer(sink, self)?;
            Ok(self.sessions.len())
        })?;
        Ok(())
    }
}

pub fn cmd_new_messages(
    mut privacy: crate::ipc::selection::Privacy,
    limit: usize,
    opts: OutputOpts,
) -> Result<()> {
    super::selection::load_privacy(&mut privacy)?;
    anyhow::ensure!(limit > 0, "limit 必须为正");
    let path = crate::config::cli_dir().join("last_check.json");
    let state = Checkpoint::load(&path)?.map(|c| c.sessions);
    let (with_meta, debug_source) = opts.request_flags();
    let mut resp = transport::send(Request::NewMessages {
        baseline: false,
        state,
        limit,
        with_meta,
        debug_source,
    })?;
    let checkpoint = Checkpoint::take(&mut resp.data)?;
    let rows = resp.data["messages"]
        .as_array_mut()
        .context("响应缺少 messages 数组")?;
    super::selection::visible_rows(rows, &privacy);
    resp.data["count"] = serde_json::json!(rows.len());
    emit_warnings(&resp.data);
    print_response(&resp.data, &opts)?;
    std::io::Write::flush(&mut std::io::stdout())?;
    checkpoint.save(&path)
}
