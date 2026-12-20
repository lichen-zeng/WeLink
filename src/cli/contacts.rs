use super::output::{print_value, resolve};
use super::transport;
use crate::ipc::Request;
use anyhow::Result;

pub fn cmd_contacts(
    query: Option<String>,
    chat_type: Vec<String>,
    limit: usize,
    json: bool,
) -> Result<()> {
    let resp = transport::send(Request::Contacts {
        query,
        chat_type,
        limit,
    })?;
    super::output::emit_warnings(&resp.data);
    print_value(&resp.data, &resolve(json))
}
