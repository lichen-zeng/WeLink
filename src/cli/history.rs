use super::output::OutputOpts;
use super::selection::{self, QueryArgs};
use crate::ipc::selection::{Position, Scope, Selection};
use anyhow::Result;

pub fn cmd_history(
    args: QueryArgs,
    position: Position,
    chat: String,
    limit: usize,
    after: Option<String>,
    before: Option<String>,
    opts: OutputOpts,
) -> Result<()> {
    let mut scan = args.build(Scope::History { chat, position }, limit, opts)?;
    scan.since = selection::lower(
        scan.since,
        before.as_deref().map(parse_time_or_unix).transpose()?,
    )?;
    scan.until = selection::upper(
        scan.until,
        after.as_deref().map(parse_time_or_unix).transpose()?,
    )?;
    selection::show(scan, opts)
}

/// All relative bounds of a request share a clock, including later pages.
pub fn range(
    selection: &mut Selection,
    since: Option<&str>,
    until: Option<&str>,
) -> Result<(Option<i64>, Option<i64>)> {
    use crate::ipc::selection::{decode, Cursor};
    let reference = selection
        .cursor
        .as_deref()
        .map(decode::<Cursor<serde::de::IgnoredAny>>)
        .transpose()?
        .and_then(|c| c.as_of)
        .unwrap_or_else(|| chrono::Local::now().timestamp());
    let mut relative = false;
    let start = since
        .map(|s| bound(s, false, reference, &mut relative))
        .transpose()?;
    let mut end = until
        .map(|s| bound(s, true, reference, &mut relative))
        .transpose()?;
    if relative {
        selection.as_of = Some(reference);
        if end.is_none() {
            end = Some(reference);
        }
    }
    anyhow::ensure!(
        !matches!((start,end),(Some(a),Some(b)) if a>b),
        "起始时间晚于结束时间"
    );
    Ok((start, end))
}

pub fn parse_time_or_unix(s: &str) -> Result<i64> {
    // The legacy strict cursor is an absolute instant, not a moving window.
    absolute(s.trim(), false)
}

#[cfg(test)]
fn parse_time(s: &str) -> Result<i64> {
    bound(s, false, chrono::Local::now().timestamp(), &mut false)
}
#[cfg(test)]
fn parse_time_end(s: &str) -> Result<i64> {
    bound(s, true, chrono::Local::now().timestamp(), &mut false)
}

fn bound(input: &str, end: bool, now: i64, relative: &mut bool) -> Result<i64> {
    use anyhow::Context;
    let s = input.trim();
    if matches!(s, "today" | "yesterday") {
        *relative = true;
        let day = chrono::DateTime::from_timestamp(now, 0)
            .context("时间超出范围")?
            .with_timezone(&chrono::Local)
            .date_naive();
        let day = if s == "yesterday" {
            day.pred_opt().context("日期超出范围")?
        } else {
            day
        };
        return local_day(day, end);
    }
    if let Some(unit) = s
        .chars()
        .last()
        .filter(|c| matches!(c, 's' | 'm' | 'h' | 'd' | 'w'))
    {
        let digits = &s[..s.len() - 1];
        anyhow::ensure!(
            !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()),
            "无效的相对时间 {input}"
        );
        let n = digits.parse::<i64>()?;
        let scale = match unit {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            _ => 604800,
        };
        let ts = n
            .checked_mul(scale)
            .and_then(|d| now.checked_sub(d))
            .context("时间超出范围")?;
        anyhow::ensure!(n > 0 && ts >= 0, "相对时间须为正，且不早于 Unix 纪元");
        *relative = true;
        return Ok(ts);
    }
    absolute(s, end)
}
fn local_day(d: chrono::NaiveDate, end: bool) -> Result<i64> {
    let dt = if end {
        d.and_hms_opt(23, 59, 59)
    } else {
        d.and_hms_opt(0, 0, 0)
    };
    dt.and_then(|t| t.and_local_timezone(chrono::Local).single())
        .map(|t| t.timestamp())
        .ok_or_else(|| anyhow::anyhow!("本地日期边界无效 {d}"))
}
fn absolute(s: &str, end: bool) -> Result<i64> {
    if !s.is_empty() && s.bytes().all(|v| v.is_ascii_digit()) {
        let n = s.parse::<i64>()?;
        anyhow::ensure!(n <= 253402300799, "请使用 Unix 秒时间戳");
        return Ok(n);
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(s) {
        anyhow::ensure!(dt.timestamp_subsec_nanos() == 0, "时间精度为秒");
        return Ok(dt.timestamp());
    }
    if let Ok(date) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return local_day(date, end);
    }
    let local = s.replace('T', " ");
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"] {
        if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(&local, f) {
            return dt
                .and_local_timezone(chrono::Local)
                .single()
                .map(|v| v.timestamp())
                .ok_or_else(|| anyhow::anyhow!("本地时间不存在或有歧义 {s}，请指定时区"));
        }
    }
    anyhow::bail!(
        "无法解析时间 '{s}'，支持本地日期、日期时间、RFC3339、Unix 秒或相对时间（如 7d、12h）"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::selection::{Cursor, MessageType, Order};
    use chrono::{Local, TimeZone};

    #[test]
    fn parse_msg_type_accepts_slugs_and_codes() {
        for (slug, n) in [
            ("text", 1),
            ("appmsg", 49),
            ("49", 49),
            ("revoke", 10002),
            ("image", 3),
            ("type_123", 123),
        ] {
            assert_eq!(slug.parse::<MessageType>().unwrap(), MessageType::Base(n));
        }
        assert_eq!("file".parse::<MessageType>().unwrap(), MessageType::File);
    }
    #[test]
    fn parse_msg_type_required_errors_on_unknown() {
        for bad in ["", "bad", "type_", "-1", "4294967296"] {
            assert!(bad.parse::<MessageType>().is_err());
        }
    }
    #[test]
    fn epoch_and_explicit_offsets_are_timezone_independent() {
        for s in ["0", "1970-01-01T00:00:00Z", "1970-01-01T08:00:00+08:00"] {
            assert_eq!(parse_time(s).unwrap(), 0);
        }
        assert_eq!(
            parse_time("2026-12-01T08:00").unwrap(),
            parse_time("2026-12-01 08:00:00").unwrap()
        );
        assert_eq!(
            parse_time_end("2026-12-01").unwrap(),
            parse_time("2026-12-01 23:59:59").unwrap()
        );
    }
    #[test]
    fn relative_units_and_local_calendar_boundaries() {
        let now = Local
            .with_ymd_and_hms(2024, 3, 1, 12, 0, 0)
            .single()
            .unwrap()
            .timestamp();
        for (s, sec) in [
            ("1s", 1),
            ("90m", 5400),
            ("12h", 43200),
            ("7d", 604800),
            ("1w", 604800),
        ] {
            let mut relative = false;
            assert_eq!(bound(s, false, now, &mut relative).unwrap(), now - sec);
            assert!(relative);
        }
        assert_eq!(
            bound("yesterday", true, now, &mut false).unwrap(),
            parse_time("2024-02-29 23:59:59").unwrap()
        );
        assert_eq!(
            bound("today", false, now, &mut false).unwrap(),
            parse_time("2024-03-01 00:00").unwrap()
        );
    }
    #[test]
    fn later_pages_use_reference_from_cursor() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
        let c = Cursor {
            order: Order::Asc,
            key: (),
            filter: "test".into(),
            as_of: Some(1_700_000_000),
        };
        let mut s = Selection {
            cursor: Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c).unwrap())),
            ..Default::default()
        };
        assert_eq!(
            range(&mut s, Some("1h"), None).unwrap(),
            (Some(1_699_996_400), Some(1_700_000_000))
        );
        assert_eq!(s.as_of, Some(1_700_000_000));
    }
    #[test]
    fn invalid_ranges_fail_before_querying() {
        for bad in [
            "0d",
            "-1h",
            "2.5d",
            "2months",
            "9223372036854775807w",
            "1700000000000",
            "2023-02-29",
            "11:22",
            "2024-01-01T01:02:03.2Z",
        ] {
            assert!(parse_time(bad).is_err(), "{bad}");
        }
        assert!(range(&mut Selection::default(), Some("1h"), Some("2d")).is_err());
    }
}
