//! One-pass aggregates of rows that already passed the message filters.
//! Memory depends on distinct IDs and dates, never on the size of the bodies.
use super::*;
use crate::ipc::selection::Bucket;
use chrono::{Datelike, NaiveDate, Timelike};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Report {
    days: BTreeMap<NaiveDate, usize>,
    senders: HashMap<String, i64>,
    types: BTreeMap<i64, usize>,
    apps: BTreeMap<String, usize>,
    hours: [usize; 24],
    weekdays: [usize; 7],
    unknown_sender: usize,
    first: Option<i64>,
    last: Option<i64>,
}
impl Report {
    pub(super) fn record(&mut self, ts: i64, ty: i64, sender: &str) -> Result<()> {
        let date = Local
            .timestamp_opt(ts, 0)
            .single()
            .context("消息时间超出范围")?;
        *self.days.entry(date.date_naive()).or_default() += 1;
        *self.types.entry(type_code(ty)).or_default() += 1;
        self.hours[date.hour() as usize] += 1;
        self.weekdays[date.weekday().num_days_from_monday() as usize] += 1;
        if sender.is_empty() {
            self.unknown_sender += 1;
        } else {
            *self.senders.entry(sender.into()).or_default() += 1;
        }
        self.first = Some(self.first.map_or(ts, |t| t.min(ts)));
        self.last = Some(self.last.map_or(ts, |t| t.max(ts)));
        Ok(())
    }

    pub(super) fn record_app(&mut self, kind: Option<MessageType>) {
        let id = match kind {
            Some(MessageType::File) => "file",
            Some(MessageType::Quote) => "quote",
            Some(MessageType::Link) => "link",
            Some(MessageType::Forward) => "forward",
            Some(MessageType::Miniprogram) => "miniprogram",
            _ => "unknown",
        };
        *self.apps.entry(id.into()).or_default() += 1;
    }
    pub(super) fn finish(self, out: &mut Value, bucket: Bucket, top: usize, names: &Names) {
        if !self.apps.is_empty() {
            out["by_appmsg_type"] = json!(self.apps);
        }
        let mut periods = BTreeMap::<String, usize>::new();
        let mut prev: Option<NaiveDate> = None;
        let (mut streak, mut longest) = (0usize, 0usize);
        for (&day, n) in &self.days {
            let label = match bucket {
                Bucket::Day => day.to_string(),
                Bucket::Week => day.format("%G-W%V").to_string(),
                Bucket::Month => day.format("%Y-%m").to_string(),
            };
            *periods.entry(label).or_default() += n;
            streak = if prev.and_then(|p| p.succ_opt()) == Some(day) {
                streak + 1
            } else {
                1
            };
            longest = longest.max(streak);
            prev = Some(day);
        }
        let mut by_type: Vec<_> = self.types.into_iter().collect();
        by_type.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        out["by_type"] = Value::Array(
            by_type
                .into_iter()
                .map(|(t, n)| {
                    json!({
                        "type":fmt_type(t),"type_code":t,"type_id":type_id(t),"count":n
                    })
                })
                .collect(),
        );
        out["by_hour"] = Value::Array(
            self.hours
                .into_iter()
                .enumerate()
                .map(|(h, n)| json!({"hour":h,"count":n}))
                .collect(),
        );
        out["by_weekday"] = Value::Array(
            self.weekdays
                .into_iter()
                .enumerate()
                .map(|(d, n)| json!({"weekday":d+1,"count":n}))
                .collect(),
        );
        out["bucket"] = json!(bucket);
        out["trend"] = Value::Array(
            periods
                .into_iter()
                .map(|(label, n)| json!({"period":label,"count":n}))
                .collect(),
        );
        out["active_days"] = json!(self.days.len());
        out["longest_streak_days"] = json!(longest);
        out["first_timestamp"] = json!(self.first);
        out["last_timestamp"] = json!(self.last);
        out["sender_count"] = json!(self.senders.len());
        out["unknown_sender_count"] = json!(self.unknown_sender);
        out["top_senders"] = Value::Array(group_top_senders(
            &self.senders,
            &names.map,
            &HashMap::new(),
            top,
        ));
    }
}
