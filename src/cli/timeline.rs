use super::output::OutputOpts;
use super::selection::{self, QueryArgs};
use crate::ipc::selection::Scope;
use anyhow::Result;

pub fn cmd_timeline(
    args: QueryArgs,
    count_by_chat: bool,
    chats: Vec<String>,
    limit: usize,
    after: Option<String>,
    opts: OutputOpts,
) -> Result<()> {
    let mut scan = args.build(Scope::Timeline { chats }, limit, opts)?;
    scan.until = selection::upper(
        scan.until,
        after
            .as_deref()
            .map(super::history::parse_time_or_unix)
            .transpose()?,
    )?;
    scan.count_by_chat = count_by_chat;
    selection::show(scan, opts)
}
