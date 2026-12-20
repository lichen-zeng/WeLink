use super::history::range;
use super::output::{print_value, resolve};
use super::transport;
use crate::ipc::Request;
use anyhow::Result;

pub fn cmd_biz_articles(
    limit: usize,
    account: Option<String>,
    since: Option<String>,
    until: Option<String>,
    unread: bool,
    json: bool,
) -> Result<()> {
    let (since_ts, until_ts) = range(&mut Default::default(), since.as_deref(), until.as_deref())?;

    let req = Request::BizArticles {
        limit,
        account,
        since: since_ts,
        until: until_ts,
        unread,
    };
    let resp = transport::send(req)?;
    super::output::emit_warnings(&resp.data);
    print_value(&resp.data, &resolve(json))
}
