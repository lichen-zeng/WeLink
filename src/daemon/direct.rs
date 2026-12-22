//! 只读数据源。沿用现有配置与已初始化的凭据，不运行 daemon 的预热或写盘逻辑。
use super::{
    cache::DbCache, collect_db_keys, execute, extract_keys, is_biz_msg_db_key, is_msg_db_key, query,
};
use crate::{
    config,
    ipc::{Request, Response},
};
use anyhow::{Context, Result};
use std::sync::Arc;

pub(crate) fn run(req: Request) -> Result<Response> {
    let cfg = config::load_config().context("direct 无法加载配置")?;
    let bytes = std::fs::read(&cfg.keys_file).context("direct 无法读取已配置的密钥文件")?;
    let raw = serde_json::from_slice(&bytes).context("密钥文件格式错误")?;
    let keys = extract_keys(&raw);
    let messages = collect_db_keys(&keys, is_msg_db_key);
    let articles = collect_db_keys(&keys, is_biz_msg_db_key);
    let db = DbCache::direct(cfg.db_dir, keys);
    tokio::runtime::Builder::new_current_thread()
        .build()?
        .block_on(async {
            let mut names = query::load_names(&db).await?;
            names.msg_db_keys = messages;
            names.biz_msg_db_keys = articles;
            let data = execute::execute(req, &db, Arc::new(names)).await?;
            Ok(Response::ok(data))
        })
}
