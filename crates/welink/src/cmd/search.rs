use std::path::PathBuf;

use wx_context::{register_mm_fts_tokenizer, AccountContext, ContactResolver, ResolveParams};
use wx_db::native_fts::search_scoped_message_fts;
use wx_db::SearchScope;

use super::thin_client::{
    ThinClient, ThinClientCliArgs, ThinClientError, ThinClientErrorKind, ThinClientOptions,
};
use crate::output::{JsonEnvelope, PagingMeta, StatsMeta};
use crate::schema::{enrich_message_as_hit, enrich_native_fts_hit, SearchHit};
use crate::util::{
    effective_limit_all, open_db_all, print_cache_stats, print_detection_note, try_remote_or_local,
};
use crate::OutputFormat;

// Unused imports kept for Task 6 cleanup reference:
// use crate::util::print_fts_stats;
// use wx_db::{FtsSearchResult};

#[allow(clippy::too_many_arguments)]
pub fn cmd_search(
    keyword: &str,
    scope: SearchScope,
    data_dir: Option<PathBuf>,
    account: Option<String>,
    key: Option<String>,
    limit: usize,
    offset: usize,
    all: bool,
    format: OutputFormat,
    server: ThinClientCliArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    scope.validate()?;
    let options = ThinClientOptions::resolve_from_process_env(server);
    let effective_limit = effective_limit_all(all, limit);

    let envelope = try_remote_or_local(
        &options,
        |client, health| {
            if scope.is_scoped() && !health.scoped_search {
                return Err(ThinClientError::new(ThinClientErrorKind::BadRequest,
                    "the connected server does not support search filters. For a local account use --no-server, or use a server with scoped_search support"));
            }
            fetch_remote_search(client, keyword, &scope, effective_limit, offset)
        },
        || {
            load_local_search(
                keyword,
                &scope,
                data_dir,
                account,
                key,
                effective_limit,
                offset,
            )
        },
        "search",
    )?;
    print_search_output(&envelope, format)
}

fn load_local_search(
    keyword: &str,
    scope: &SearchScope,
    data_dir: Option<PathBuf>,
    account: Option<String>,
    key: Option<String>,
    effective_limit: usize,
    offset: usize,
) -> Result<JsonEnvelope<SearchHit>, Box<dyn std::error::Error>> {
    let acct = AccountContext::resolve(&ResolveParams {
        account: account.as_deref(),
        data_dir: data_dir.as_deref(),
        key_hex: key.as_deref(),
    })?;
    print_detection_note(&acct);

    let (db, _cache, stats) = open_db_all(&acct, crate::util::decrypt_progress_callback)?;
    if let Some(ref s) = stats {
        print_cache_stats(s);
    }
    let resolver = ContactResolver::build(&db)?;
    let self_wxid = &acct.base_wxid;

    let search_start = std::time::Instant::now();

    if let Some(fts_path) = db.message_fts_path.as_deref() {
        match db.open_related_readonly(fts_path).and_then(|conn| {
            register_mm_fts_tokenizer(&conn).map_err(wx_db::DbError::FtsInit)?;
            search_scoped_message_fts(&conn, keyword, scope, effective_limit, offset, None)
        }) {
            Ok(result) => {
                return Ok(native_fts_envelope(
                    result,
                    &resolver,
                    self_wxid,
                    effective_limit,
                    offset,
                    &search_start,
                ));
            }
            Err(e) => eprintln!("Native FTS unavailable, falling back to scan: {e}"),
        }
    }

    let envelope = scan_envelope(
        keyword,
        scope,
        &db,
        &resolver,
        self_wxid,
        effective_limit,
        offset,
        &search_start,
    )?;
    for warning in &envelope.stats.shard_warnings {
        eprintln!("warning: shard {}: {}", warning.path, warning.reason);
    }
    if envelope.stats.skipped > 0 {
        eprintln!(
            "warning: {} messages skipped (decode error)",
            envelope.stats.skipped
        );
    }
    Ok(envelope)
}

fn fetch_remote_search(
    client: &ThinClient,
    keyword: &str,
    scope: &SearchScope,
    limit: usize,
    offset: usize,
) -> Result<JsonEnvelope<SearchHit>, ThinClientError> {
    let mut query = vec![
        ("q".to_string(), keyword.to_string()),
        ("limit".to_string(), limit.to_string()),
        ("offset".to_string(), offset.to_string()),
    ];
    if let Some(talker) = &scope.talker {
        query.push(("talker".to_string(), talker.clone()));
    }
    if let Some(since) = scope.since {
        query.push(("since".to_string(), since.to_string()));
    }
    if let Some(until) = scope.until {
        query.push(("until".to_string(), until.to_string()));
    }
    client.get_json("/api/v1/search", &query)
}

fn print_search_output(
    envelope: &JsonEnvelope<SearchHit>,
    format: OutputFormat,
) -> Result<(), Box<dyn std::error::Error>> {
    match format {
        OutputFormat::Json => println!("{}", serde_json::to_string_pretty(envelope)?),
        OutputFormat::Text => render_search_text(&envelope.items),
    }
    Ok(())
}

fn render_search_text(items: &[SearchHit]) {
    for hit in items {
        let ts = chrono::DateTime::from_timestamp(hit.create_time, 0)
            .map(|dt| {
                dt.with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();

        if wx_db::is_group_chat(&hit.talker) {
            println!(
                "{ts}  [群「{}」] {}: {}",
                display_name_only(&hit.talker_display_name, &hit.talker),
                display_name_only(&hit.sender_display_name, &hit.sender),
                hit.snippet
            );
        } else {
            println!(
                "{ts}  [{}] {}",
                display_name_only(&hit.talker_display_name, &hit.talker),
                hit.snippet
            );
        }
    }
}

fn display_name_only<'a>(display: &'a str, wxid: &str) -> &'a str {
    let suffix = format!("（{wxid}）");
    display
        .strip_suffix(&suffix)
        .filter(|name| !name.is_empty())
        .unwrap_or(display)
}

/// Native FTS path: return the existing JSON envelope contract.
pub(super) fn native_fts_envelope(
    result: wx_db::NativeFtsResult,
    resolver: &ContactResolver,
    self_wxid: &str,
    limit: usize,
    offset: usize,
    search_start: &std::time::Instant,
) -> JsonEnvelope<SearchHit> {
    let total_hits = result.total_hits;
    let returned = result.hits.len();

    let enriched: Vec<SearchHit> = result
        .hits
        .into_iter()
        .map(|hit| enrich_native_fts_hit(hit, self_wxid, resolver))
        .collect();
    JsonEnvelope {
        items: enriched,
        paging: PagingMeta {
            limit,
            offset,
            returned,
            has_more: offset.saturating_add(returned) < total_hits,
            total: total_hits,
        },
        stats: StatsMeta {
            scanned: 0,
            skipped: 0,
            elapsed_ms: Some(search_start.elapsed().as_millis() as u64),
            shard_warnings: Vec::new(),
        },
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn scan_envelope(
    keyword: &str,
    scope: &SearchScope,
    db: &wx_db::WechatDb,
    resolver: &ContactResolver,
    self_wxid: &str,
    limit: usize,
    offset: usize,
    search_start: &std::time::Instant,
) -> Result<JsonEnvelope<SearchHit>, wx_db::DbError> {
    let result = db.scan_message_search(keyword, scope, limit, offset)?;
    let mut envelope = JsonEnvelope::from_message_query_result(result, limit, offset, |message| {
        enrich_message_as_hit(message, self_wxid, resolver)
    });
    envelope.stats.elapsed_ms = Some(search_start.elapsed().as_millis() as u64);
    Ok(envelope)
}
