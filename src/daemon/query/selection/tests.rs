//! Pure in-memory fixtures. No user config, database paths or daemon startup.
use super::*;
use crate::ipc::{selection::Selection, Request};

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
        msg_type: None,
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
    let search = query(Scope::Search {
        keyword: "Alpha B".into(),
        chats: vec!["项目".into(), G.into()],
    });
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
    q.selection.privacy.exclude_sender = vec![A.into()];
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
    let mut q = query(Scope::Search {
        keyword: "ALPHA".into(),
        chats: vec![],
    });
    q.limit = 1;
    q.since = Some(101);
    q.until = Some(101);
    q.msg_type = Some(1);
    q.selection.sender = vec![A.into()];
    q.count_by_chat = true;
    let counts = run_fixture(&q).unwrap();
    assert_eq!(counts["total"], 3);
    assert_eq!(counts["count"], 2);
    assert_eq!(counts["counts"][0]["username"], G);
    assert_eq!(counts["counts"][0]["count"], 2);
    assert!(counts.get("results").is_none());
    q.selection.chat_type = vec!["group".into()];
    q.count_by_chat = false;
    q.offset = 1;
    let data = run_fixture(&q).unwrap();
    assert_eq!(data["total"], 2);
    assert_eq!(data["results"][0]["content"], "Alpha B");
    assert_eq!(data["has_more"], false);
    q.selection.privacy.exclude_chat = vec![G.into()];
    assert_eq!(run_fixture(&q).unwrap()["total"], 0);
}

#[test]
fn exclusions_handle_unknown_sender_and_missing_contact() {
    let mut q = all_chats();
    q.selection.privacy.exclude_sender = vec![A.into()];
    q.selection.privacy.exclude_chat = vec![B.into()];
    q.selection.all = true;
    let data = run_fixture(&q).unwrap();
    assert_eq!(codes(&data), vec![4, 2]);
    let c = db();
    add(&c, "deleted", 1, 105, 7, 2, 1, "隐藏");
    q.selection.privacy.exclude_chat.push("deleted".into());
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
    q.selection.privacy.exclude_sender = vec![B.into()];
    assert!(run_fixture(&q).is_err());
}

#[test]
fn watch_keeps_the_final_second_intact_at_both_limits() {
    let c = db();
    for id in 1..=5 {
        add(&c, G, id, if id < 4 { 100 } else { 101 }, id, 1, 1, "事件");
    }
    assert_eq!(
        incoming_rows(&c, &table_name(G), 99, 2, false)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        incoming_rows(&c, &table_name(G), 99, 2, true)
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        incoming_rows(&c, &table_name(G), 100, 2, true)
            .unwrap()
            .len(),
        2
    );
    let mut merged = vec![
        json!({"timestamp":99}),
        json!({"timestamp":100}),
        json!({"timestamp":100}),
        json!({"timestamp":101}),
    ];
    truncate_batch(&mut merged, 2, true);
    assert_eq!(merged.len(), 3);
    truncate_batch(&mut merged, 2, false);
    assert_eq!(merged.len(), 2);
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
    let rows = query_fts_conn(
        c,
        Some(vec![G.into()]),
        names().map,
        "%_".into(),
        1,
        Some(90),
        Some(160),
    )
    .unwrap();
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
        keyword: "demo".into(),
        chats: vec![G.into()],
    });
    q.msg_type = Some(1);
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
    let count = crate::cli::export::stream_jsonl(query, &mut sink, |page| {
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
