//! Pure in-memory fixtures. No user config, database paths or daemon startup.
use super::*;
use crate::ipc::{
    selection::{Bucket, Selection},
    Request,
};

const A: &str = "wxid_a";
const B: &str = "wxid_b";
const G: &str = "project@chatroom";
const BIG: i64 = 9_007_199_254_740_993;

fn names() -> Names {
    let map = HashMap::from([
        (A.into(), "同名".into()),
        (B.into(), "同名".into()),
        (G.into(), "项目小组".into()),
    ]);
    Names {
        map,
        profiles: Default::default(),
        md5_to_uname: HashMap::new(),
        msg_db_keys: vec![],
        biz_msg_db_keys: vec![],
        verify_flags: HashMap::new(),
    }
}
fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE Name2Id(user_name TEXT); INSERT INTO Name2Id VALUES ('wxid_a'),('wxid_b'),('project@chatroom');").unwrap();
    c
}
fn add(
    c: &Connection,
    chat: &str,
    id: i64,
    ts: i64,
    seq: i64,
    sender: i64,
    ty: i64,
    content: &str,
) {
    let t = table_name(chat);
    c.execute_batch(&format!("CREATE TABLE IF NOT EXISTS {t}(local_id INTEGER PRIMARY KEY, server_id INTEGER, sort_seq INTEGER, create_time INTEGER, local_type INTEGER, real_sender_id INTEGER, message_content TEXT, WCDB_CT_message_content INTEGER)")).unwrap();
    c.execute(
        &format!("INSERT INTO {t} VALUES(?,?,?,?,?,?,?,0)"),
        rusqlite::params![id, BIG + seq, seq, ts, ty, sender, content],
    )
    .unwrap();
}
fn shards() -> Vec<(String, Connection)> {
    let a = db();
    let b = db();
    add(&a, G, 1, 100, 1, 1, 1, "Alpha 开始");
    add(&a, G, 2, 101, 2, 2, 1, "aLpHa A");
    add(&b, G, 2, 101, 2, 1, 1, "Alpha B");
    add(&b, G, 3, 101, 3, 1, 1, "Alpha C");
    add(&b, G, 4, 102, 4, 2, 3, "图片");
    add(&b, G, 5, 103, 5, 0, 1, "未知发送者");
    add(&b, A, 1, 101, 2, 1, 1, "Alpha D");
    add(&a, B, 1, 100, 1, 2, 1, "Alpha E");
    vec![("a".into(), a), ("b".into(), b)]
}
fn query(scope: Scope) -> Scan {
    Scan {
        scope,
        selection: Selection {
            full: true,
            ..Default::default()
        },
        offset: 0,
        limit: 2,
        since: None,
        until: None,
        count_by_chat: false,
        with_meta: false,
        debug_source: false,
    }
}
fn history(p: Position) -> Scan {
    query(Scope::History {
        chat: G.into(),
        position: p,
    })
}
fn all_chats() -> Scan {
    query(Scope::Timeline { chats: vec![] })
}
fn execute(
    q: &Scan,
    n: &Names,
    connections: Vec<(String, Connection)>,
    meta: Value,
) -> Result<Value> {
    super::execute(q, n, connections, meta, None)
}

fn run_fixture(q: &Scan) -> Result<Value> {
    execute(q, &names(), shards(), json!({}))
}
fn codes(data: &Value) -> Vec<i64> {
    data["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["sort_seq"].as_i64().unwrap())
        .collect()
}

#[test]
fn same_second_duplicate_sequence_and_local_ids_page_in_both_directions() {
    for dir in [Order::Asc, Order::Desc] {
        let mut q = all_chats();
        q.selection.order = Some(dir);
        q.selection.all = true;
        let expected = run_fixture(&q).unwrap();
        assert_eq!(expected["total"], 8);
        q.selection.all = false;
        let mut actual = Vec::new();
        for i in 0..4 {
            let mut input = shards();
            if i % 2 == 0 {
                input.reverse();
            }
            let page = execute(&q, &names(), input, json!({})).unwrap();
            assert_eq!(page["has_more"], i < 3);
            q.selection.cursor = page["next_cursor"].as_str().map(str::to_owned);
            actual.extend(page["messages"].as_array().unwrap().iter().cloned());
        }
        assert_eq!(
            actual
                .iter()
                .map(|m| m["message_id"].as_str().unwrap())
                .collect::<HashSet<_>>()
                .len(),
            8
        );
        assert_eq!(Value::Array(actual), expected["messages"]);
    }
}

#[test]
fn server_anchor_crosses_shards_and_preserves_64_bit_ids() {
    let q = history(Position {
        around_server_id: Some(BIG + 3),
        context: Some(2),
        ..Default::default()
    });
    let data = run_fixture(&q).unwrap();
    assert_eq!(codes(&data), vec![2, 2, 3, 4, 5]);
    let anchor = &data["messages"][2];
    assert_eq!(anchor["server_id"], (BIG + 3).to_string());
    assert_eq!(anchor["is_anchor"], true);
    assert_eq!(anchor["message_id"], data["anchor_id"]);
    assert_eq!(data["messages"][0]["content"], "aLpHa A");
    assert_eq!(data["meta"]["shards_hit"], 2);
}

#[test]
fn search_to_unambiguous_context_and_reject_filtered_anchor() {
    let mut search = query(Scope::Search {
        chats: vec!["项目".into(), G.into()],
    });
    search.selection.filters.terms = vec!["Alpha B".into()];
    let hit = run_fixture(&search).unwrap();
    assert_eq!(hit["count"], 1);
    let mut q = history(Position {
        around_id: Some(hit["results"][0]["message_id"].as_str().unwrap().into()),
        context: Some(1),
        ..Default::default()
    });
    let data = run_fixture(&q).unwrap();
    assert_eq!(codes(&data), vec![2, 2, 3]);
    assert_eq!(data["messages"][1]["content"], "Alpha B");
    q.selection.filters.privacy.exclude_sender = vec![A.into()];
    assert!(run_fixture(&q).is_err());
    for seq in [2, 999] {
        assert!(run_fixture(&history(Position {
            around_sort_seq: Some(seq),
            ..Default::default()
        }))
        .is_err());
    }
    let point = history(Position {
        around_sort_seq: Some(1),
        context: Some(0),
        ..Default::default()
    });
    assert_eq!(codes(&run_fixture(&point).unwrap()), vec![1]);
}

#[test]
fn strict_sequence_bounds_and_order_apply_before_slicing() {
    let mut q = history(Position {
        after_sort_seq: Some(1),
        before_sort_seq: Some(5),
        ..Default::default()
    });
    let page = run_fixture(&q).unwrap();
    assert_eq!(codes(&page), vec![2, 2]);
    assert_eq!(page["total"], 4);
    q.offset = 1;
    q.selection.order = Some(Order::Desc);
    assert_eq!(codes(&run_fixture(&q).unwrap()), vec![3, 2]);
    q.offset = 10;
    let empty = run_fixture(&q).unwrap();
    assert_eq!(empty["has_more"], false);
    assert_eq!(empty["count"], 0);
}

#[test]
fn search_counts_after_filtering_before_pagination() {
    let mut q = query(Scope::Search { chats: vec![] });
    q.selection.filters.terms = vec!["ALPHA".into()];
    q.limit = 1;
    q.since = Some(101);
    q.until = Some(101);
    q.selection.filters.msg_type = vec![MessageType::Base(1)];
    q.selection.filters.sender = vec![A.into()];
    q.count_by_chat = true;
    let counts = run_fixture(&q).unwrap();
    assert_eq!(counts["total"], 3);
    assert_eq!(counts["count"], 2);
    assert_eq!(counts["counts"][0]["username"], G);
    assert_eq!(counts["counts"][0]["count"], 2);
    assert!(counts.get("results").is_none());
    q.selection.filters.chat_type = vec!["group".into()];
    q.count_by_chat = false;
    q.offset = 1;
    let data = run_fixture(&q).unwrap();
    assert_eq!(data["total"], 2);
    assert_eq!(data["results"][0]["content"], "Alpha B");
    assert_eq!(data["has_more"], false);
    q.selection.filters.privacy.exclude_chat = vec![G.into()];
    assert_eq!(run_fixture(&q).unwrap()["total"], 0);
}

#[test]
fn exclusions_handle_unknown_sender_and_missing_contact() {
    let mut q = all_chats();
    q.selection.filters.privacy.exclude_sender = vec![A.into()];
    q.selection.filters.privacy.exclude_chat = vec![B.into()];
    q.selection.all = true;
    let data = run_fixture(&q).unwrap();
    assert_eq!(codes(&data), vec![4, 2]);
    let c = db();
    add(&c, "deleted", 1, 105, 7, 2, 1, "隐藏");
    q.selection
        .filters
        .privacy
        .exclude_chat
        .push("deleted".into());
    assert_eq!(
        execute(&q, &names(), vec![("a".into(), c)], json!({})).unwrap()["total"],
        0
    );
    let bad = query(Scope::Timeline {
        chats: vec!["同名".into()],
    });
    assert!(run_fixture(&bad).is_err());
}

#[test]
fn all_includes_cold_chats_and_more_than_500_messages() {
    let c = db();
    for i in 0..50 {
        add(&c, &format!("unknown_{i}"), 1, 80, 1, 1, 1, "旧消息");
    }
    for i in 1..=503 {
        add(&c, G, i, 200 + i, i, 1, 1, "测试");
    }
    let mut q = all_chats();
    q.selection.all = true;
    let data = execute(&q, &names(), vec![("a".into(), c)], json!({})).unwrap();
    assert_eq!(data["count"], 553);
    assert_eq!(data["meta"]["sessions_scanned"], 51);
    assert_eq!(data["meta"]["unidentified_tables"], 50);
    assert_eq!(data["messages"][502]["username"], G);
    assert_eq!(data["messages"][503]["chat_type"], "unknown");
}

#[test]
fn missing_optional_columns_are_null_and_sequence_queries_fail() {
    let fixture = || {
        let c = db();
        c.execute_batch(&format!("CREATE TABLE {} AS SELECT 2 local_id, 5 create_time, 1 local_type, 1 real_sender_id, 'xyz' message_content, 0 WCDB_CT_message_content; CREATE TABLE Msg_not_a_digest (a);",table_name(G))).unwrap();
        vec![("a".into(), c)]
    };
    let data = execute(&all_chats(), &names(), fixture(), json!({})).unwrap();
    assert_eq!(data["count"], 1);
    assert!(data["messages"][0]["sort_seq"].is_null());
    assert!(data["messages"][0]["server_id"].is_null());
    let q = history(Position {
        after_sort_seq: Some(1),
        ..Default::default()
    });
    assert!(execute(&q, &names(), fixture(), json!({})).is_err());
}

#[test]
fn ipc_roundtrip_and_invalid_positions() {
    let q = history(Position {
        after_sort_seq: Some(1),
        ..Default::default()
    });
    let encoded = serde_json::to_value(Request::Scan { query: Box::new(q) }).unwrap();
    assert_eq!(encoded["cmd"], "scan");
    let Request::Scan { mut query } = serde_json::from_value(encoded).unwrap() else {
        panic!()
    };
    let data = run_fixture(&query).unwrap();
    query.selection.cursor = Some(data["next_cursor"].as_str().unwrap().into());
    query.selection.order = Some(Order::Desc);
    assert!(run_fixture(&query).is_err());
    query.selection.cursor = Some("!".into());
    assert!(run_fixture(&query).is_err());
    query.selection.cursor = None;
    query.offset = usize::MAX;
    assert!(query.validate().is_err());
}

#[test]
fn member_rules_are_per_group_and_apply_to_counts() {
    let mut q = all_chats();
    q.selection
        .filters
        .privacy
        .exclude_members
        .insert(G.into(), vec![A.into()]);
    q.count_by_chat = true;
    let data = run_fixture(&q).unwrap();
    assert_eq!(data["total"], 4);
    assert_eq!(data["counts"][0]["count"], 2);
    assert_eq!(data["count"], 3);
}
#[test]
fn cursor_detects_filter_changes_but_accepts_new_page_size() {
    let mut q = all_chats();
    q.selection.cursor = Some(
        run_fixture(&q).unwrap()["next_cursor"]
            .as_str()
            .unwrap()
            .to_string(),
    );
    q.limit = 3;
    assert_eq!(run_fixture(&q).unwrap()["count"], 3);
    q.selection.filters.privacy.exclude_sender = vec![B.into()];
    assert!(run_fixture(&q).is_err());
}

#[test]
fn incrementals_preserve_every_second_across_batches() {
    let c = db();
    for id in 1..=105 {
        add(
            &c,
            G,
            id,
            if id <= 100 { 100 } else { id + 1 },
            id,
            1,
            1,
            "事件",
        );
    }
    let mut state = HashMap::from([(G.to_string(), 99), (A.to_string(), 99)]);
    let mut seen = vec![];
    for round in 0..4 {
        let mut rows: Vec<_> = incoming_rows(&c, G, "a", &names(), state[G], 2)
            .unwrap()
            .into_iter()
            .map(|(_, msg)| msg)
            .collect();
        if state[A] < 101 {
            rows.push(json!({"username":A,"local_id":0,"timestamp":101}));
            rows.sort_by_key(|m| m["timestamp"].as_i64());
        }
        let more = finish_batch(&mut rows, 2, &mut state);
        assert_eq!(more, round < 3);
        if round == 0 {
            assert_eq!(state[A], 99);
            assert_eq!(rows.len(), 100);
        }
        seen.extend(rows.iter().map(|m| m["local_id"].as_i64().unwrap()));
    }
    assert_eq!(
        seen,
        (1..=100).chain(0..=0).chain(101..=105).collect::<Vec<_>>()
    );
}

#[test]
fn same_chat_resolves_consistently_across_disjoint_name_tables() {
    let (a, b) = (db(), db());
    a.execute("INSERT INTO Name2Id VALUES('lost_contact')", [])
        .unwrap();
    for c in [&a, &b] {
        add(c, "lost_contact", 1, 100, 1, 1, 1, "test");
    }
    let q = query(Scope::History {
        chat: "lost_contact".into(),
        position: Position::default(),
    });
    let result = execute(
        &q,
        &names(),
        vec![("a".into(), a), ("b".into(), b)],
        json!({}),
    )
    .unwrap();
    assert_eq!(result["meta"]["sessions_scanned"], 1);
    assert_eq!(result["count"], 2);
    assert_eq!(result["username"], "lost_contact");
}

#[test]
fn fast_fts_filters_before_limit_and_returns_context_fields() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("
        CREATE TABLE name2id(username TEXT);
        INSERT INTO name2id VALUES('wxid_a'),('wxid_b'),('project@chatroom');
        CREATE TABLE message_fts_v4_0_content(c0 TEXT,c1 INTEGER,c2 INTEGER,c3 INTEGER,c4 INTEGER,c5 INTEGER,c6 INTEGER);
        INSERT INTO message_fts_v4_0_content VALUES
        ('x%_y',9,88,1,2,1,160),('x%_y',8,30,1,3,1,101),('x%_y',7,29,1,3,1,101),
        ('x%_y',10,90,1,3,1,170), ('xxxxxy',11,80,1,3,1,130);
        CREATE TABLE message_fts_v4_1_content AS SELECT 'x%_y' c0, 2 c1, 31 c2, 1 c3, 3 c4, 2 c5, 101 c6;
    ").unwrap();
    let (rows, covered) = query_fts_conn(
        c,
        Some(vec![G.into(), "unknown".into()]),
        &names(),
        "%_".into(),
        1,
        Some(90),
        Some(160),
    )
    .unwrap();
    assert_eq!(covered, 1);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["username"], G);
    assert_eq!(rows[0]["local_id"], 2);
    assert_eq!(rows[0]["sort_seq"], 31);
    assert_eq!(rows[0]["sender_username"], B);
}

#[test]
fn full_search_matches_compressed_bodies_and_masks_subtypes() {
    let c = db();
    add(&c, G, 1, 100, 1, 1, (1i64 << 32) + 1, "");
    let body = zstd::encode_all("压缩示例 Demo".as_bytes(), 1).unwrap();
    c.execute(
        &format!(
            "UPDATE {} SET message_content=?,WCDB_CT_message_content=4",
            table_name(G)
        ),
        [body],
    )
    .unwrap();
    let mut q = query(Scope::Search {
        chats: vec![G.into()],
    });
    q.selection.filters.terms = vec!["demo".into()];
    q.selection.filters.msg_type = vec![MessageType::Base(1)];
    let data = execute(&q, &names(), vec![("a".into(), c)], json!({})).unwrap();
    assert_eq!(data["count"], 1);
    assert_eq!(data["results"][0]["type_code"], 1);
}

#[test]
fn automatic_export_pages_through_real_scan_contract() {
    let mut query = history(Position::default());
    query.selection.order = Some(Order::Asc);
    query.selection.all = true;
    let mut sink = Vec::new();
    let count = crate::cli::export::stream_rows(query, &mut sink, "jsonl", |page| {
        let mut input = Vec::new();
        for rel in ["first", "second"] {
            let c = db();
            c.execute_batch(&format!(
                "CREATE TABLE {} AS WITH RECURSIVE x(i) AS (
                SELECT 1 UNION ALL SELECT i+1 FROM x WHERE i<501
            ) SELECT i local_id, i server_id, i sort_seq, 101 create_time, 1 local_type,
                1 real_sender_id, '消息' message_content, 0 WCDB_CT_message_content FROM x",
                table_name(G)
            ))
            .unwrap();
            input.push((rel.into(), c));
        }
        execute(page, &names(), input, json!({}))
    })
    .unwrap();
    assert_eq!(count, 1002);
    let rows = String::from_utf8(sink)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 1002);
    assert_eq!(rows[1001]["sort_seq"], 501);
    assert_eq!(
        rows.iter()
            .map(|r| r["message_id"].as_str().unwrap())
            .collect::<HashSet<_>>()
            .len(),
        count
    );
}

fn stats(chats: &[&str], keyword: Option<&str>, bucket: Bucket) -> Scan {
    let mut q = query(Scope::Stats {
        chats: chats.iter().map(|v| v.to_string()).collect(),
        bucket,
    });
    q.selection.filters.terms = keyword.into_iter().map(str::to_owned).collect();
    q
}

#[test]
fn stats_and_search_share_filters_and_never_return_bodies() {
    let mut q = stats(&[], Some("aLPha"), Bucket::Day);
    q.limit = 1;
    q.since = Some(100);
    q.until = Some(101);
    q.selection.filters.msg_type = vec![MessageType::Base(1)];
    q.selection.filters.privacy.exclude_chat.push(B.into());
    q.selection
        .filters
        .privacy
        .exclude_members
        .insert(G.into(), vec![B.into()]);
    let result = run_fixture(&q).unwrap();
    q.scope = Scope::Search { chats: vec![] };
    q.count_by_chat = true;
    let search = run_fixture(&q).unwrap();
    assert_eq!(result["total"], 4);
    assert_eq!(result["total"], search["total"]);
    assert_eq!(result["chat_count"], 2);
    assert_eq!(result["top_chats"].as_array().unwrap().len(), 1);
    assert_eq!(result["top_chats"][0], search["counts"][0]);
    assert_eq!(result["top_senders"][0]["sender_username"], A);
    assert_eq!(result["top_senders"][0]["count"], 4);
    assert_eq!(result["meta"]["shards_hit"], 2);
    assert_eq!(result["first_timestamp"], 100);
    assert_eq!(result["last_timestamp"], 101);
    assert!(!result.to_string().contains(B));
    assert!(!result.to_string().to_lowercase().contains("alpha"));
    for field in ["content", "messages", "results", "next_cursor"] {
        assert!(result.get(field).is_none());
    }
}

#[test]
fn totals_include_unknown_senders_and_stable_ties() {
    let q = stats(&[], None, Bucket::Day);
    let result = run_fixture(&q).unwrap();
    assert_eq!(result["total"], 8);
    assert_eq!(result["unknown_sender_count"], 1);
    assert_eq!(result["sender_count"], 2);
    assert_eq!(result["top_senders"][0]["sender_username"], A);
    assert_eq!(result["chat_count"], 3);
    assert_eq!(result["top_chats"][1]["username"], A);
    for field in ["by_hour", "by_weekday", "by_type", "trend"] {
        let n: u64 = result[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["count"].as_u64().unwrap())
            .sum();
        assert_eq!(n, 8, "{field}");
    }
    assert_eq!(result["by_hour"].as_array().unwrap().len(), 24);
    assert_eq!(result["by_weekday"].as_array().unwrap().len(), 7);
    let mut reversed = shards();
    reversed.reverse();
    assert_eq!(result, execute(&q, &names(), reversed, json!({})).unwrap());
}

#[test]
fn report_uses_local_calendar_across_iso_year_and_gaps() {
    let report = |bucket| {
        let c = db();
        for (i, (y, m, d)) in [
            (2020, 12, 31),
            (2021, 1, 1),
            (2021, 1, 1),
            (2021, 1, 2),
            (2021, 1, 4),
        ]
        .into_iter()
        .enumerate()
        {
            let ts = Local
                .with_ymd_and_hms(y, m, d, 12, 30, 0)
                .single()
                .unwrap()
                .timestamp();
            add(&c, G, i as i64, ts, 1, 1, 1, "演示");
        }
        execute(
            &stats(&[G], None, bucket),
            &names(),
            vec![("a".into(), c)],
            json!({}),
        )
        .unwrap()
    };
    let week = report(Bucket::Week);
    assert_eq!(
        week["trend"],
        json!([{"period":"2020-W53","count":4},{"period":"2021-W01","count":1}])
    );
    assert_eq!(week["by_weekday"][0]["count"], 1);
    assert_eq!(week["by_hour"][12]["count"], 5);
    assert_eq!(week["longest_streak_days"], 3);
    assert_eq!(week["active_days"], 4);
    assert_eq!(week["chat"], "项目小组");
    let day = report(Bucket::Day);
    assert_eq!(day["trend"].as_array().unwrap().len(), 4);
    assert_eq!(day["trend"][1]["count"], 2);
    assert_eq!(
        report(Bucket::Month)["trend"],
        json!([{"period":"2020-12","count":1},{"period":"2021-01","count":4}])
    );
}

#[test]
fn stats_ignore_excluded_chat_and_reject_ambiguous_or_invalid_requests() {
    let mut q = stats(&[G], None, Bucket::Month);
    q.selection.filters.privacy.exclude_chat.push(G.into());
    let result = run_fixture(&q).unwrap();
    assert_eq!(result["total"], 0);
    assert_eq!(result["active_days"], 0);
    assert_eq!(result["longest_streak_days"], 0);
    assert_eq!(result["trend"], json!([]));
    assert!(result["first_timestamp"].is_null());
    assert!(!result.to_string().contains(G));
    q.limit = 1001;
    assert!(q.validate().is_err());
    assert!(run_fixture(&stats(&["同名"], None, Bucket::Day)).is_err());
    assert!(run_fixture(&stats(&[G], Some("  "), Bucket::Day)).is_err());
}

fn apps(q: &Scan) -> Value {
    let c = db();
    for (id, kind) in [
        (1, 5),
        (2, 6),
        (3, 57),
        (4, 19),
        (5, 33),
        (6, 36),
        (7, 44),
        (8, 2000),
    ] {
        // The nested type appears first. It must never classify the outer message.
        let body=format!("wxid_a:\n<msg><appmsg><refermsg><type>6</type></refermsg><type>{kind}</type><title>测试</title></appmsg></msg>");
        add(&c, G, id, 101, id, 1, (5i64 << 32) | 49, &body);
    }
    add(&c, G, 9, 101, 9, 1, (6i64 << 32) | 49, "测试");
    add(&c, G, 10, 101, 10, 1, 49, "测试 <msg><appmsg><type>6");
    add(
        &c,
        G,
        11,
        101,
        11,
        1,
        1,
        "<msg><appmsg><type>6</type></appmsg></msg>",
    );
    execute(q, &names(), vec![("demo".into(), c)], json!({})).unwrap()
}

#[test]
fn subtypes_are_exact_before_counting_and_paging() {
    for (slug, count) in [
        ("file", 2),
        ("link", 1),
        ("quote", 1),
        ("forward", 1),
        ("miniprogram", 3),
        ("appmsg", 10),
        ("49", 10),
    ] {
        let mut q = history(Position::default());
        q.selection.filters.msg_type = vec![slug.parse().unwrap()];
        q.selection.all = true;
        let data = apps(&q);
        assert_eq!(data["total"], count, "{slug}");
        if slug != "49" && slug != "appmsg" {
            assert!(data["messages"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["appmsg_type_id"] == slug));
        }
        let mut aggregate = stats(&[G], None, Bucket::Day);
        aggregate.selection.filters.msg_type = q.selection.filters.msg_type;
        assert_eq!(apps(&aggregate)["total"], count);
    }
    let mut q = query(Scope::Search {
        chats: vec![G.into()],
    });
    q.selection.filters.terms = vec!["测试".into()];
    q.selection.filters.msg_type = vec![MessageType::File];
    q.limit = 1;
    let first = apps(&q);
    assert_eq!(first["results"][0]["local_id"], 9);
    q.selection.cursor = Some(first["next_cursor"].as_str().unwrap().into());
    assert_eq!(apps(&q)["results"][0]["local_id"], 2);
}

#[test]
fn relative_query_and_cursor_roundtrip_across_ipc() {
    let mut q = all_chats();
    q.selection.as_of = Some(120);
    q.since = Some(60);
    q.until = Some(120);
    let first = run_fixture(&q).unwrap();
    q.selection = Selection {
        cursor: Some(first["next_cursor"].as_str().unwrap().to_owned()),
        ..Default::default()
    };
    (q.since, q.until) = crate::cli::history::range(&mut q.selection, Some("1m"), None).unwrap();
    let decoded: Scan = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
    let second = run_fixture(&decoded).unwrap();
    assert_eq!(second["meta"]["since"], 60);
    assert_eq!(second["meta"]["until"], 120);
    assert_ne!(
        first["messages"][1]["message_id"],
        second["messages"][0]["message_id"]
    );
    q.selection.filters.msg_type = vec![MessageType::File];
    assert!(run_fixture(&q).is_err());
}

/// Explicit benchmark, excluded from normal CI. Exercise the actual CSV writer,
/// cursor loop and SQLite scans with an immutable, indexed synthetic history.
#[test]
#[ignore = "large synthetic export benchmark"]
fn benchmark_history_export() {
    let size: usize = std::env::var("WELINK_BENCH_ROWS")
        .ok()
        .map(|v| v.parse().unwrap())
        .unwrap_or(10000);
    let path =
        std::env::temp_dir().join(format!("welink-history-{}-{}.db", std::process::id(), size));
    assert!(!path.exists());
    let c = Connection::open(&path).unwrap();
    let table = table_name(G);
    c.execute_batch(&format!("CREATE TABLE {table} AS WITH RECURSIVE x(i) AS (
        SELECT 1 UNION ALL SELECT i+1 FROM x WHERE i<{size}
        ) SELECT i local_id,i server_id,i sort_seq,100+i/5 create_time,1 local_type,1 real_sender_id,
        '合成消息' message_content,0 WCDB_CT_message_content FROM x;
        CREATE INDEX time_idx ON {table}(create_time,sort_seq,local_id)")).unwrap();
    drop(c);
    let mut q = history(Position::default());
    q.selection.order = Some(Order::Asc);
    q.selection.all = true;
    let start = std::time::Instant::now();
    let mut pages = 0;
    let n = crate::cli::export::stream_rows(q, std::io::sink(), "csv", |page| {
        pages += 1;
        execute(
            page,
            &names(),
            vec![("fixture".into(), Connection::open(&path)?)],
            json!({}),
        )
    })
    .unwrap();
    eprintln!("{n} messages, {pages} pages in {:?}", start.elapsed());
    std::fs::remove_file(path).unwrap();
    assert_eq!(size, n);
    assert_eq!(pages, size.div_ceil(1000));
}

#[test]
fn new_chats_resume_even_when_a_whole_chat_was_cut_off() {
    let current = HashMap::from([(A.into(), 104), (B.into(), 105), (G.into(), 40)]);
    let mut state = initial_progress(HashMap::new(), &current, 99);
    let mut rows = vec![
        json!({"username":A,"timestamp":104}),
        json!({"username":B,"timestamp":105}),
    ];
    assert!(finish_batch(&mut rows, 1, &mut state));
    assert_eq!(state[A], 104);
    assert_eq!(state[B], 99);
    assert_eq!(initial_progress(state, &current, 110)[B], 99);
}

#[test]
fn preserve_ordinary_headings_and_ignore_fake_senders() {
    for text in [
        "会议纪要:\n明天交稿",
        "Subject:\nsecond line",
        "wxid_:\nbody",
    ] {
        assert_eq!(fmt_content(1, 1, text, true), text);
        assert_eq!(sender_username(0, text, true, G, &HashMap::new()), "");
        assert_eq!(
            sender_label(
                0,
                text,
                true,
                G,
                &HashMap::new(),
                &HashMap::new(),
                &HashMap::new()
            ),
            ""
        );
    }
    assert_eq!(
        fmt_content(1, 1, "wxid_a:\n会议纪要:\n明天交稿", true),
        "会议纪要:\n明天交稿"
    );
    assert_eq!(
        sender_username(0, "wxid_a:\nhello", true, G, &HashMap::new()),
        A
    );
}

#[test]
fn names_are_unique_and_contacts_keep_both_names() {
    let mut n = names();
    n.profiles.insert(A.into(), ("昵称".into(), "同名".into()));
    n.map.insert("b@chatroom".into(), "项目小组".into());
    n.map.insert("gh_synthetic".into(), "校刊".into());
    assert!(name("项目小组", &n).is_err());
    assert!(name("项目", &n).is_err());
    assert_eq!(name("昵称", &n).unwrap(), A);
    let data = q_contacts(&n, Some("昵称"), &["private".into()], 5).unwrap();
    assert_eq!(data["contacts"][0]["remark"], "同名");
    let groups = q_contacts(&n, None, &["group".into()], 1).unwrap();
    assert_eq!(groups["total"], 2);
    assert_eq!(groups["has_more"], true);
    assert_eq!(
        q_contacts(&n, None, &["official".into()], 2).unwrap()["count"],
        1
    );
}

#[test]
fn multi_term_and_type_filters_share_totals_across_scopes() {
    let mut q = query(Scope::Search { chats: vec![] });
    q.selection.filters.terms = vec!["alpha".into(), "开始".into(), "alpha".into()];
    q.selection.filters.msg_type = vec![MessageType::Base(1), MessageType::File];
    assert_eq!(run_fixture(&q).unwrap()["total"], 6);
    q.selection.filters.matching = Some(Matching::All);
    let row = run_fixture(&q).unwrap();
    assert_eq!(row["total"], 1);
    assert_eq!(row["results"][0]["matched_in"], json!(["content"]));
    assert_eq!(row["results"][0]["sender_username"], A);
    q.scope = Scope::Stats {
        chats: vec![],
        bucket: Bucket::Day,
    };
    assert_eq!(run_fixture(&q).unwrap()["total"], 1);
    q = history(Default::default());
    q.selection.filters.msg_type = vec![MessageType::File, MessageType::Link, MessageType::File];
    assert_eq!(apps(&q)["total"], 3);
    q.selection.filters.msg_type.push(MessageType::Base(49));
    assert_eq!(apps(&q)["total"], 10);
}

#[test]
fn compressed_quote_and_packed_app_type_are_searchable() {
    let xml="<msg><appmsg><type>57</type><title>OK</title><refermsg><displayname>Alice</displayname><svrid>9007199254740993</svrid><content>试验</content></refermsg></appmsg></msg>";
    let c = db();
    add(&c, G, 1, 101, 1, 1, (57_i64 << 32) | 49, "");
    c.execute(
        &format!(
            "UPDATE {} SET message_content=?, WCDB_CT_message_content=4",
            table_name(G)
        ),
        [zstd::encode_all(xml.as_bytes(), 1).unwrap()],
    )
    .unwrap();
    let mut q = query(Scope::Search {
        chats: vec![G.into()],
    });
    q.selection.filters.terms = vec!["Alice: 试验".into(), "svrid".into()];
    q.selection.filters.matching = Some(Matching::All);
    q.selection.filters.msg_type = vec![MessageType::Base(49)];
    let result = execute(&q, &names(), vec![("first".into(), c)], json!({})).unwrap();
    let row = &result["results"][0];
    assert_eq!(row["quote"]["server_id"], "9007199254740993");
    assert_eq!(row["quote"]["sender"], "Alice");
    assert_eq!(row["sender_username"], A);
    assert_eq!(row["matched_in"], json!(["content", "raw"]));
}

#[test]
fn structured_file_quote_forward_and_private_mode() {
    let mut file = json!({});
    attach_type_fields(&mut file,49,"<appmsg><type>6</type><title>课程.xlsx</title><appattach><totallen>500</totallen><fileext>xlsx</fileext></appattach></appmsg>");
    assert_eq!(
        file["file"],
        json!({"name":"课程.xlsx","size_bytes":500,"extension":"xlsx"})
    );
    let mut forward = json!({});
    attach_type_fields(&mut forward,49,"<appmsg><type>19</type><recorditem><dataitem><sourcename>A</sourcename><datadesc>B</datadesc></dataitem></recorditem></appmsg>");
    assert_eq!(forward["forward"]["items"][0]["sender"], "A");
    let mut q = history(Default::default());
    q.selection.filters.msg_type = vec![MessageType::Quote];
    let result = apps(&q);
    assert!(result["messages"][0]["quote"]["sender"].is_null());
    assert!(result["messages"][0].get("quote").is_some());
    q.selection.filters.privacy.exclude_sender.push(B.into());
    assert!(apps(&q)["messages"][0].get("quote").is_none());
}

#[test]
fn optional_app_stats_and_projection_preserve_metadata() {
    let mut q = stats(&[], None, Bucket::Day);
    assert!(apps(&q).get("by_appmsg_type").is_none());
    q.with_meta = true;
    let stats = apps(&q);
    assert_eq!(stats["by_appmsg_type"]["file"], 2);
    assert_eq!(stats["by_appmsg_type"]["unknown"], 2);
    let mut data = run_fixture(&history(Default::default())).unwrap();
    let cursor = data["next_cursor"].clone();
    project(&mut data, &["content".into()]);
    assert_eq!(data["messages"][0].as_object().unwrap().len(), 1);
    assert_eq!(data["next_cursor"], cursor);
    assert!(data.get("meta").is_some());
}

#[test]
fn bounded_history_matches_full_scan_on_both_orders_and_time_ties() {
    for order in [Order::Asc, Order::Desc] {
        let mut q = history(Default::default());
        q.selection.order = Some(order);
        q.since = Some(101);
        q.selection.all = true;
        let expected = run_fixture(&q).unwrap();
        q.selection.all = false;
        q.limit = 1;
        let mut seen = Vec::new();
        for _ in 0..10 {
            let result = run_fixture(&q).unwrap();
            assert_eq!(result["total"], expected["total"]);
            seen.extend(result["messages"].as_array().unwrap().iter().cloned());
            if result["has_more"] == false {
                break;
            }
            q.selection.cursor = Some(result["next_cursor"].as_str().unwrap().to_owned());
        }
        assert_eq!(Value::Array(seen), expected["messages"]);
    }
}

#[test]
fn filter_chat_type_before_resolving_duplicate_names() {
    let mut n = names();
    n.map.insert(A.into(), "项目小组".into());
    let mut q = history(Position::default());
    q.scope = Scope::History {
        chat: "项目小组".into(),
        position: Position::default(),
    };
    assert!(execute(&q, &n, shards(), json!({})).is_err());
    q.selection.filters.chat_type.push("group".into());
    assert_eq!(execute(&q, &n, shards(), json!({})).unwrap()["username"], G);
    n.map.insert("another@chatroom".into(), "项目小组".into());
    assert!(execute(&q, &n, shards(), json!({})).is_err());
}

#[test]
fn moments_match_body_and_xml_author_and_report_coverage() {
    let c = db();
    c.execute_batch("CREATE TABLE SnsTimeLine(tid INTEGER, user_name TEXT, content TEXT)")
        .unwrap();
    for (id, author, time, body) in [
        (1, A, 30, "A&amp;B"),
        (2, A, 20, "x%_y"),
        (3, B, 10, "x%_y"),
    ] {
        let content = format!("<TimelineObject><username>{author}</username><createTime>{time}</createTime><contentDesc>{body}</contentDesc><title>x%_y</title></TimelineObject>");
        c.execute(
            "INSERT INTO SnsTimeLine VALUES(?, '', ?)",
            rusqlite::params![id, content],
        )
        .unwrap();
    }
    let (rows, total, partial) =
        query_moments(&c, Some("%_"), Some(A), Some(20), None, 10, 3).unwrap();
    assert!(!partial);
    assert_eq!(total, 1);
    assert_eq!(rows[0].content, "x%_y");
    let (rows, _, _) = query_moments(&c, Some("A&B"), None, None, None, 10, 3).unwrap();
    assert_eq!(rows[0].content, "A&B");
    let (rows, total, partial) = query_moments(&c, None, None, None, None, 1, 2).unwrap();
    assert!(partial);
    assert_eq!(total, 2);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].create_time, 20);
}

#[test]
fn partial_results_have_actionable_warnings() {
    for meta in [
        json!({"sessions_failed":1}),
        json!({"sessions_requested":2,"sessions_covered":1}),
        json!({"scan_limit_reached":true}),
        json!({"pending_sessions":1}),
    ] {
        assert_eq!(
            crate::cli::output::warning_lines(&json!({"meta":meta})).len(),
            1
        );
    }
    assert!(crate::cli::output::warning_lines(
        &json!({"meta":{"sessions_requested":1,"sessions_covered":1}})
    )
    .is_empty());
}

#[test]
fn retry_if_session_snapshot_leads_even_after_a_nonempty_page() {
    let changed = vec![(A.to_owned(), 104), (G.to_owned(), 103)];
    let mut progress = HashMap::new();
    let mut rows = vec![
        json!({"username":A,"timestamp":101}),
        json!({"username":G,"timestamp":103}),
    ];
    assert!(!finish_batch(&mut rows, 10, &mut progress));
    assert_eq!(pending_sessions(&changed, &progress), 1);
    let mut later = vec![json!({"username":A,"timestamp":104})];
    assert!(!finish_batch(&mut later, 10, &mut progress));
    assert_eq!(pending_sessions(&changed, &progress), 0);
}

fn busy_chat() -> Vec<(String, Connection)> {
    let c = db();
    for i in 1..=100 {
        add(&c, G, i, 1000 + i / 3, 101 - i, 1, 1, "模拟");
    }
    vec![("fixture".into(), c)]
}

#[test]
fn one_active_chat_fills_two_pages_and_matches_history() {
    let mut q = all_chats();
    q.limit = 50;
    q.selection.full = false;
    let first = super::execute(&q, &names(), busy_chat(), json!({}), Some(&[G.into()])).unwrap();
    assert_eq!(first["count"], 50);
    assert_eq!(first["meta"]["partial"], false);
    assert!(first.get("total").is_none());
    q.selection.full = true;
    let exact = execute(&q, &names(), busy_chat(), json!({})).unwrap();
    assert_eq!(first["messages"], exact["messages"]);
    assert_eq!(exact["total"], 100);
    q.offset = 50;
    let second = execute(&q, &names(), busy_chat(), json!({})).unwrap();
    assert_eq!(second["count"], 50);
    assert_eq!(second["has_more"], false);
    q.offset = 0;
    q.selection.cursor = Some(exact["next_cursor"].as_str().unwrap().into());
    assert_eq!(
        execute(&q, &names(), busy_chat(), json!({})).unwrap()["messages"],
        second["messages"]
    );
    let mut h = history(Default::default());
    h.selection.all = true;
    let all = execute(&h, &names(), busy_chat(), json!({})).unwrap();
    let mut rows = first["messages"].as_array().unwrap().clone();
    rows.extend(second["messages"].as_array().unwrap().clone());
    assert_eq!(Value::Array(rows), all["messages"]);
}

#[test]
fn recent_window_marks_real_truncation_and_never_expands_empty_sessions() {
    let mut q = all_chats();
    q.selection.full = false;
    let recent =
        |ids: &[String]| super::execute(&q, &names(), shards(), json!({}), Some(ids)).unwrap();
    assert_eq!(recent(&[])["count"], 0);
    let mut ids = vec![G.to_owned()];
    ids.extend((1..session_cap(q.limit)).map(|i| format!("demo{i}")));
    let exact = recent(&ids);
    assert_eq!(exact["meta"]["session_cap_reached"], false);
    ids.push(A.into());
    let partial = recent(&ids);
    assert_eq!(partial["meta"]["partial"], true);
    assert_eq!(partial["meta"]["session_cap_reached"], true);
    assert_eq!(partial["messages"], exact["messages"]);
    assert!(!crate::cli::output::warning_lines(&partial).is_empty());
    assert!(partial.get("next_cursor").is_none());
}

#[test]
fn projection_preserves_same_second_selection_and_cursor() {
    let mut h = history(Default::default());
    h.selection.full = false;
    h.limit = 1;
    let fixture = || {
        let c = db();
        add(&c, G, 101, 110, 111, 1, 1, "最新");
        add(&c, G, 102, 110, 109, 2, 1, "较早");
        vec![("one".into(), c)]
    };
    let fetch = |q: &Scan| {
        let mut data = execute(q, &names(), fixture(), json!({})).unwrap();
        project(&mut data, &q.selection.fields);
        data
    };
    let plain = fetch(&h);
    assert_eq!(plain["messages"][0]["local_id"], 101);
    h.selection.fields = vec!["message_id".into(), "content".into(), "file".into()];
    assert!(h.simple());
    let projected = fetch(&h);
    let row = &projected["messages"][0];
    assert_eq!(
        *row,
        json!({"content":"最新","message_id":plain["messages"][0]["message_id"],"file":null})
    );
    assert_eq!(projected["next_cursor"], plain["next_cursor"]);
    h.selection.full = true;
    assert_eq!(fetch(&h)["messages"], projected["messages"]);
    h.selection.cursor = Some(plain["next_cursor"].as_str().unwrap().into());
    assert_eq!(fetch(&h)["messages"][0]["content"], "较早");
}

#[test]
fn recent_and_full_merge_shards_by_sequence_chat_and_local_id() {
    let mut q = all_chats();
    q.limit = 5;
    let full = run_fixture(&q).unwrap();
    q.selection.full = false;
    let mut input = shards();
    input.reverse();
    let fast = super::execute(
        &q,
        &names(),
        input,
        json!({}),
        Some(&[B.into(), A.into(), G.into()]),
    )
    .unwrap();
    assert_eq!(fast["messages"], full["messages"]);
}

#[test]
fn known_chat_empty_window_is_success_but_unresolved_names_and_bad_tables_fail() {
    for full in [false, true] {
        let mut q = history(Default::default());
        q.selection.full = full;
        q.since = Some(999);
        for conn in [shards(), Vec::new()] {
            let empty = execute(&q, &names(), conn, json!({})).unwrap();
            assert_eq!(empty["count"], 0);
            assert_eq!(empty["total"], 0);
            assert_eq!(empty["messages"], json!([]));
            assert_eq!(empty["has_more"], false);
            assert_eq!(empty["meta"]["partial"], false);
        }
        let broken = db();
        broken
            .execute_batch(&format!(
                "CREATE TABLE {}(local_id INTEGER);",
                table_name(G)
            ))
            .unwrap();
        assert!(execute(&q, &names(), vec![("broken".into(), broken)], json!({})).is_err());
        for chat in ["同名", "不存在的测试群", "wxid_absent", "missing@chatroom"] {
            q.scope = Scope::History {
                chat: chat.into(),
                position: Position::default(),
            };
            assert!(run_fixture(&q).is_err(), "{chat}");
        }
    }
}

#[test]
fn stale_or_unknown_data_is_never_marked_complete_even_if_empty() {
    let mut q = history(Default::default());
    q.since = Some(999);
    use crate::daemon::meta::MetaStatus;
    for status in [
        MetaStatus::PossiblyStale,
        MetaStatus::PossiblyStaleUnknownShards,
    ] {
        let meta = result_meta(Meta {
            status,
            ..Default::default()
        })
        .unwrap();
        let out = execute(&q, &names(), shards(), meta).unwrap();
        assert_eq!(out["count"], 0);
        assert_eq!(out["meta"]["partial"], true);
    }
}

#[test]
fn incremental_identity_matches_history_including_packed_types() {
    let fixture = || {
        let c = db();
        add(
            &c,
            G,
            1,
            110,
            111,
            1,
            (57_i64 << 32) | 49,
            "<msg><appmsg><title>回复</title><type>57</type></appmsg></msg>",
        );
        add(&c, G, 2, 110, 109, 0, 1, "无发送者");
        c
    };
    let h = history(Default::default());
    let all = execute(&h, &names(), vec![("demo".into(), fixture())], json!({})).unwrap();
    let mut batch = incoming_rows(&fixture(), G, "demo", &names(), 100, 1).unwrap();
    batch.sort_by(|a, b| b.0.cmp(&a.0));
    let items: Vec<_> = batch.into_iter().map(|(_, v)| v).collect();
    assert_eq!(Value::Array(items), all["messages"]);
    assert_eq!(all["messages"][0]["appmsg_type"], 57);
    assert_eq!(all["messages"][1]["sender_username"], Value::Null);
}

#[test]
fn absent_optional_columns_match_on_incremental_and_full_paths() {
    let c = db();
    c.execute_batch(&format!("CREATE TABLE {} AS SELECT 1 local_id, 4 create_time, 1 local_type, 1 real_sender_id, '记录' message_content, 0 WCDB_CT_message_content",table_name(A))).unwrap();
    let incoming = incoming_rows(&c, A, "test", &names(), 0, 5).unwrap();
    let mut h = history(Default::default());
    h.scope = Scope::History {
        chat: A.into(),
        position: Position::default(),
    };
    let full = execute(&h, &names(), vec![("test".into(), c)], json!({})).unwrap();
    let row = &incoming[0].1;
    assert_eq!(row, &full["messages"][0]);
    assert_eq!(row["sender_username"], A);
    for field in ["sort_seq", "server_id"] {
        assert_eq!(row.get(field), Some(&Value::Null));
    }
}

#[test]
fn index_and_full_break_ties_by_chat_before_local_id() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE name2id(username TEXT);
        INSERT INTO name2id VALUES('wxid_a'),('wxid_b'),('project@chatroom');
        CREATE TABLE message_fts_v4_0_content(c0 TEXT,c1 INTEGER,c2 INTEGER,c3 INTEGER,c4 INTEGER,c5 INTEGER,c6 INTEGER);
        INSERT INTO message_fts_v4_0_content VALUES ('测试',99,3,1,3,1,100),('测试',2,3,1,2,1,100);").unwrap();
    let (idx, _) = query_fts_conn(c, None, &names(), "测试".into(), 1, None, None).unwrap();
    let c = db();
    add(&c, G, 99, 100, 3, 1, 1, "测试");
    add(&c, B, 2, 100, 3, 1, 1, "测试");
    let mut q = query(Scope::Search { chats: vec![] });
    q.selection.filters.terms.push("测试".into());
    q.limit = 1;
    let exact = execute(&q, &names(), vec![("one".into(), c)], json!({})).unwrap();
    assert_eq!(idx[0]["username"], B);
    for k in [
        "local_id",
        "timestamp",
        "username",
        "sort_seq",
        "chat_type",
        "is_group",
        "sender_username",
        "content",
    ] {
        assert_eq!(idx[0][k], exact["results"][0][k], "{k}");
    }
    assert_eq!(idx[0].get("message_id"), Some(&Value::Null));
    assert_eq!(idx[0].get("server_id"), Some(&Value::Null));
}

#[test]
fn filtered_timeline_counts_and_jsonl_page_source_agree_with_history() {
    let mut q = all_chats();
    q.scope = Scope::Timeline {
        chats: vec![G.into()],
    };
    q.count_by_chat = true;
    q.limit = 1;
    let count = run_fixture(&q).unwrap();
    assert_eq!(count["total"], 6);
    assert_eq!(count["counts"][0]["count"], 6);
    let mut h = history(Default::default());
    h.selection.all = true;
    let messages = run_fixture(&h).unwrap()["messages"].clone();
    let mut sink = Vec::new();
    crate::cli::export::stream_rows(h, &mut sink, "jsonl", run_fixture).unwrap();
    let rows: Vec<Value> = String::from_utf8(sink)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(Value::Array(rows), messages);
}
