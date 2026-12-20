use super::output::OutputOpts;
use super::selection::{self, QueryArgs};
use crate::ipc::selection::Scope;
use anyhow::Result;

pub fn cmd_search(
    mut args: QueryArgs,
    count_by_chat: bool,
    keyword: Vec<String>,
    chats: Vec<String>,
    limit: usize,
    opts: OutputOpts,
) -> Result<()> {
    args.selection.filters.terms.extend(keyword);
    let mut scan = args.build(Scope::Search { chats }, limit, opts)?;
    scan.count_by_chat = count_by_chat;
    selection::show(scan, opts)
}
