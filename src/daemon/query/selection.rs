//! All message-table queries share ordering, filtering and pagination.
//! Fast paths only narrow the input tables or use the search index.
use super::*;
use crate::ipc::selection::{decode, Cursor, Matching, MessageType, Order, Position, Scan, Scope};
mod report;
use anyhow::{bail, ensure};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Always keep 64-bit identifiers out of the JSON number representation of
// opaque positions. Local IDs alone collide across chats and shards.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(super) struct Key(i64, Option<i64>, String, i64, String);

impl Key {
    fn message(
        &self,
        names: &Names,
        ty: i64,
        raw: &str,
        text: Option<String>,
        user: &str,
        server: Option<i64>,
    ) -> Value {
        let Key(ts, seq, chat, id, _) = self;
        let kind = if msg_table_re().is_match(chat) {
            "unknown"
        } else {
            chat_type_of(chat, names)
        };
        let group = kind == "group";
        let text = text.unwrap_or_else(|| fmt_content(*id, ty, raw, group));
        let mut item = json!({
            "timestamp":ts, "time":fmt_time(*ts,"%Y-%m-%d %H:%M:%S"), "local_id":id,
            "sort_seq":seq, "server_id":server.filter(|v|*v!=0).map(|v|v.to_string()),
            "username":chat, "chat":names.display(chat), "chat_type":kind, "is_group":group,
            "type":fmt_type(ty), "content":text,
            "sender_username":(!user.is_empty()).then_some(user), "sender":names.display(user)
        });
        attach_type_fields(&mut item, ty, raw);
        if let Some(link) = appmsg_url_for_message(ty, raw) {
            item["url"] = json!(link);
        }
        item
    }
}

fn encode<T: Serialize>(value: &T) -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(serde_json::to_vec(value)?))
}

pub(super) fn name(input: &str, names: &Names) -> Result<String> {
    scoped_name(input, names, &[])
}

pub(super) fn scoped_name(input: &str, names: &Names, kinds: &[String]) -> Result<String> {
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
        let mut candidates = names.map.iter().filter(|(id, d)| {
            (kinds.is_empty() || kinds.iter().any(|k| k == chat_type_of(id, names)))
                && names.matches(id, d, &s, exact)
        });
        if let Some((user, _)) = candidates.next() {
            ensure!(
                candidates.next().is_none(),
                "会话名称不唯一，请用 welink contacts -q 查询后提供准确 ID"
            );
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
    fn read(conn: &Connection, name: String, user: String, kind: &'static str) -> Result<Self> {
        ensure!(msg_table_re().is_match(&name), "无效消息表名");
        let stmt = conn.prepare(&format!("SELECT * FROM [{name}] LIMIT 0"))?;
        let fields = stmt.column_names();
        Ok(Self {
            name,
            user,
            kind,
            seq: fields.iter().any(|s| s.eq_ignore_ascii_case("sort_seq")),
            server: fields.iter().any(|s| s.eq_ignore_ascii_case("server_id")),
        })
    }
    fn sender(
        &self,
        users: &HashMap<i64, String>,
        real: i64,
        fallback: impl FnOnce() -> String,
    ) -> String {
        if let Some(user) = users
            .get(&real)
            .filter(|u| self.kind != "group" || **u != self.user)
        {
            return user.clone();
        }
        if self.kind == "group" {
            fallback()
        } else {
            String::new()
        }
    }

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
        let table = Table::read(&conn, t, user, kind)?;
        if let Scope::History { position: p, .. } = &q.scope {
            ensure!(
                table.seq
                    || (p.after_sort_seq.is_none()
                        && p.before_sort_seq.is_none()
                        && p.around_sort_seq.is_none()),
                "部分消息表缺少 sort_seq，无法按序号查询"
            );
            ensure!(
                table.server || p.around_server_id.is_none(),
                "部分消息表缺少 server_id，无法按服务器 ID 查询"
            );
        }
        tables.push(table);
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
    fn add(&mut self, key: Key, q: &Scan, make: impl FnOnce(&Key) -> Value) {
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
        let item = make(&key);
        retain(dest, key, item, dir, cap);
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
        q.selection
            .filters
            .msg_type
            .first()
            .filter(|_| q.selection.filters.msg_type.len() == 1)
            .copied()
            .map(MessageType::code),
    );
    if let Scope::History { position: p, .. } = &q.scope {
        add("sort_seq>?", p.after_sort_seq);
        add("sort_seq<?", p.before_sort_seq);
    }
    // With no post-SQL filters a bounded page needs at most K+1
    // candidates per table. Count separately to preserve the original total.
    // Retain the boundary second for full cursor comparisons. The SQL order
    // within each table matches Key, even where the sequence column is absent.
    let bounded = matches!(q.scope, Scope::History { .. } | Scope::Timeline { .. })
        && !q.count_by_chat
        && page.anchor.is_none()
        && !q.selection.all
        && q.selection.filters == Default::default();
    let start = page.available;
    let mut ordering = String::new();
    let total = if bounded {
        let total = if matches!(q.scope, Scope::Timeline { .. }) && q.simple() {
            // The recent window never claims a global total.
            None
        } else {
            let mut count = format!("SELECT count(*) FROM [{}]", t.name);
            if !args.is_empty() {
                count.push_str(&format!(" WHERE {}", terms.join(" AND ")));
            }
            let n: usize =
                shard
                    .conn
                    .query_row(&count, rusqlite::params_from_iter(&args), |r| r.get(0))?;
            Some(page.total + n)
        };
        let asc = q.order() == Order::Asc;
        if let Some(c) = &page.cursor {
            terms.push(if asc {
                "create_time>=?"
            } else {
                "create_time<=?"
            });
            args.push(c.0);
        }
        let dir = if asc { "ASC" } else { "DESC" };
        let seq = if t.seq {
            format!("sort_seq {dir},")
        } else {
            String::new()
        };
        ordering = format!("ORDER BY create_time {dir},{seq}local_id {dir}");
        total
    } else {
        None
    };
    if bounded && page.cursor.is_none() {
        ordering.push_str(&format!(
            " LIMIT {}",
            (q.offset + q.limit)
                .saturating_add(1)
                .min(i64::MAX as usize)
        ));
    }
    let sql = format!(
        "SELECT {},local_type,real_sender_id,message_content,WCDB_CT_message_content FROM [{}] WHERE {} {ordering}",
        t.columns(), t.name, terms.join(" AND ")
    );
    let mut stmt = shard.conn.prepare(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
    let words: Vec<_> = q
        .selection
        .filters
        .terms
        .iter()
        .map(|w| w.to_lowercase())
        .collect();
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
        let user = t.sender(&shard.users, real, || {
            sender_username(real, &raw, true, &t.user, &shard.users)
        });
        if (!s.sender.is_empty() && !s.sender.contains(&user))
            || !s.privacy.allows_sender(&t.user, &user)
        {
            continue;
        }
        let base = type_code(ty);
        if !s.msg_type.is_empty()
            && !s.msg_type.contains(&MessageType::Base(base as u32))
            && !(base == 49
                && app_subtype(ty, &raw)
                    .and_then(MessageType::app_kind)
                    .is_some_and(|k| s.msg_type.contains(&k)))
        {
            continue;
        }
        let mut sources = Vec::new();
        let text = if !words.is_empty() {
            let formatted = fmt_content(row.get(0)?, ty, &raw, group);
            let body = formatted.to_lowercase();
            let internal = std::cell::LazyCell::new(|| raw.to_lowercase());
            let mut matches = 0;
            for word in &words {
                let source = if body.contains(word) {
                    "content"
                } else if internal.contains(word) {
                    "raw"
                } else {
                    continue;
                };
                if !sources.contains(&source) {
                    sources.push(source);
                }
                matches += 1;
            }
            if matches == 0 || (s.matching == Some(Matching::All) && matches < words.len()) {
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
                if q.with_meta && base == 49 {
                    page.report
                        .record_app(app_subtype(ty, &raw).and_then(MessageType::app_kind));
                }
            }
            hits += 1;
            continue;
        }
        let key = t.key(row, &shard.rel)?;
        let server = row.get::<_, Option<i64>>(3)?;
        page.add(key, q, |k| {
            let mut item = k.message(names, ty, &raw, text, &user, server);
            if !sources.is_empty() {
                item["matched_in"] = json!(sources);
            }
            if s.privacy != Default::default() {
                if let Some(obj) = item.as_object_mut() {
                    obj.remove("quote");
                    obj.remove("forward");
                }
            }
            item
        });
        if bounded && page.available - start > q.offset + q.limit {
            break;
        }
    }
    if let Some(total) = total {
        page.total = total;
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
    recent: Option<&[String]>,
) -> Result<Value> {
    q.validate()?;
    let cap = session_cap(q.limit);
    let capped = recent.is_some_and(|ids| ids.len() > cap);
    let recent = recent.map(|ids| &ids[..ids.len().min(cap)]);
    let requested: &[String] = match &q.scope {
        Scope::Timeline { chats } => recent.unwrap_or(chats),
        Scope::History { chat, .. } => std::slice::from_ref(chat),
        Scope::Search { chats, .. } | Scope::Stats { chats, .. } => chats,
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
    let mut unverified = Vec::new();
    for input in requested {
        let id = if recent.is_some() || known.contains(input) {
            input.clone()
        } else {
            scoped_name(input, names, &q.selection.filters.chat_type)?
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
        if recent.is_none() && !names.map.contains_key(&id) && !known.contains(&id) {
            unverified.push(table_name(&id));
        }
        subjects.insert(table_name(&id), id);
    }
    for table in unverified {
        let mut exists = false;
        for (_, conn, _) in &databases {
            if conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
                [&table],
                |r| r.get::<_, bool>(0),
            )? {
                exists = true;
                break;
            }
        }
        ensure!(exists, "未找到该会话 ID，请用 welink contacts -q 确认");
    }
    for group in q.selection.filters.privacy.exclude_members.keys() {
        resolved.insert(format!("{:x}", md5::compute(group)), group.clone());
    }
    if recent.is_some() && subjects.is_empty() {
        // The empty session window must never expand into a global query.
        databases.clear();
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
    meta["partial"] = json!(meta["partial"] == true || capped);
    if let Some(ids) = recent {
        meta["session_cap"] = json!(cap);
        meta["sessions_considered"] = json!(ids.len());
        meta["sessions_queried"] = json!(subjects.len());
        meta["session_cap_reached"] = json!(capped);
    }
    meta["source"] = json!("message_tables");
    meta["scope"] = json!(if recent.is_some() {
        "recent_sessions"
    } else if q.simple() && matches!(q.scope, Scope::History { .. }) {
        "chat"
    } else {
        "all_known_message_shards"
    });
    meta["sessions_scanned"] = json!(seen.len());
    meta["unidentified_tables"] = json!(unidentified);
    meta["shards_hit"] = json!(page.hits);
    if meta.get("shards_scanned").is_none() {
        meta["shards_scanned"] = json!(shards.len());
    }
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
    if matches!(q.scope, Scope::Search { .. }) {
        out["keywords"] = json!(q.selection.filters.terms);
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
    if more && recent.is_none() {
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
    if recent.is_none() {
        out["has_more"] = json!(more);
    } else {
        out.as_object_mut().unwrap().remove("total");
    }
    out[if matches!(q.scope, Scope::Search { .. }) {
        "results"
    } else {
        "messages"
    }] = Value::Array(result);
    Ok(out)
}

// Read one extra session so reaching the cap is distinguishable from truncation.
fn session_cap(limit: usize) -> usize {
    limit.saturating_mul(2).clamp(8, 48)
}

fn recent_ids(data: &Value) -> Result<Vec<String>> {
    data["sessions"]
        .as_array()
        .context("缺少会话列表")?
        .iter()
        .map(|s| {
            s["username"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .context("会话缺少 ID")
        })
        .collect()
}

async fn run_tables(db: &DbCache, names: Arc<Names>, q: Scan) -> Result<Value> {
    ensure!(!names.msg_db_keys.is_empty(), "没有可查询的消息分片");
    let mut recent = None;
    let mut routed = None;
    if q.simple() {
        match &q.scope {
            Scope::History { chat, .. } => {
                // Keep history's shard routing and freshness diagnostics, but
                // select rows with exactly the same code as a full query.
                if let Ok(id) = name(chat, &names) {
                    if names.map.contains_key(&id) {
                        let (shards, scanned) =
                            find_msg_shards(db, &names, &id, q.since, q.until).await?;
                        let stamp = session_last_timestamp(db, &id).await;
                        routed = Some((shards, scanned, stamp));
                    }
                }
            }
            Scope::Timeline { .. } => {
                let sessions =
                    q_sessions(db, &names, session_cap(q.limit) + 1, false, false).await?;
                recent = Some(recent_ids(&sessions)?);
            }
            _ => {}
        }
    }
    let mut connections = Vec::new();
    let mut modes = HashMap::new();
    let mut paths = HashMap::new();
    let selected = routed
        .as_ref()
        .map(|(shards, _, _)| shards.iter().map(|s| &s.rel_key).collect::<HashSet<_>>());
    for rel in &names.msg_db_keys {
        if selected.as_ref().is_some_and(|keys| !keys.contains(rel))
            || recent.as_ref().is_some_and(Vec::is_empty)
        {
            continue;
        }
        let (conn, mode) = db
            .open_query_conn(rel)
            .await?
            .context("无法打开已知消息分片，已停止查询")?;
        if q.with_meta || q.debug_source {
            modes.insert(rel.clone(), mode.as_str().to_owned());
        }
        if q.debug_source {
            paths.insert(
                rel.clone(),
                db.source_path(rel).to_string_lossy().into_owned(),
            );
        }
        connections.push((rel.clone(), conn));
    }
    let unknown = current_unknown_shards(db, &names);
    let windowed = q.since.is_some() || q.until.is_some();
    let meta = if let Some((shards, scanned, stamp)) = routed {
        meta_for_shards(
            scanned,
            &shards,
            0,
            unknown,
            stamp,
            windowed,
            q.with_meta,
            q.debug_source,
        )
    } else {
        meta_for_global_query(
            connections.len(),
            0,
            unknown,
            windowed
                || (!q.selection.all
                    && !q.count_by_chat
                    && !matches!(q.scope, Scope::Stats { .. })),
            q.with_meta,
            q.debug_source,
            Some(modes),
            Some(paths),
        )
    };
    tokio::task::spawn_blocking(move || {
        execute(
            &q,
            &names,
            connections,
            result_meta(meta)?,
            recent.as_deref(),
        )
    })
    .await?
}

pub async fn run(db: &DbCache, names: Arc<Names>, q: Scan) -> Result<Value> {
    q.validate()?;
    let index = match &q.scope {
        Scope::Search { chats } if q.simple() => indexed_search(db, &names, &q, chats).await?,
        _ => None,
    };
    let fields = q.selection.fields.clone();
    let mut out = match index {
        Some(data) => data,
        None => run_tables(db, names.clone(), q).await?,
    };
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
    project(&mut out, &fields);
    Ok(out)
}

fn project(out: &mut Value, fields: &[String]) {
    if fields.is_empty() {
        return;
    }
    for key in ["messages", "results"] {
        if let Some(rows) = out.get_mut(key).and_then(Value::as_array_mut) {
            for obj in rows.iter_mut().filter_map(Value::as_object_mut) {
                obj.retain(|k, _| fields.contains(k));
                for field in fields {
                    obj.entry(field).or_insert(Value::Null);
                }
            }
        }
    }
}

pub(super) async fn fill_group_senders(db: &DbCache, names: &Names, items: &mut [Value]) {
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

// Unseen chats outside the first batch must remain eligible on the next call.
pub(super) fn initial_progress(
    mut previous: HashMap<String, i64>,
    current: &HashMap<String, i64>,
    fallback: i64,
) -> HashMap<String, i64> {
    for (user, &ts) in current {
        previous.entry(user.clone()).or_insert(ts.min(fallback));
    }
    previous
}

pub(super) fn pending_sessions(
    changed: &[(String, i64)],
    progress: &HashMap<String, i64>,
) -> usize {
    changed
        .iter()
        .filter(|(user, latest)| progress.get(user).is_none_or(|ts| ts < latest))
        .count()
}

// A seconds-only checkpoint is safe for existing rows only if no batch
// boundary splits a second. Read one additional timestamp to detect backlog.
pub(super) fn incoming_rows(
    conn: &Connection,
    chat: &str,
    rel: &str,
    names: &Names,
    since: i64,
    limit: usize,
) -> Result<Vec<(Key, Value)>> {
    ensure!(limit > 0, "limit 必须为正");
    let table = Table::read(
        conn,
        table_name(chat),
        chat.into(),
        chat_type_of(chat, names),
    )?;
    let users = load_id2u(conn);
    let sql = format!(
        "SELECT {},local_type,real_sender_id,message_content,WCDB_CT_message_content
        FROM [{}] WHERE create_time > ? ORDER BY create_time ASC, local_id ASC",
        table.columns(),
        table.name
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query([since])?;
    let mut out: Vec<(Key, Value)> = Vec::new();
    while let Some(row) = rows.next()? {
        let key = table.key(row, rel)?;
        let ts = key.0;
        let real = row.get::<_, Option<i64>>(5)?.unwrap_or_default();
        let raw = decompress_message(&get_content_bytes(row, 6), row.get(7).unwrap_or_default());
        let user = table.sender(&users, real, || {
            sender_username(real, &raw, true, chat, &users)
        });
        let mut item = key.message(names, row.get(4)?, &raw, None, &user, row.get(3)?);
        item["message_id"] = json!(encode(&key)?);
        out.push((key, item));
        if out.len() > limit && out[limit - 1].1["timestamp"] != ts {
            break;
        }
    }
    Ok(out)
}

pub(super) fn finish_batch(
    rows: &mut Vec<Value>,
    limit: usize,
    progress: &mut HashMap<String, i64>,
) -> bool {
    debug_assert!(rows
        .windows(2)
        .all(|w| w[0]["timestamp"].as_i64() <= w[1]["timestamp"].as_i64()));
    let mut end = limit.min(rows.len());
    while end > 0 && end < rows.len() && rows[end]["timestamp"] == rows[end - 1]["timestamp"] {
        end += 1;
    }
    let more = end < rows.len();
    rows.truncate(end);
    for m in rows {
        progress.insert(
            m["username"].as_str().unwrap().to_owned(),
            m["timestamp"].as_i64().unwrap(),
        );
    }
    more
}

#[cfg(test)]
mod tests;
