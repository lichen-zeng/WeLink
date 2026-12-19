//! Exact queries over authorized message tables. Unlike the fast session/FTS
//! paths, scan every matching table and paginate only after filtering.
use super::*;
use crate::ipc::selection::{decode, Cursor, MessageType, Order, Position, Scan, Scope};
mod report;
use anyhow::{bail, ensure};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Always keep 64-bit identifiers out of the JSON number representation of
// opaque positions. Local IDs alone collide across chats and shards.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Key(i64, Option<i64>, String, i64, String);

fn encode<T: Serialize>(value: &T) -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(serde_json::to_vec(value)?))
}

pub(super) fn name(input: &str, names: &Names) -> Result<String> {
    ensure!(!input.trim().is_empty(), "会话名称不得为空");
    if names.map.contains_key(input)
        || input.starts_with("wxid_")
        || input.ends_with("@chatroom")
        || msg_table_re().is_match(input)
    {
        return Ok(input.into());
    }
    let s = input.to_lowercase();
    for exact in [true, false] {
        let mut candidates = names.map.iter().filter(|(_, d)| {
            if exact {
                d.to_lowercase() == s
            } else {
                d.to_lowercase().contains(&s)
            }
        });
        if let Some((user, _)) = candidates.next() {
            ensure!(candidates.next().is_none(), "会话名称不唯一，请提供准确 ID");
            return Ok(user.clone());
        }
    }
    bail!("找不到会话，请提供准确 ID")
}

fn table_name(user: &str) -> String {
    if msg_table_re().is_match(user) {
        user.into()
    } else {
        format!("Msg_{:x}", md5::compute(user.as_bytes()))
    }
}

struct Table {
    name: String,
    user: String,
    kind: &'static str,
    seq: bool,
    server: bool,
}
impl Table {
    fn columns(&self) -> String {
        format!(
            "local_id,create_time,{},{}",
            if self.seq { "sort_seq" } else { "NULL" },
            if self.server { "server_id" } else { "NULL" }
        )
    }
    fn key(&self, row: &rusqlite::Row<'_>, shard: &str) -> rusqlite::Result<Key> {
        Ok(Key(
            row.get(1)?,
            row.get(2)?,
            self.user.clone(),
            row.get(0)?,
            shard.into(),
        ))
    }
}
struct Shard {
    rel: String,
    conn: Connection,
    users: HashMap<i64, String>,
    tables: Vec<Table>,
}

// No caller-supplied string is used as a SQL identifier. Table names are
// selected from sqlite_master and checked against the strict Msg_<hex> grammar.
fn inspect(
    rel: String,
    conn: Connection,
    names: &Names,
    subjects: &HashMap<String, String>,
    q: &Scan,
    users: HashMap<i64, String>,
    resolved: &HashMap<String, String>,
) -> Result<Shard> {
    let mut tables = Vec::new();
    let names_in_db = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type='table' AND name GLOB 'Msg_*' ORDER BY name",
        )?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for t in names_in_db {
        if !msg_table_re().is_match(&t) || (!subjects.is_empty() && !subjects.contains_key(&t)) {
            continue;
        }
        let user = subjects
            .get(&t)
            .filter(|u| **u != t)
            .or_else(|| resolved.get(&t[4..]))
            .unwrap_or(&t)
            .clone();
        let kind = if user == t {
            "unknown"
        } else {
            chat_type_of(&user, names)
        };
        let s = &q.selection.filters;
        if s.privacy.exclude_chat.iter().any(|id| table_name(id) == t)
            || (!s.chat_type.is_empty() && !s.chat_type.iter().any(|k| k == kind))
        {
            continue;
        }
        let fields = conn
            .prepare(&format!("SELECT * FROM [{t}] LIMIT 0"))?
            .column_names()
            .iter()
            .map(|c| c.to_ascii_lowercase())
            .collect::<HashSet<_>>();
        let seq = fields.contains("sort_seq");
        let server = fields.contains("server_id");
        if let Scope::History { position: p, .. } = &q.scope {
            ensure!(
                seq || (p.after_sort_seq.is_none()
                    && p.before_sort_seq.is_none()
                    && p.around_sort_seq.is_none()),
                "部分消息表缺少 sort_seq，无法按序号查询"
            );
            ensure!(
                server || p.around_server_id.is_none(),
                "部分消息表缺少 server_id，无法按服务器 ID 查询"
            );
        }
        tables.push(Table {
            name: t,
            user,
            kind,
            seq,
            server,
        });
    }
    Ok(Shard {
        rel,
        conn,
        users,
        tables,
    })
}

fn anchor_key(shards: &[Shard], p: &Position) -> Result<Key> {
    if let Some(id) = &p.around_id {
        return decode(id);
    }
    let (column, needle) = if let Some(seq) = p.around_sort_seq {
        ("sort_seq", seq)
    } else {
        ("server_id", p.around_server_id.context("缺少锚点")?)
    };
    let mut found = None;
    for shard in shards {
        for t in &shard.tables {
            let mut stmt = shard.conn.prepare(&format!(
                "SELECT {} FROM [{}] WHERE {column}=? LIMIT 2",
                t.columns(),
                t.name
            ))?;
            let mut rows = stmt.query([needle])?;
            while let Some(row) = rows.next()? {
                ensure!(
                    found.is_none(),
                    "锚点不唯一，请用 --around-id 指定 message_id"
                );
                found = Some(t.key(row, &shard.rel)?);
            }
        }
    }
    found.context("未找到锚点")
}

// A bounded page retains at most offset + limit rows even across hundreds of
// tables. Context keeps two independent, bounded sets around a single anchor.
#[derive(Default)]
struct Page {
    items: BTreeMap<Key, Value>,
    later: BTreeMap<Key, Value>,
    counts: BTreeMap<String, usize>,
    report: report::Report,
    total: usize,
    available: usize,
    anchor: Option<Key>,
    radius: usize,
    cursor: Option<Key>,
    hits: usize,
}
fn retain(map: &mut BTreeMap<Key, Value>, key: Key, value: Value, order: Order, cap: usize) {
    map.insert(key, value);
    if map.len() > cap {
        if order == Order::Asc {
            map.pop_last();
        } else {
            map.pop_first();
        }
    }
}
impl Page {
    fn add(&mut self, key: Key, q: &Scan, make: impl FnOnce() -> Value) {
        self.total += 1;
        let order = q.order();
        if let Some(cursor) = &self.cursor {
            if (order == Order::Asc && key <= *cursor) || (order == Order::Desc && key >= *cursor) {
                return;
            }
        }
        self.available += 1;
        let (dest, dir, cap) = match &self.anchor {
            Some(a) if key > *a => (&mut self.later, Order::Asc, self.radius),
            Some(_) => (&mut self.items, Order::Desc, self.radius + 1),
            None => (
                &mut self.items,
                order,
                if q.selection.all {
                    usize::MAX
                } else {
                    q.offset + q.limit
                },
            ),
        };
        if cap == 0 {
            return;
        }
        if dest.len() == cap
            && match dir {
                Order::Asc => dest.last_key_value().is_some_and(|(last, _)| key > *last),
                Order::Desc => dest
                    .first_key_value()
                    .is_some_and(|(first, _)| key < *first),
            }
        {
            return;
        }
        retain(dest, key, make(), dir, cap);
    }
}

fn scan_table(shard: &Shard, t: &Table, q: &Scan, page: &mut Page, names: &Names) -> Result<()> {
    let mut terms = vec!["1"];
    let mut args = Vec::new();
    let mut add = |term, v: Option<i64>| {
        if let Some(v) = v {
            terms.push(term);
            args.push(v);
        }
    };
    add("create_time>=?", q.since);
    add("create_time<=?", q.until);
    add(
        "(local_type & 4294967295)=?",
        q.selection.filters.msg_type.map(MessageType::code),
    );
    if let Scope::History { position: p, .. } = &q.scope {
        add("sort_seq>?", p.after_sort_seq);
        add("sort_seq<?", p.before_sort_seq);
    }
    let sql = format!(
        "SELECT {},local_type,real_sender_id,message_content,WCDB_CT_message_content FROM [{}] WHERE {}",
        t.columns(), t.name, terms.join(" AND ")
    );
    let mut stmt = shard.conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
    let keyword = match &q.scope {
        Scope::Search { keyword, .. }
        | Scope::Stats {
            keyword: Some(keyword),
            ..
        } => Some((keyword.as_str(), keyword.to_lowercase())),
        _ => None,
    };
    let group = t.kind == "group";
    let reporting = matches!(q.scope, Scope::Stats { .. });
    let mut hits = 0;
    let s = &q.selection.filters;
    while let Some(row) = rows.next()? {
        let ty: i64 = row.get(4)?;
        let real: i64 = row.get::<_, Option<i64>>(5)?.unwrap_or_default();
        // Most rows never reach a bounded page. Only decode a body for a
        // keyword, a missing group identity, or when retaining this row.
        let raw = std::cell::LazyCell::new(|| {
            decompress_message(
                &get_content_bytes(row, 6),
                row.get::<_, i64>(7).unwrap_or_default(),
            )
        });
        let user = shard
            .users
            .get(&real)
            .filter(|u| !group || **u != t.user)
            .cloned()
            .unwrap_or_else(|| {
                if group {
                    sender_username(real, &raw, true, &t.user, &shard.users)
                } else {
                    String::new()
                }
            });
        if (!s.sender.is_empty() && !s.sender.contains(&user))
            || !s.privacy.allows_sender(&t.user, &user)
        {
            continue;
        }
        if let Some(kind) = s.msg_type {
            if !matches!(kind, MessageType::Base(_))
                && app_subtype(ty, &raw).and_then(MessageType::app_kind) != Some(kind)
            {
                continue;
            }
        }
        let text = if let Some((kw, low)) = &keyword {
            let formatted = fmt_content(row.get(0)?, ty, &raw, group);
            if !matches_search_text(&raw, &formatted, kw, low) {
                continue;
            }
            Some(formatted)
        } else {
            None
        };
        // Aggregates need no per-row message key, server ID, or JSON object.
        if reporting || q.count_by_chat {
            if reporting {
                page.report.record(row.get(1)?, ty, &user)?;
            }
            hits += 1;
            continue;
        }
        let key = t.key(row, &shard.rel)?;
        let server = row.get::<_, Option<i64>>(3)?.map(|v| v.to_string());
        let Key(ts, seq, _, id, _) = key;
        page.add(key, q, || {
            let text = text.unwrap_or_else(|| fmt_content(id, ty, &raw, group));
            let mut item = json!({"timestamp":ts,"time":fmt_time(ts,"%Y-%m-%d %H:%M"),"local_id":id,
                "sort_seq":seq,"server_id":server,"username":t.user,"chat":names.display(&t.user),
                "chat_type":t.kind,"is_group":group,"type":fmt_type(ty),"content":text,
                "sender_username":user,"sender":names.display(&user)});
            attach_type_fields(&mut item, ty, &raw);
            if let Some(link) = appmsg_url_for_message(ty, &raw) {
                item["url"] = json!(link);
            }
            item
        });
    }
    if hits > 0 {
        page.total += hits;
        *page.counts.entry(t.user.clone()).or_default() += hits;
    }
    Ok(())
}

// Bind a cursor to the original logical filter. Page size, offset and output
// verbosity may change. No keywords or other filter values are copied into it.
fn filter_id(q: &Scan) -> Result<String> {
    use sha2::{Digest, Sha256};
    let s = &q.selection.filters;
    let bytes = serde_json::to_vec(&(&q.scope, q.since, q.until, s))?;
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(bytes)))
}

fn ranked_chats(counts: BTreeMap<String, usize>, names: &Names, limit: usize) -> Value {
    let mut groups: Vec<_> = counts.into_iter().collect();
    groups.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Value::Array(
        groups
            .into_iter()
            .take(limit)
            .map(|(id, n)| json!({"username":id,"chat":names.display(&id),"count":n}))
            .collect(),
    )
}

fn execute(
    q: &Scan,
    names: &Names,
    connections: Vec<(String, Connection)>,
    mut meta: Value,
) -> Result<Value> {
    q.validate()?;
    let requested: &[String] = match &q.scope {
        Scope::History { chat, .. } => std::slice::from_ref(chat),
        Scope::Search { chats, .. } | Scope::Timeline { chats } | Scope::Stats { chats, .. } => {
            chats
        }
    };
    // An account might be recorded in only one shard. Resolve it once across
    // every shard so the same chat never splits into two keys on a later page.
    let mut resolved = names.md5_to_uname.clone();
    let mut databases = Vec::with_capacity(connections.len());
    for (rel, conn) in connections {
        let users = load_id2u(&conn);
        for id in users.values() {
            resolved.insert(format!("{:x}", md5::compute(id)), id.clone());
        }
        databases.push((rel, conn, users));
    }
    let known = resolved.values().collect::<HashSet<_>>();
    let mut subjects = HashMap::new();
    for input in requested {
        let id = if known.contains(input) {
            input.clone()
        } else {
            name(input, names)?
        };
        if matches!(q.scope, Scope::History { .. }) {
            ensure!(
                !q.selection
                    .filters
                    .privacy
                    .exclude_chat
                    .iter()
                    .any(|skip| table_name(skip) == table_name(&id)),
                "所选会话已排除"
            );
        }
        subjects.insert(table_name(&id), id);
    }
    for group in q.selection.filters.privacy.exclude_members.keys() {
        resolved.insert(format!("{:x}", md5::compute(group)), group.clone());
    }
    let shards = databases
        .into_iter()
        .map(|(rel, conn, users)| inspect(rel, conn, names, &subjects, q, users, &resolved))
        .collect::<Result<Vec<_>>>()?;
    let mut page = Page::default();
    if let Scope::History { position: p, .. } = &q.scope {
        if p.anchored() {
            page.anchor = Some(anchor_key(&shards, p)?);
            page.radius = p.context.unwrap_or(10);
        }
    }
    let order = q.order();
    if let Some(c) = &q.selection.cursor {
        let Cursor {
            order: dir,
            key: k,
            filter,
            as_of,
        }: Cursor<Key> = decode(c)?;
        ensure!(as_of == q.selection.as_of, "游标的时间基准不匹配");
        ensure!(filter == filter_id(q)?, "游标筛选条件不匹配");
        ensure!(dir == order, "游标方向与 --order 不匹配");
        if !subjects.is_empty() {
            ensure!(subjects.contains_key(&table_name(&k.2)), "游标会话不匹配");
        }
        page.cursor = Some(k);
    }
    let mut seen = HashSet::new();
    let mut unidentified = 0;
    for shard in &shards {
        let before = page.total;
        for table in &shard.tables {
            seen.insert(&table.user);
            if table.kind == "unknown" {
                unidentified += 1;
            }
            scan_table(shard, table, q, &mut page, names).context("读取消息表失败")?;
        }
        if before < page.total {
            page.hits += 1;
        }
    }
    meta["source"] = json!("message_tables");
    meta["scope"] = json!("all_known_message_shards");
    meta["sessions_scanned"] = json!(seen.len());
    meta["unidentified_tables"] = json!(unidentified);
    meta["shards_hit"] = json!(page.hits);
    meta["shards_scanned"] = json!(shards.len());
    meta["since"] = json!(q.since);
    meta["until"] = json!(q.until);
    let mut out = json!({"meta":meta,"total":page.total});
    if let Scope::Stats { bucket, .. } = q.scope {
        page.report.finish(&mut out, bucket, q.limit, names);
        out["chat_count"] = json!(page.counts.len());
        out["top_chats"] = ranked_chats(page.counts, names, q.limit);
        if let Some(id) = seen.iter().next().filter(|_| subjects.len() == 1) {
            out["username"] = json!(id);
            out["chat"] = json!(names.display(id));
            let kind = if msg_table_re().is_match(id) {
                "unknown"
            } else {
                chat_type_of(id, names)
            };
            out["chat_type"] = json!(kind);
            out["is_group"] = json!(kind == "group");
        }
        return Ok(out);
    }
    out["order"] = json!(order);
    if let Scope::History { chat, .. } = &q.scope {
        let user = seen
            .iter()
            .next()
            .map(|v| (*v).clone())
            .or_else(|| subjects.values().next().cloned())
            .unwrap_or_else(|| chat.clone());
        let kind = if msg_table_re().is_match(&user) {
            "unknown"
        } else {
            chat_type_of(&user, names)
        };
        out["username"] = json!(user);
        out["chat"] = json!(names.display(&user));
        out["is_group"] = json!(kind == "group");
        out["chat_type"] = json!(kind);
    }
    if let Scope::Search { keyword, .. } = &q.scope {
        out["keyword"] = json!(keyword);
    }
    if q.count_by_chat {
        out["count"] = json!(page.counts.len());
        out["counts"] = ranked_chats(page.counts, names, usize::MAX);
        return Ok(out);
    }
    if let Some(a) = &page.anchor {
        ensure!(page.items.contains_key(a), "未找到锚点，或锚点已被过滤");
        page.items.append(&mut page.later);
        out["anchor_id"] = json!(encode(a)?);
    }
    let mut page_rows: Vec<_> = page.items.into_iter().collect();
    if order == Order::Desc {
        page_rows.reverse();
    }
    let more = page.anchor.is_none() && page.available > page_rows.len();
    if more {
        if let Some((last, _)) = page_rows.last() {
            out["next_cursor"] = json!(encode(&Cursor {
                order,
                key: last,
                filter: filter_id(q)?,
                as_of: q.selection.as_of
            })?);
        }
    }
    let mut result = Vec::new();
    for (key, mut row) in page_rows.into_iter().skip(q.offset) {
        row["message_id"] = json!(encode(&key)?);
        if page.anchor.as_ref() == Some(&key) {
            row["is_anchor"] = json!(true);
        }

        result.push(row);
    }
    out["count"] = json!(result.len());
    out["has_more"] = json!(more);
    out[if matches!(q.scope, Scope::Search { .. }) {
        "results"
    } else {
        "messages"
    }] = Value::Array(result);
    Ok(out)
}

pub async fn run(db: &DbCache, names: Arc<Names>, q: Scan) -> Result<Value> {
    q.validate()?;
    let mut connections = Vec::new();
    let mut modes = HashMap::new();
    let mut paths = HashMap::new();
    ensure!(!names.msg_db_keys.is_empty(), "没有可查询的消息分片");
    for rel in &names.msg_db_keys {
        let (conn, mode) = db
            .open_query_conn(rel)
            .await?
            .context("无法打开已知消息分片，已停止完整扫描")?;
        modes.insert(rel.clone(), mode.as_str().to_owned());
        if q.debug_source {
            paths.insert(
                rel.clone(),
                db.source_path(rel).to_string_lossy().into_owned(),
            );
        }
        connections.push((rel.clone(), conn));
    }
    let meta = meta_for_global_query(
        connections.len(),
        0,
        current_unknown_shards(db, &names),
        q.since.is_some()
            || q.until.is_some()
            || (!q.selection.all && !q.count_by_chat && !matches!(q.scope, Scope::Stats { .. })),
        q.with_meta,
        q.debug_source,
        Some(modes),
        Some(paths),
    );
    let shared = names.clone();
    let mut out = tokio::task::spawn_blocking(move || {
        execute(&q, &shared, connections, serde_json::to_value(meta)?)
    })
    .await??;
    if out["chat_type"] == "group" && out.get("top_senders").is_some() {
        let group = out["username"].as_str().unwrap_or_default();
        let nicks = load_group_nicknames(db, group).await.unwrap_or_default();
        if let Some(items) = out["top_senders"].as_array_mut() {
            for item in items {
                let user = item["sender_username"].as_str().unwrap_or("").to_owned();
                item["sender"] = json!(sender_display(&user, "", &names.map, &nicks));
                add_sender_identity(item, true, &user, &names.map, &nicks);
            }
        }
    }
    if let Some(items) = out.get_mut("messages").and_then(Value::as_array_mut) {
        fill_group_senders(db, &names, items).await;
    } else if let Some(items) = out.get_mut("results").and_then(Value::as_array_mut) {
        fill_group_senders(db, &names, items).await;
    }
    Ok(out)
}

async fn fill_group_senders(db: &DbCache, names: &Names, items: &mut [Value]) {
    let groups = items
        .iter()
        .filter(|v| v["is_group"] == true)
        .filter_map(|v| v["username"].as_str().map(str::to_string))
        .collect();
    let nicks = load_group_nickname_maps(db, groups)
        .await
        .unwrap_or_default();
    let empty = HashMap::new();
    for item in items {
        if item["is_group"] != true {
            continue;
        }
        let user = item["sender_username"].as_str().unwrap_or("").to_string();
        let map = nicks
            .get(item["username"].as_str().unwrap_or(""))
            .unwrap_or(&empty);
        item["sender"] = json!(sender_display(&user, "", &names.map, map));
        add_sender_identity(item, true, &user, &names.map, map);
    }
}

// The watch checkpoint stores seconds. Do not cut a JSONL batch halfway
// through the final second, either at the SQL limit or after merging shards.
type Incoming = (i64, i64, i64, i64, Vec<u8>, i64);
pub(super) fn incoming_rows(
    conn: &Connection,
    table: &str,
    since: i64,
    limit: usize,
    stream: bool,
) -> Result<Vec<Incoming>> {
    ensure!(msg_table_re().is_match(table), "无效消息表名");
    let sql = format!(
        "SELECT local_id, local_type, create_time, real_sender_id,
        message_content, WCDB_CT_message_content FROM [{table}]
        WHERE create_time > ? ORDER BY create_time ASC, local_id ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([since])?;
    let mut output: Vec<Incoming> = Vec::new();
    while let Some(row) = rows.next()? {
        let ts: i64 = row.get(2)?;
        if output.len() >= limit && (!stream || output.last().is_none_or(|m| m.2 != ts)) {
            break;
        }
        output.push((
            row.get(0)?,
            row.get(1)?,
            ts,
            row.get(3)?,
            get_content_bytes(row, 4),
            row.get(5).unwrap_or_default(),
        ));
    }
    Ok(output)
}
pub(super) fn truncate_batch(rows: &mut Vec<Value>, limit: usize, stream: bool) {
    let mut end = limit;
    if stream && end > 0 && end < rows.len() {
        while end < rows.len() && rows[end]["timestamp"] == rows[end - 1]["timestamp"] {
            end += 1;
        }
    }
    rows.truncate(end);
}

#[cfg(test)]
mod tests;
