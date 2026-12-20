//! Shared typed contract for complete scans. A separate IPC variant prevents
//! an older daemon from silently ignoring a filter or pagination option.
use anyhow::{ensure, Result};
use clap::{Args, ValueEnum};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    Asc,
    Desc,
}

#[derive(Args, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Selection {
    /// 按逗号选择消息字段，保留外层分页和完整性信息
    #[arg(long,value_delimiter=',',value_parser=["message_id","local_id","sort_seq","server_id","timestamp","time","username","chat","chat_type","is_group","sender","sender_username","sender_group_nickname","sender_contact_display","content","type","type_id","type_code","appmsg_type","appmsg_type_id","url","file","quote","forward","matched_in","is_anchor"])]
    pub fields: Vec<String>,
    /// 扫描所有已知普通消息分片，不采用最近会话窗口或全文索引
    #[arg(long)]
    pub full: bool,
    /// 返回全部匹配项（按结果量占用内存）
    #[arg(long, conflicts_with_all=["limit","offset","cursor"])]
    pub all: bool,
    /// 选择及输出方向，asc 从最早开始，desc 从最新开始
    #[arg(long)]
    pub order: Option<Order>,
    /// 传入同条件同方向上次返回的 next_cursor
    #[arg(long, conflicts_with = "offset")]
    pub cursor: Option<String>,
    #[command(flatten)]
    pub filters: Filters,
    #[arg(skip)]
    pub as_of: Option<i64>,
}

/// One set of message filters for search, history, timeline, export and stats.
#[derive(Args, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filters {
    /// 筛选消息关键词，可重复
    #[arg(long = "keyword", value_name = "WORD")]
    pub terms: Vec<String>,
    /// 多关键词匹配方式，默认任意一个命中
    #[arg(long = "match", value_enum)]
    pub matching: Option<Matching>,
    /// 消息类型 text/image/voice/video/card/sticker/location/link/file/quote/forward/miniprogram/appmsg/call/system/revoke 或数字
    #[arg(long = "type", value_name = "TYPE", value_delimiter = ',')]
    pub msg_type: Vec<MessageType>,

    /// 只看指定发送者的账号 ID，可重复
    #[arg(long, value_name = "ID")]
    pub sender: Vec<String>,
    /// 只看自己发送的消息。需要在本地设置 WELINK_SELF_ID
    #[arg(long, conflicts_with = "sender")]
    #[serde(skip)]
    pub from_me: bool,
    #[command(flatten)]
    pub privacy: Privacy,
    /// 只看指定会话类型，可重复或用逗号分隔
    #[arg(long, value_delimiter=',', value_parser=["private","group","official","folded"])]
    pub chat_type: Vec<String>,
}

#[derive(Args, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Position {
    /// 仅取严格大于该排序序号的记录，默认升序
    #[arg(long)]
    pub after_sort_seq: Option<i64>,
    /// 仅取严格小于该排序序号的记录
    #[arg(long)]
    pub before_sort_seq: Option<i64>,
    /// 定位唯一排序序号；重复时改用 message_id
    #[arg(long, group="anchor", conflicts_with_all=["limit","offset","all","cursor","before_sort_seq","after_sort_seq"])]
    pub around_sort_seq: Option<i64>,
    /// 定位唯一非零服务器消息 ID
    #[arg(long, group="anchor", conflicts_with_all=["limit","offset","all","cursor","before_sort_seq","after_sort_seq"])]
    pub around_server_id: Option<i64>,
    /// 传入完整扫描结果中的 message_id，精确定位同秒、同序号消息
    #[arg(long, group="anchor", conflicts_with_all=["limit","offset","all","cursor","before_sort_seq","after_sort_seq"])]
    pub around_id: Option<String>,
    /// 锚点前后各取多少条（默认 10）
    #[arg(long, requires = "anchor")]
    pub context: Option<usize>,
}

/// Per-invocation exclusions. Read JSON only on the client, send the resolved
/// IDs over IPC. The daemon never opens a path supplied by an IPC request.
#[derive(Args, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Privacy {
    /// 按会话 ID 排除，可重复
    #[arg(long, value_name = "ID")]
    pub exclude_chat: Vec<String>,
    /// 按发送者 ID 排除，可重复。身份不明的消息同时过滤
    #[arg(long, value_name = "ID")]
    pub exclude_sender: Vec<String>,
    /// 读取本次查询的 JSON 排除规则
    #[arg(long, value_name = "FILE")]
    #[serde(skip)]
    pub privacy_file: Option<std::path::PathBuf>,
    #[arg(skip)]
    pub exclude_members: std::collections::BTreeMap<String, Vec<String>>,
}

impl Privacy {
    pub fn validate(&self) -> Result<()> {
        let ids = self
            .exclude_chat
            .iter()
            .chain(&self.exclude_sender)
            .chain(self.exclude_members.values().flatten());
        ensure!(
            ids.into_iter().all(|s| !s.is_empty() && s.trim() == s),
            "排除规则中的 ID 不得为空或带有首尾空格"
        );
        ensure!(
            self.exclude_members
                .keys()
                .all(|g| g.ends_with("@chatroom") && g.trim() == g && g.len() > 9),
            "exclude_members 的键必须是群聊 ID"
        );
        Ok(())
    }
    pub fn allows_sender(&self, chat: &str, sender: &str) -> bool {
        let members = self.exclude_members.get(chat);
        if sender.is_empty() {
            return self.exclude_sender.is_empty() && members.is_none();
        }
        !self.exclude_sender.iter().any(|id| id == sender)
            && !members.is_some_and(|ids| ids.iter().any(|id| id == sender))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageType {
    Base(u32),
    Link,
    File,
    Quote,
    Forward,
    Miniprogram,
}

impl MessageType {
    pub fn code(self) -> i64 {
        match self {
            Self::Base(n) => i64::from(n),
            _ => 49,
        }
    }
    pub fn app_kind(sub: i64) -> Option<Self> {
        Some(match sub {
            5 => Self::Link,
            6 => Self::File,
            19 => Self::Forward,
            57 => Self::Quote,
            33 | 36 | 44 => Self::Miniprogram,
            _ => return None,
        })
    }
}

impl std::str::FromStr for MessageType {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        Ok(match s {
            "link" => Self::Link,
            "file" => Self::File,
            "quote" => Self::Quote,
            "forward" => Self::Forward,
            "miniprogram" => Self::Miniprogram,
            _ => Self::Base(match s {
                "text" => 1,
                "image" => 3,
                "voice" => 34,
                "video" => 43,
                "card" => 42,
                "sticker" => 47,
                "location" => 48,
                "appmsg" => 49,
                "call" => 50,
                "system" => 10000,
                "revoke" => 10002,
                v => v
                    .strip_prefix("type_")
                    .unwrap_or(v)
                    .parse::<u32>()
                    .map_err(|_| format!("未知消息类型 '{v}'"))?,
            }),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Bucket {
    Day,
    Week,
    Month,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Matching {
    Any,
    All,
}

// A cursor carries the reference second used to resolve relative time filters.
// The daemon still checks the normalized filters and order before continuing.
#[derive(Serialize, Deserialize)]
pub struct Cursor<T> {
    pub order: Order,
    pub key: T,
    pub filter: String,
    pub as_of: Option<i64>,
}

pub fn decode<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T> {
    use anyhow::Context;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    ensure!(raw.len() <= 4096, "游标或消息位置过长");
    let buf = URL_SAFE_NO_PAD
        .decode(raw)
        .context("无效的游标或消息位置")?;
    serde_json::from_slice(&buf).context("无效的游标或消息位置")
}

impl Position {
    pub fn anchored(&self) -> bool {
        self.around_sort_seq.is_some()
            || self.around_server_id.is_some()
            || self.around_id.is_some()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    History { chat: String, position: Position },
    Search { chats: Vec<String> },
    Timeline { chats: Vec<String> },
    Stats { chats: Vec<String>, bucket: Bucket },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scan {
    pub scope: Scope,
    pub selection: Selection,
    pub offset: usize,
    pub limit: usize,
    pub since: Option<i64>,
    pub until: Option<i64>,
    pub count_by_chat: bool,
    pub with_meta: bool,
    pub debug_source: bool,
}

impl Scan {
    // Projection is deliberately excluded. Changes to the row shape must not
    // affect the selected source, order or set of matching messages.
    pub fn simple(&self) -> bool {
        let s = &self.selection;
        let f = &s.filters;
        let scope_ok = match &self.scope {
            Scope::History { position, .. } => *position == Position::default(),
            Scope::Timeline { chats } => chats.is_empty(),
            Scope::Search { .. } => f.terms.len() == 1,
            Scope::Stats { .. } => false,
        };
        scope_ok
            && !self.count_by_chat
            && self.offset == 0
            && !s.full
            && !s.all
            && s.order.is_none()
            && s.cursor.is_none()
            && s.as_of.is_none()
            && (matches!(self.scope, Scope::Search { .. }) || f.terms.is_empty())
            && *f
                == Filters {
                    terms: f.terms.clone(),
                    ..Default::default()
                }
    }

    pub fn validate(&self) -> Result<()> {
        let s = &self.selection;
        ensure!(
            self.limit > 0 && self.limit.checked_add(self.offset).is_some(),
            "limit 必须为正，且 offset + limit 不得溢出"
        );
        ensure!(
            !s.all || (self.offset == 0 && s.cursor.is_none()),
            "--all 不与分页参数合用"
        );
        ensure!(
            s.cursor.is_none() || self.offset == 0,
            "--cursor 不与 --offset 合用"
        );
        ensure!(
            !matches!((self.since,self.until),(Some(a),Some(b)) if a>b),
            "起始时间晚于结束时间"
        );
        s.filters.privacy.validate()?;
        ensure!(
            !self.count_by_chat
                || (!matches!(self.scope, Scope::History { .. })
                    && self.offset == 0
                    && s.cursor.is_none()
                    && !s.all
                    && s.order.is_none()),
            "按会话计数不能用于历史记录或与分页、排序合用"
        );
        ensure!(
            s.filters
                .sender
                .iter()
                .all(|v| !v.is_empty() && v.trim() == v),
            "过滤 ID 不得为空"
        );
        if let Scope::Stats { .. } = &self.scope {
            ensure!(
                self.limit <= 1000
                    && self.offset == 0
                    && s.cursor.is_none()
                    && !s.all
                    && s.order.is_none()
                    && !self.count_by_chat,
                "统计仅接受 1 到 1000 的 --top，不支持分页或排序"
            );
        }
        let f = &s.filters;
        ensure!(
            f.terms.iter().all(|k| !k.trim().is_empty())
                && (!f.terms.is_empty()
                    || (!matches!(self.scope, Scope::Search { .. }) && f.matching.is_none())),
            "关键词不能为空"
        );
        ensure!(
            s.fields.is_empty()
                || (!self.count_by_chat && !matches!(self.scope, Scope::Stats { .. })),
            "汇总查询不支持 --fields"
        );
        if let Scope::History { position: p, .. } = &self.scope {
            let anchors = [
                p.around_id.is_some(),
                p.around_server_id.is_some(),
                p.around_sort_seq.is_some(),
            ]
            .into_iter()
            .filter(|b| *b)
            .count();
            ensure!(anchors <= 1, "只能选择一个锚点");
            ensure!(p.around_server_id != Some(0), "server_id 不能为 0");
            ensure!(
                p.context.is_none() || p.anchored(),
                "--context 必须指定锚点"
            );
            ensure!(p.context.unwrap_or(10) <= 10000, "--context 最大为 10000");
            ensure!(
                !p.anchored()
                    || (self.offset == 0
                        && s.cursor.is_none()
                        && !s.all
                        && p.after_sort_seq.is_none()
                        && p.before_sort_seq.is_none()),
                "上下文定位不能与分页或序号范围合用"
            );
            ensure!(
                !matches!((p.after_sort_seq,p.before_sort_seq),(Some(a),Some(b)) if a>=b),
                "序号区间无效"
            );
        }
        Ok(())
    }

    pub fn order(&self) -> Order {
        self.selection.order.unwrap_or_else(|| match &self.scope {
            Scope::History { position: p, .. } if p.anchored() || p.after_sort_seq.is_some() => {
                Order::Asc
            }
            _ => Order::Desc,
        })
    }
}
