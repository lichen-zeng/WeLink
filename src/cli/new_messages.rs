use super::output::{emit_warnings, print_response, OutputOpts};
use super::transport;
use crate::ipc::Request;
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub(super) struct Progress {
    /// 指定进度文件（例如可写工作区中的私有文件）
    #[arg(long, value_name = "PATH")]
    state_file: Option<PathBuf>,
    /// 读取已有进度，但仅在内存中推进，不写进度文件
    #[arg(long)]
    no_save: bool,
}

impl Progress {
    pub fn path(&self, default_name: &str) -> PathBuf {
        self.state_file
            .clone()
            .unwrap_or_else(|| crate::config::cli_dir().join(default_name))
    }

    pub fn save(&self, checkpoint: &Checkpoint, path: &Path) -> Result<()> {
        if !self.no_save {
            checkpoint
                .save(path)
                .context("未保存进度，请指定可写的 --state-file 或使用 --no-save")?;
        }
        Ok(())
    }
}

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

pub(super) fn cmd_new_messages(
    progress: Progress,
    mut privacy: crate::ipc::selection::Privacy,
    limit: usize,
    opts: OutputOpts,
) -> Result<()> {
    super::selection::load_privacy(&mut privacy)?;
    anyhow::ensure!(limit > 0, "limit 必须为正");
    let path = progress.path("last_check.json");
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
    progress.save(&checkpoint, &path)
}
