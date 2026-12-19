use super::history::{parse_time, parse_time_end};
use super::output::{emit_warnings, warning_block_markdown, warning_block_text, OutputOpts};
use super::transport;
use crate::ipc::selection::{Order, Position, Scan, Scope, Selection};
use crate::ipc::Request;
use anyhow::Result;

pub fn cmd_export(
    selection: Selection,
    offset: Option<usize>,
    msg_type: Option<String>,
    chat: String,
    since: Option<String>,
    until: Option<String>,
    limit: usize,
    format: String,
    output: Option<String>,
    opts: OutputOpts,
) -> Result<()> {
    let since_ts = since.as_deref().map(parse_time).transpose()?;
    let until_ts = until.as_deref().map(parse_time_end).transpose()?;
    let (with_meta, debug_source) = opts.request_flags();

    let type_val = msg_type
        .as_deref()
        .map(super::history::parse_msg_type_required)
        .transpose()?;
    let req = if selection != Selection::default()
        || offset.is_some()
        || type_val.is_some()
        || format == "jsonl"
    {
        let mut selection = selection;
        if selection.all && selection.order.is_none() {
            selection.order = Some(Order::Asc);
        }
        super::selection::request(Scan {
            scope: Scope::History {
                chat,
                position: Position::default(),
            },
            selection,
            limit,
            offset: offset.unwrap_or_default(),
            since: since_ts,
            until: until_ts,
            msg_type: type_val,
            count_by_chat: false,
            with_meta,
            debug_source,
        })?
    } else {
        Request::History {
            chat,
            limit,
            offset: 0,
            since: since_ts,
            until: until_ts,
            after_ts: None,
            before_ts: None,
            msg_type: None,
            with_meta,
            debug_source,
        }
    };
    if format == "jsonl" {
        return export_jsonl(req, output);
    }
    let resp = transport::send(req)?;
    emit_warnings(&resp.data);
    let messages = resp.data["messages"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("响应缺少 messages 数组"))?;
    let chat_name = resp.data["chat"].as_str().unwrap_or("").to_string();
    let is_group = resp.data["is_group"].as_bool().unwrap_or(false);
    let count = messages.len();

    let text = match format.as_str() {
        "json" => serde_json::to_string_pretty(&resp.data)?,
        "yaml" => serde_yaml::to_string(&resp.data)?,
        "txt" => {
            let group_str = if is_group { "[群]" } else { "" };
            let mut lines = vec![format!(
                "=== {}{} ({} 条) ===\n",
                chat_name, group_str, count
            )];
            if let Some(warn) = warning_block_text(&resp.data) {
                lines.push(warn);
                lines.push(String::new());
            }
            for m in messages {
                let time = m["time"].as_str().unwrap_or("");
                let sender = m["sender"].as_str().unwrap_or("");
                let content = m["content"].as_str().unwrap_or("");
                let sender_str = if !sender.is_empty() {
                    format!("{}: ", sender)
                } else {
                    String::new()
                };
                lines.push(format!("[{}] {}{}", time, sender_str, content));
            }
            lines.join("\n")
        }
        _ => {
            // markdown (default)
            let group_str = if is_group { "（群聊）" } else { "" };
            let mut lines = vec![
                format!("# {}{}", chat_name, group_str),
                format!("\n> 导出 {} 条消息\n", count),
            ];
            if let Some(warn) = warning_block_markdown(&resp.data) {
                lines.push(warn);
            }
            for m in messages {
                let time = m["time"].as_str().unwrap_or("");
                let sender = m["sender"].as_str().unwrap_or("");
                let content = m["content"].as_str().unwrap_or("").replace('\n', "\n> ");
                let sender_md = if !sender.is_empty() {
                    format!("**{}**: ", sender)
                } else {
                    String::new()
                };
                lines.push(format!("### {}\n\n{}{}\n", time, sender_md, content));
            }
            lines.join("\n")
        }
    };

    match output {
        Some(path) => {
            std::fs::write(&path, &text)?;
            println!("已导出 {} 条消息到 {}", count, path);
        }
        None => println!("{}", text),
    }

    Ok(())
}

// JSONL can be consumed a page at a time. Keep the same normalized filters
// for every request, even if an external rules file changes during the export.
pub(crate) fn stream_jsonl(
    mut query: Scan,
    mut sink: impl std::io::Write,
    mut fetch: impl FnMut(&Scan) -> Result<serde_json::Value>,
) -> Result<usize> {
    use anyhow::{ensure, Context};
    let mut written = 0usize;
    let mut expected = None;
    query.selection.all = false;
    query.limit = 1000;
    let mut cursors = std::collections::HashSet::new();
    loop {
        let data = fetch(&query)?;
        emit_warnings(&data);
        let total = data["total"].as_u64().context("缺少匹配总数")?;
        ensure!(
            *expected.get_or_insert(total) == total,
            "导出期间消息总数变化，请固定时间范围并重新导出"
        );
        let rows = data["messages"].as_array().context("缺少消息数组")?;
        let more = data["has_more"].as_bool().context("缺少分页标记")?;
        ensure!(
            rows.len() <= query.limit && (!more || !rows.is_empty()),
            "分页大小异常，已停止导出"
        );
        written = written.checked_add(rows.len()).context("记录数溢出")?;
        ensure!(
            written as u64 <= total && ((written as u64) < total) == more,
            "分页与记录总数不符"
        );
        if more {
            let cursor = data["next_cursor"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("缺少下一页游标")?;
            ensure!(cursors.insert(cursor.to_owned()), "游标重复，已停止导出");
            query.selection.cursor = Some(cursor.to_string());
        }
        super::selection::write_lines(&mut sink, rows)?;
        if !more {
            return Ok(written);
        }
    }
}

// Write into the destination directory so rename never crosses file systems.
// A failed page or broken writer must not replace an existing good export.
fn save_jsonl(
    path: &std::path::Path,
    write: impl FnOnce(&mut dyn std::io::Write) -> Result<usize>,
) -> Result<usize> {
    use std::io::Write;
    let mut name = path
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("无效的文件名"))?
        .to_owned();
    name.push(format!(".welink-{}.part", std::process::id()));
    let temp = path.with_file_name(name);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(&temp)?;
    let result = (|| {
        let mut writer = std::io::BufWriter::new(file);
        let count = write(&mut writer)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        std::fs::rename(&temp, path)?;
        Ok(count)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

fn export_jsonl(req: Request, output: Option<String>) -> Result<()> {
    let Request::Scan { query } = req else {
        anyhow::bail!("JSONL 需要完整查询")
    };
    let write = |writer: &mut dyn std::io::Write| {
        if query.selection.all {
            stream_jsonl(*query, writer, |q| {
                Ok(transport::send(Request::Scan {
                    query: Box::new(q.clone()),
                })?
                .data)
            })
        } else {
            let resp = transport::send(Request::Scan { query })?;
            emit_warnings(&resp.data);
            let rows = resp.data["messages"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("响应缺少 messages 数组"))?;
            super::selection::write_lines(writer, rows)?;
            Ok(rows.len())
        }
    };
    if let Some(path) = output {
        let count = save_jsonl(std::path::Path::new(&path), write)?;
        println!("已导出 {} 条消息到 {}", count, path);
    } else {
        write(&mut std::io::stdout().lock())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    fn sample() -> Scan {
        Scan {
            scope: Scope::History {
                chat: "demo".into(),
                position: Position::default(),
            },
            selection: Selection {
                all: true,
                order: Some(Order::Asc),
                ..Default::default()
            },
            limit: 500,
            offset: 0,
            since: None,
            until: None,
            msg_type: None,
            count_by_chat: false,
            with_meta: false,
            debug_source: false,
        }
    }

    #[test]
    fn streams_multiple_pages_without_the_legacy_cap() {
        let mut bytes = vec![];
        let count=stream_jsonl(sample(),&mut bytes,|q|{
            assert!(!q.selection.all);
            assert_eq!(q.selection.order,Some(Order::Asc));
            let start=q.selection.cursor.as_deref().unwrap_or("0").parse::<usize>()?;
            let stop=(start+q.limit).min(2051);
            Ok(json!({"messages":(start..stop).map(|n|json!({"local_id":n,"content":"演示\n消息"})).collect::<Vec<_>>(),
              "total":2051,"has_more":stop<2051,"next_cursor":stop.to_string()}))
        }).unwrap();
        assert_eq!(count, 2051);
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(text.lines().count(), 2051);
        for (i, line) in text.lines().enumerate() {
            assert_eq!(serde_json::from_str::<Value>(line).unwrap()["local_id"], i);
        }
    }
    #[test]
    fn rejects_stalled_cursors_and_changed_total() {
        for changed in [true, false] {
            let mut calls = 0;
            let result = stream_jsonl(sample(), std::io::sink(), |_| {
                calls += 1;
                Ok(
                    json!({"messages":[{}],"total":if changed && calls>1{6}else{5},"has_more":true,"next_cursor":"repeat"}),
                )
            });
            assert!(result.is_err());
            assert_eq!(calls, 2);
        }
        let mut out = Vec::new();
        let count = stream_jsonl(sample(), &mut out, |_| {
            Ok(json!({"messages":[],"total":0,"has_more":false}))
        })
        .unwrap();
        assert_eq!(count, 0);
        assert!(out.is_empty());
    }
    #[test]
    fn failure_keeps_previous_export_and_cleans_scratch() {
        let dir = std::env::temp_dir().join(format!(
            "welink-synthetic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("模拟.jsonl");
        std::fs::write(&path, b"old").unwrap();
        assert!(save_jsonl(&path, |writer| {
            writer.write_all(b"partial")?;
            anyhow::bail!("simulated failure")
        })
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        save_jsonl(&path, |writer| {
            writer.write_all(b"new")?;
            Ok(1)
        })
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
