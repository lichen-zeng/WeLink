//! Command-independent handling for explicit message scans.
use super::output::{emit_warnings, print_response, OutputOpts};
use super::transport;
use crate::ipc::{
    selection::{Privacy, Scan},
    Request,
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::io::Write;

fn merge_rules(privacy: &mut Privacy, bytes: &[u8]) -> Result<()> {
    let rules: Privacy = serde_json::from_slice(bytes).context("隐私规则 JSON 无效")?;
    rules.validate()?;
    privacy.exclude_chat.extend(rules.exclude_chat);
    privacy.exclude_sender.extend(rules.exclude_sender);
    for (group, ids) in rules.exclude_members {
        privacy
            .exclude_members
            .entry(group)
            .or_default()
            .extend(ids);
    }
    Ok(())
}

pub fn load_privacy(privacy: &mut Privacy) -> Result<()> {
    if let Some(path) = privacy.privacy_file.take() {
        merge_rules(privacy, &std::fs::read(path).context("无法读取隐私规则")?)?;
    }
    privacy.validate()
}

pub fn visible_rows(rows: &mut Vec<Value>, privacy: &Privacy) {
    if privacy == &Privacy::default() {
        return;
    }
    rows.retain(|row| {
        let Some(chat) = row["username"].as_str().filter(|c| !c.is_empty()) else {
            return false;
        };
        !privacy.exclude_chat.iter().any(|id| id == chat)
            && privacy.allows_sender(chat, row["sender_username"].as_str().unwrap_or(""))
    });
}

pub fn request(mut scan: Scan) -> Result<Request> {
    load_privacy(&mut scan.selection.privacy)?;
    if scan.selection.from_me {
        let id = std::env::var("WELINK_SELF_ID")
            .context("--from-me 需要 WELINK_SELF_ID，请显式提供本人账号 ID")?;
        scan.selection.sender = vec![id];
        scan.selection.from_me = false;
    }
    scan.validate()?;
    Ok(Request::Scan {
        query: Box::new(scan),
    })
}

pub fn show(scan: Scan, opts: OutputOpts) -> Result<()> {
    let response = transport::send(request(scan)?)?;
    emit_warnings(&response.data);
    print_response(&response.data, &opts)
}

// Keep the legacy strict timestamp cursor semantics when combining filters.
pub fn lower(since: Option<i64>, before: Option<i64>) -> Result<Option<i64>> {
    let bound = before
        .map(|b| b.checked_add(1).context("before 超出时间范围"))
        .transpose()?;
    Ok(since.into_iter().chain(bound).max())
}
pub fn upper(until: Option<i64>, after: Option<i64>) -> Result<Option<i64>> {
    let bound = after
        .map(|a| a.checked_sub(1).context("after 超出时间范围"))
        .transpose()?;
    Ok(until.into_iter().chain(bound).min())
}

pub fn write_lines(mut sink: impl Write, messages: &[Value]) -> Result<()> {
    for message in messages {
        serde_json::to_writer(&mut sink, message)?;
        sink.write_all(b"\n")?;
    }
    sink.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Commands};
    use clap::Parser;
    use serde_json::json;

    #[test]
    fn flags_are_typed_and_conflicts_are_errors() {
        let cmd = Cli::try_parse_from([
            "welink",
            "history",
            "测试",
            "--around-sort-seq",
            "12",
            "--context",
            "0",
        ])
        .unwrap()
        .command;
        assert!(
            matches!(cmd, Commands::History {position:p,..} if p.context==Some(0) && p.around_sort_seq==Some(12))
        );
        for args in [
            "history x --context 1",
            "history x --around-id a --around-server-id 42",
            "history x --around-id a --limit 3",
            "export x --all --limit 2",
            "search abc --count-by-chat --offset 2",
            "watch --json --jsonl",
            "timeline --cursor a --offset 2",
            "history x --order bad",
        ] {
            assert!(
                Cli::try_parse_from(std::iter::once("welink").chain(args.split_whitespace()))
                    .is_err(),
                "{args}"
            );
        }
        for args in [
            "watch --jsonl",
            "export x --format jsonl --all --order asc --type text",
            "search abc --talker x --in y --sender p --count-by-chat",
            "history x --after-sort-seq 42 --order asc --limit 1",
            "timeline --in x --deep --chat-type private,group --exclude-chat t --exclude-sender q",
        ] {
            Cli::try_parse_from(std::iter::once("welink").chain(args.split_whitespace())).unwrap();
        }
    }
    #[test]
    fn legacy_cursors_are_exclusive_and_intersect_date_limits() {
        assert_eq!(upper(Some(9), Some(9)).unwrap(), Some(8));
        assert_eq!(lower(Some(5), Some(3)).unwrap(), Some(5));
        assert!(upper(None, Some(i64::MIN)).is_err());
        assert!(lower(None, Some(i64::MAX)).is_err());
    }
    #[test]
    fn jsonl_has_exactly_one_row_per_event() {
        let rows = [
            json!({"content":"测试\n第二行"}),
            json!({"message":"\t\"%"}),
        ];
        let mut sink = Vec::new();
        write_lines(&mut sink, &[]).unwrap();
        assert!(sink.is_empty());
        write_lines(&mut sink, &rows).unwrap();
        assert_eq!(
            String::from_utf8(sink)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .collect::<Vec<_>>(),
            rows
        );
        assert!(write_lines(&mut [0u8; 1][..], &rows).is_err());
    }

    #[test]
    fn rules_merge_and_filter_before_printing() {
        let mut p = Privacy {
            exclude_chat: vec!["other".into()],
            ..Default::default()
        };
        merge_rules(&mut p,br#"{"exclude_chat":["hidden"],"exclude_sender":["x"],"exclude_members":{"a@chatroom":["y"]}}"#).unwrap();
        let mut rows = vec![
            json!({"username":"hidden","sender_username":"z"}),
            json!({"username":"other","sender_username":"z"}),
            json!({"username":"a@chatroom","sender_username":"y"}),
            json!({"username":"b@chatroom","sender_username":"y"}),
            json!({"username":"b@chatroom","sender_username":"x"}),
            json!({"username":"a@chatroom"}),
            json!({}),
        ];
        visible_rows(&mut rows, &p);
        assert_eq!(
            rows,
            vec![json!({"username":"b@chatroom","sender_username":"y"})]
        );
    }
    #[test]
    fn invalid_or_misspelled_rules_fail_closed() {
        for bad in [
            r#"{"exclude_chats":["id"]}"#,
            r#"{"exclude_sender":[""]}"#,
            r#"{"exclude_members":{"bad":["x"]}}"#,
            r#"{"privacy_file":"bad"}"#,
            r#"{"exclude_chat":["id "]}"#,
            "{",
        ] {
            assert!(
                merge_rules(&mut Privacy::default(), bad.as_bytes()).is_err(),
                "{bad}"
            );
        }
    }
}
