use super::output::{print_value, resolve};
use super::transport;
use crate::ipc::Request;
use anyhow::Result;

pub fn cmd_members(chat: String, json: bool) -> Result<()> {
    let resp = transport::send(Request::Members { chat })?;
    super::output::emit_warnings(&resp.data);
    print_value(&resp.data, &resolve(json))
}
