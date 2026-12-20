//! Command-independent handling for explicit message scans.
use super::output::{emit_warnings, print_response, OutputOpts};
use super::transport;
use crate::ipc::{
    selection::{Privacy, Scan, Scope, Selection},
    Request,
};
use anyhow::{Context, Result};
use serde_json::Value;
use std::io::Write;

pub(super) fn positive_limit(value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .ok()
        .filter(|n| *n > 0 && *n <= i64::MAX as usize)
        .ok_or_else(|| "limit 必须是正整数，且不能超过 64 位有符号整数范围".into())
}

#[derive(clap::Args, Default)]
pub struct QueryArgs {
    #[command(flatten)]
    pub selection: Selection,
    /// 跳过指定数量的匹配记录。连续翻页建议使用 --cursor
    #[arg(long)]
    offset: Option<usize>,
    /// 起始时间，如 7d、12h、today、本地日期时间、RFC3339、Unix 秒
    #[arg(long)]
    since: Option<String>,
    /// 结束时间，日期包含当日
    #[arg(long)]
    until: Option<String>,
}

impl QueryArgs {
    pub fn build(mut self, scope: Scope, limit: usize, opts: OutputOpts) -> Result<Scan> {
        let (since, until) = super::history::range(
            &mut self.selection,
            self.since.as_deref(),
            self.until.as_deref(),
        )?;
        // Explicit --offset 0 must use the same source as the next page.
        if self.offset.is_some() && matches!(scope, Scope::Search { .. } | Scope::Timeline { .. }) {
            self.selection.full = true;
        }
        let (with_meta, debug_source) = opts.request_flags();
        Ok(Scan {
            scope,
            selection: self.selection,
            limit,
            offset: self.offset.unwrap_or_default(),
            since,
            until,
            count_by_chat: false,
            with_meta,
            debug_source,
        })
    }
}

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
    rows.retain_mut(|row| {
        if let Some(obj) = row.as_object_mut() {
            obj.remove("quote");
            obj.remove("forward");
        }
        let Some(chat) = row["username"].as_str().filter(|c| !c.is_empty()) else {
            return false;
        };
        !privacy.exclude_chat.iter().any(|id| id == chat)
            && privacy.allows_sender(chat, row["sender_username"].as_str().unwrap_or(""))
    });
}

pub fn request(mut scan: Scan) -> Result<Request> {
    load_privacy(&mut scan.selection.filters.privacy)?;
    if scan.selection.filters.from_me {
        let id = std::env::var("WELINK_SELF_ID")
            .context("--from-me 需要 WELINK_SELF_ID，请显式提供本人账号 ID")?;
        scan.selection.filters.sender = vec![id];
        scan.selection.filters.from_me = false;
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
        .map(|b| b.checked_add(1).context("--newer-than 超出时间范围"))
        .transpose()?;
    Ok(since.into_iter().chain(bound).max())
}
pub fn upper(until: Option<i64>, after: Option<i64>) -> Result<Option<i64>> {
    let bound = after
        .map(|a| a.checked_sub(1).context("--older-than 超出时间范围"))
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
            "stats a --in b",
            "stats --bucket year",
            "stats --from-me --sender test",
            "stats --type not_a_kind",
        ] {
            assert!(
                Cli::try_parse_from(std::iter::once("welink").chain(args.split_whitespace()))
                    .is_err(),
                "{args}"
            );
        }
        for args in [
            "watch --jsonl",
            "stats --in a --in b --keyword test --top 3 --bucket week --type file --since 7d --exclude-chat test",
            "stats test --type miniprogram --bucket month",
            "export test --format csv --all --type quote",
            "export x --format jsonl --all --order asc --type text",
            "search abc --in x --in y --sender p --count-by-chat",
            "history x --after-sort-seq 42 --order asc --limit 1",
            "timeline --in x --full --chat-type private,group --exclude-chat t --exclude-sender q",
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

    fn parsed_search(args: &[&str]) -> Result<Request> {
        let cmd = Cli::try_parse_from(
            ["welink", "search", "demo"]
                .into_iter()
                .chain(args.iter().copied()),
        )?
        .command;
        let Commands::Search {
            mut args,
            keyword,
            chats,
            limit,
            count_by_chat,
            ..
        } = cmd
        else {
            unreachable!()
        };
        args.selection.filters.terms.extend(keyword);
        let mut scan = args.build(
            Scope::Search { chats },
            limit,
            OutputOpts {
                json: true,
                with_meta: false,
                debug_source: false,
            },
        )?;
        scan.count_by_chat = count_by_chat;
        request(scan)
    }

    #[test]
    fn fast_path_never_drops_a_filter() {
        let Request::Scan { query } = parsed_search(&["--in", "xyz"]).unwrap() else {
            panic!()
        };
        assert!(query.simple());
        for args in [
            &["--type", "file"][..],
            &["--exclude-chat", "x"],
            &["--offset", "0"],
            &["--sender", "z"],
            &["--since", "1d"],
            &["--chat-type", "group"],
            &["--count-by-chat"],
        ] {
            let req = parsed_search(args).unwrap();
            assert!(matches!(req, Request::Scan { .. }), "{args:?}");
            let wire = serde_json::to_string(&req).unwrap();
            let Request::Scan { query } = serde_json::from_str(&wire).unwrap() else {
                panic!()
            };
            query.validate().unwrap();
            assert!(!query.simple(), "{args:?}");
        }
    }

    #[test]
    fn explicit_first_page_uses_same_source_as_subsequent_pages() {
        let parse = |args: &[&str]| {
            let cmd = Cli::try_parse_from(
                ["welink", "timeline"]
                    .into_iter()
                    .chain(args.iter().copied()),
            )
            .unwrap()
            .command;
            let Commands::Timeline {
                args, chats, limit, ..
            } = cmd
            else {
                panic!()
            };
            args.build(
                Scope::Timeline { chats },
                limit,
                OutputOpts {
                    json: true,
                    with_meta: false,
                    debug_source: false,
                },
            )
            .unwrap()
        };
        assert!(parse(&[]).simple());
        assert!(parse(&["--fields", "content"]).simple());
        for n in ["0", "50"] {
            let q = parse(&["--offset", n]);
            assert!(!q.simple());
            assert!(q.selection.full);
        }
        let Request::Scan { query } = parsed_search(&["--fields", "content"]).unwrap() else {
            panic!()
        };
        assert!(query.simple());
    }

    #[test]
    fn invalid_limits_fail_before_connecting() {
        for cmd in [
            "sessions",
            "contacts",
            "unread",
            "timeline",
            "search a",
            "history a",
            "favorites",
            "articles",
            "moments feed",
            "media list a",
            "new-messages",
            "watch",
            "export a",
        ] {
            for limit in ["0", "9223372036854775808"] {
                let args = std::iter::once("welink")
                    .chain(cmd.split_whitespace())
                    .chain(["--limit", limit]);
                assert!(Cli::try_parse_from(args).is_err(), "{cmd} {limit}");
            }
        }
    }

    #[test]
    fn malformed_boundaries_fail_before_ipc() {
        for args in [
            &["-n", "0"][..],
            &["--since", "2025-03-01", "--until", "2025-02-28"],
            &["--cursor", "!"],
            &["--exclude-chat", " "],
        ] {
            assert!(parsed_search(args).is_err(), "{args:?}");
        }
    }
}

#[cfg(test)]
#[test]
fn canonical_query_names_without_legacy_aliases() {
    use super::Cli;
    use clap::Parser;
    let parse =
        |s: &str| Cli::try_parse_from(std::iter::once("welink").chain(s.split_whitespace()));
    for s in [
        "sessions",
        "moments feed --author A",
        "moments search abc",
        "moments notifications",
        "articles --account test",
        "media list chat --type image",
        "media export id -o x.jpg",
        "contacts --chat-type group,official",
        "unread --chat-type official",
        "watch --interval-ms 250",
        "history g --older-than 12 --newer-than 1",
        "search a b --match all --type file,link --type quote --fields time,content",
        "export g --keyword test -f csv",
        "doctor",
    ] {
        parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
    }
    for s in [
        "sns-feed",
        "sns-search word",
        "sns-notifications",
        "biz-articles",
        "attachments g",
        "extract id -o x",
        "unread --filter official",
        "search a --talker x",
        "search a --deep",
        "watch --interval 20",
        "moments feed --user A",
        "media list g --kind image",
        "history g --before 12",
        "history g --after 12",
        "history g --fields invalid",
    ] {
        assert!(parse(s).is_err(), "{s}");
    }
}
