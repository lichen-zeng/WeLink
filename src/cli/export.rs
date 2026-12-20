use super::output::{emit_warnings, warning_block_markdown, warning_block_text, OutputOpts};
use super::selection::QueryArgs;
use super::transport;
use crate::ipc::selection::{Order, Position, Scan, Scope};
use crate::ipc::Request;
use anyhow::Result;

pub fn cmd_export(
    args: QueryArgs,
    chat: String,
    limit: usize,
    format: String,
    output: Option<String>,
    opts: OutputOpts,
) -> Result<()> {
    let mut scan = args.build(
        Scope::History {
            chat,
            position: Position::default(),
        },
        limit,
        opts,
    )?;
    // Use one exact resolution and ordering policy for every output format.
    anyhow::ensure!(
        scan.selection.fields.is_empty() || matches!(format.as_str(), "json" | "jsonl" | "yaml"),
        "--fields 仅用于 JSON、JSONL、YAML 导出"
    );
    scan.selection.full = true;
    if scan.selection.all && scan.selection.order.is_none() {
        scan.selection.order = Some(Order::Asc);
    }
    let req = super::selection::request(scan)?;
    if matches!(format.as_str(), "jsonl" | "csv") {
        return export_rows(req, output, &format);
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
            save_output(std::path::Path::new(&path), |sink| {
                sink.write_all(text.as_bytes())?;
                Ok(count)
            })?;
            println!("已导出 {} 条消息到 {}", count, path);
        }
        None => println!("{}", text),
    }

    Ok(())
}

// A stable tabular projection. JSONL remains the lossless structured format.
const CSV_FIELDS: &[&str] = &[
    "timestamp",
    "time",
    "username",
    "chat",
    "sender_username",
    "sender",
    "type_id",
    "appmsg_type_id",
    "content",
    "url",
    "local_id",
    "sort_seq",
    "server_id",
    "message_id",
];

fn write_csv(sink: &mut impl std::io::Write, rows: &[serde_json::Value]) -> Result<()> {
    for row in rows {
        for (i, field) in CSV_FIELDS.iter().enumerate() {
            if i != 0 {
                sink.write_all(b",")?;
            }
            match &row[*field] {
                serde_json::Value::Null => {}
                serde_json::Value::String(s) => {
                    // Escape line breaks and quotes as one CSV cell. Keep spreadsheet
                    // formula markers inert, including after leading whitespace.
                    let head = s.trim_start_matches(|c: char| {
                        c.is_whitespace() || c.is_control() || c == '\u{feff}'
                    });
                    let guard = if head.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
                    {
                        "'"
                    } else {
                        ""
                    };
                    write!(sink, "\"{}{}\"", guard, s.replace('"', "\"\""))?;
                }
                other => write!(sink, "{other}")?,
            }
        }
        sink.write_all(b"\r\n")?;
    }
    sink.flush()?;
    Ok(())
}

pub(crate) fn stream_rows(
    mut query: Scan,
    mut sink: impl std::io::Write,
    format: &str,
    mut fetch: impl FnMut(&Scan) -> Result<serde_json::Value>,
) -> Result<usize> {
    use anyhow::{ensure, Context};
    let all = query.selection.all;
    if all {
        query.selection.all = false;
        query.limit = 1000;
    }
    let mut written = 0usize;
    let mut expected = None;
    let mut cursors = std::collections::HashSet::new();
    loop {
        let data = fetch(&query)?;
        emit_warnings(&data);
        let rows = data["messages"].as_array().context("缺少消息数组")?;
        let more = all && data["has_more"].as_bool().context("缺少分页标记")?;
        ensure!(
            rows.len() <= query.limit && (!more || !rows.is_empty()),
            "分页大小异常，已停止导出"
        );
        if written == 0 && format == "csv" {
            write!(sink, "{}\r\n", CSV_FIELDS.join(","))?;
        }
        written = written.checked_add(rows.len()).context("记录数溢出")?;
        if all {
            let total = data["total"].as_u64().context("缺少匹配总数")?;
            ensure!(
                *expected.get_or_insert(total) == total,
                "导出期间消息总数变化，请固定时间范围并重新导出"
            );
            ensure!(
                written as u64 <= total && ((written as u64) < total) == more,
                "分页与记录总数不符"
            );
        }
        if more {
            let cursor = data["next_cursor"]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("缺少下一页游标")?;
            ensure!(cursors.insert(cursor.to_owned()), "游标重复，已停止导出");
            query.selection.cursor = Some(cursor.to_string());
        }
        if format == "csv" {
            write_csv(&mut sink, rows)?;
        } else {
            super::selection::write_lines(&mut sink, rows)?;
        }
        if !more {
            return Ok(written);
        }
    }
}

// Write into the destination directory so rename never crosses file systems.
// A failed page or broken writer must not replace an existing good export.
pub(super) fn save_output(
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

fn export_rows(req: Request, output: Option<String>, format: &str) -> Result<()> {
    let Request::Scan { query } = req else {
        anyhow::bail!("逐行导出需要完整查询")
    };
    let write = |writer: &mut dyn std::io::Write| {
        stream_rows(*query, writer, format, |q| {
            Ok(transport::send(Request::Scan {
                query: Box::new(q.clone()),
            })?
            .data)
        })
    };
    if let Some(path) = output {
        let count = save_output(std::path::Path::new(&path), write)?;
        println!("已导出 {} 条消息到 {}", count, path);
    } else {
        write(&mut std::io::stdout().lock())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::selection::Selection;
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
            count_by_chat: false,
            with_meta: false,
            debug_source: false,
        }
    }

    #[test]
    fn streams_multiple_pages_without_the_legacy_cap() {
        let mut bytes = vec![];
        let count=stream_rows(sample(),&mut bytes,"jsonl",|q|{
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
            let result = stream_rows(sample(), std::io::sink(), "jsonl", |_| {
                calls += 1;
                Ok(
                    json!({"messages":[{}],"total":if changed && calls>1{6}else{5},"has_more":true,"next_cursor":"repeat"}),
                )
            });
            assert!(result.is_err());
            assert_eq!(calls, 2);
        }
        let mut out = Vec::new();
        let count = stream_rows(sample(), &mut out, "jsonl", |_| {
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
        assert!(save_output(&path, |writer| {
            writer.write_all(b"partial")?;
            anyhow::bail!("simulated failure")
        })
        .is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        save_output(&path, |writer| {
            writer.write_all(b"new")?;
            Ok(1)
        })
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn csv_escapes_cells_and_preserves_long_ids() {
        let mut out = vec![];
        let mut q = sample();
        q.selection.all = false;
        let n=stream_rows(q,&mut out,"csv",|_|Ok(json!({"messages":[{
            "sender":" =1+1","content":"一,\"二\"\r\n三","server_id":"9007199254740993","chat":"@SUM(A1)","timestamp":1
        }]}))).unwrap();
        assert_eq!(n, 1);
        let data = String::from_utf8(out).unwrap();
        assert!(data.starts_with(&format!("{}\r\n1,", CSV_FIELDS.join(","))));
        assert!(data.contains("\"' =1+1\""));
        assert!(data.contains("\"'@SUM(A1)\""));
        assert!(data.contains("\"一,\"\"二\"\"\r\n三\""));
        assert!(data.contains("\"9007199254740993\""));
        assert!(data.ends_with("\r\n"));
    }

    #[test]
    fn empty_and_paged_csv_have_exactly_one_header() {
        for count in [0, 2005] {
            let mut out = vec![];
            let n=stream_rows(sample(),&mut out,"csv",|q|{
                let start=q.selection.cursor.as_deref().unwrap_or("0").parse::<usize>()?;
                let stop=(start+q.limit).min(count);
                Ok(json!({"messages":(start..stop).map(|i|json!({"timestamp":i})).collect::<Vec<_>>(),
                    "total":count,"has_more":stop<count,"next_cursor":stop.to_string()}))
            }).unwrap();
            let data = String::from_utf8(out).unwrap();
            assert_eq!(n, count);
            assert_eq!(data.matches("timestamp,").count(), 1);
            assert_eq!(data.lines().count(), count + 1);
            for (i, row) in data.lines().skip(1).enumerate() {
                assert_eq!(row.split(',').next().unwrap(), i.to_string());
            }
        }
    }
}
