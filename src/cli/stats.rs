use super::output::OutputOpts;
use crate::ipc::selection::{Bucket, Filters, Scan, Scope, Selection};
use anyhow::Result;
use clap::Args;

#[derive(Args)]
pub struct StatsArgs {
    /// 会话名称或 ID。省略时统计所有可见的普通消息会话
    #[arg(conflicts_with = "chats")]
    chat: Option<String>,
    /// 限定会话，可重复
    #[arg(long = "in", value_name = "CHAT")]
    chats: Vec<String>,
    /// 仅统计匹配该关键词的消息
    #[arg(long)]
    keyword: Option<String>,
    /// 趋势粒度，周从星期一开始
    #[arg(long, default_value = "day")]
    bucket: Bucket,
    /// 会话和发送者排行榜各自显示的最多条数
    #[arg(long, default_value_t = 10)]
    top: usize,
    /// 起始时间，支持 7d、12h、today、本地日期时间、RFC3339、Unix 秒
    #[arg(long)]
    since: Option<String>,
    /// 结束时间，日期包含当日
    #[arg(long)]
    until: Option<String>,
    #[command(flatten)]
    filters: Filters,
    /// 输出 JSON（默认 YAML）
    #[arg(long)]
    pub json: bool,
}
impl StatsArgs {
    pub fn run(mut self, opts: OutputOpts) -> Result<()> {
        self.chats.extend(self.chat);
        let mut selection = Selection {
            filters: self.filters,
            ..Default::default()
        };
        let (since, until) =
            super::history::range(&mut selection, self.since.as_deref(), self.until.as_deref())?;
        let (with_meta, debug_source) = opts.request_flags();
        super::selection::show(
            Scan {
                selection,
                scope: Scope::Stats {
                    chats: self.chats,
                    keyword: self.keyword,
                    bucket: self.bucket,
                },
                limit: self.top,
                offset: 0,
                since,
                until,
                count_by_chat: false,
                with_meta,
                debug_source,
            },
            opts,
        )
    }
}
