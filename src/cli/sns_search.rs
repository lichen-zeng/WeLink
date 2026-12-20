use super::history::range;
use super::output::{print_value, resolve};
use super::transport;
use crate::ipc::Request;
use anyhow::Result;

pub fn cmd_sns_search(
    keyword: String,
    limit: usize,
    since: Option<String>,
    until: Option<String>,
    user: Option<String>,
    json: bool,
) -> Result<()> {
    let (since_ts, until_ts) = range(&mut Default::default(), since.as_deref(), until.as_deref())?;

    let req = Request::SnsSearch {
        keyword,
        limit,
        since: since_ts,
        until: until_ts,
        user,
    };
    let resp = transport::send(req)?;
    super::output::emit_warnings(&resp.data);
    print_value(&resp.data, &resolve(json))
}
