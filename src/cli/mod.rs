mod capabilities;
mod ipc_client;
pub mod attachments;
pub mod biz_articles;
pub mod contacts;
pub mod daemon_cmd;
pub mod doctor;
pub mod export;
pub mod extract;
pub mod favorites;
pub mod history;
pub(crate) mod init;
pub mod key_cmd;
pub mod media;
pub mod members;
pub mod new_messages;
pub mod output;
pub mod search;
mod selection;
pub mod sessions;
pub mod sns_feed;
pub mod sns_notifications;
pub mod sns_search;
pub mod stats;
pub mod timeline;
pub mod transport;
pub mod unread;
pub mod update;
pub mod watch;

use self::output::OutputOpts;
use self::selection::QueryArgs;
use crate::ipc::selection::{Position, Privacy};
use anyhow::Result;
use clap::{Parser, Subcommand};

/// 微令 · WeLink — 微信本地数据 CLI
#[derive(Parser)]
#[command(name = "welink", version = env!("CARGO_PKG_VERSION"), about = "微令 · WeLink — 微信本地数据 CLI")]
pub struct Cli {
    /// 查询后端。auto 优先复用已运行的 daemon，IPC 不可用时在当前进程只读查询
    #[arg(long, global = true, value_enum, env = "WELINK_BACKEND", default_value = "auto")]
    backend: transport::Backend,
    /// 返回更重的 freshness/source 元数据（如 per-shard latest、cache modes）
    #[arg(long, global = true)]
    with_meta: bool,
    /// 在 meta 里暴露真实 shard 路径（调试用）
    #[arg(long, global = true, hide = true)]
    debug_source: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 只读检查 IPC、文件和 direct 查询能力，不返回账号、路径或正文
    Capabilities {
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 初始化：检测数据目录并扫描加密密钥
    Init {
        /// 强制重新扫描（与已有有效密钥合并，不会因部分失败而清空）
        #[arg(long)]
        force: bool,
        /// macOS: LLDB hook 等待秒数（0=禁用）。内存扫描配不齐冷分片时，
        /// 在等待期间打开微信会话可捕获 per-DB AES key。
        #[arg(long)]
        hook_seconds: Option<u64>,
    },
    /// 列出最近会话
    Sessions {
        /// 会话数量
        #[arg(short = 'n', long, default_value = "20", value_parser = selection::positive_limit)]
        limit: usize,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 查看聊天记录
    History {
        #[command(flatten)]
        args: QueryArgs,
        #[command(flatten)]
        position: Position,
        /// 聊天对象名称（支持模糊匹配）
        chat: String,
        /// 消息数量
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 游标：只返回比该时间更旧的消息（Unix 秒或日期；通常传上一页最旧 timestamp）
        #[arg(long = "older-than")]
        after: Option<String>,
        /// 游标：只返回比该时间更新的消息
        #[arg(long = "newer-than")]
        before: Option<String>,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 搜索消息
    Search {
        #[command(flatten)]
        args: QueryArgs,
        /// 按会话统计全部匹配记录，不输出原文
        #[arg(long, conflicts_with_all = ["limit", "offset", "cursor", "all", "order"])]
        count_by_chat: bool,
        /// 搜索关键词，可指定多个
        #[arg(required=true)]
        keyword: Vec<String>,
        /// 限定聊天（可多次指定）
        #[arg(long = "in", value_name = "CHAT")]
        chats: Vec<String>,
        /// 结果数量
        #[arg(short = 'n', long, default_value = "20", value_parser = selection::positive_limit)]
        limit: usize,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 查询联系人、群聊及公众号
    Contacts {
        /// 按会话类型筛选，可重复或逗号分隔
        #[arg(long, value_delimiter=',', value_parser=["private","group","official","folded"])]
        chat_type: Vec<String>,
        /// 按名字过滤
        #[arg(short = 'q', long)]
        query: Option<String>,
        /// 显示数量
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 导出聊天记录到文件
    Export {
        #[command(flatten)]
        args: QueryArgs,
        /// 聊天对象名称
        chat: String,
        /// 最多导出条数
        #[arg(short = 'n', long, default_value = "500", value_parser = selection::positive_limit)]
        limit: usize,
        /// 输出格式 [markdown|txt|json|jsonl|csv|yaml]
        #[arg(short = 'f', long, default_value = "markdown", value_parser = ["markdown", "txt", "json", "jsonl", "csv", "yaml"])]
        format: String,
        /// 输出文件（默认 stdout）
        #[arg(short = 'o', long)]
        output: Option<String>,
    },
    /// 显示有未读消息的会话
    Unread {
        /// 显示数量
        #[arg(short = 'n', long, default_value = "20", value_parser = selection::positive_limit)]
        limit: usize,
        /// 按会话类型过滤，逗号分隔。示例：--chat-type private,group 只看真人的未读
        #[arg(long = "chat-type", value_name = "TYPES", value_delimiter = ',',
              value_parser = ["all", "private", "group", "official", "folded"])]
        filter: Vec<String>,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 查看群成员
    Members {
        /// 群聊名称（支持模糊匹配）
        chat: String,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 获取自上次检查以来的新消息
    NewMessages {
        #[command(flatten)]
        progress: new_messages::Progress,
        #[command(flatten)]
        privacy: Privacy,
        /// 每批目标条数，保留末秒内的全部消息
        #[arg(short = 'n', long, default_value = "200", value_parser = selection::positive_limit)]
        limit: usize,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 跨会话统计、活跃时段与趋势
    Stats(stats::StatsArgs),
    /// 查看微信收藏内容
    Favorites {
        /// 显示数量
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 类型过滤 [text|image|article|card|video]
        #[arg(long = "type", value_name = "TYPE",
              value_parser = ["text","image","article","card","video"])]
        fav_type: Option<String>,
        /// 内容关键词搜索
        #[arg(short = 'q', long)]
        query: Option<String>,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 朋友圈动态、搜索与互动通知
    Moments {
        #[command(subcommand)]
        action: MomentsAction,
    },
    /// 查询公众号文章推送（本地缓存）
    Articles {
        /// 显示数量
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 限定公众号（名称模糊匹配）
        #[arg(long)]
        account: Option<String>,
        /// 起始时间，如 7d、12h、today、本地日期时间、RFC3339、Unix 秒
        #[arg(long)]
        since: Option<String>,
        /// 结束时间，日期包含当日
        #[arg(long)]
        until: Option<String>,
        /// 只看有未读的公众号，每个公众号取最新 1 篇
        #[arg(long)]
        unread: bool,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 管理 welink-daemon
    Daemon {
        #[command(subcommand)]
        cmd: DaemonCommands,
    },
    /// 环境 / 密钥 / 分片健康检查
    Doctor {
        /// 输出 JSON
        #[arg(long)]
        json: bool,
        /// 打印修复建议命令
        #[arg(long)]
        fix: bool,
    },
    /// 更新到 GitHub 上发布的最新正式版
    Update {
        /// 只检查是否有新版本，不下载
        #[arg(long)]
        check: bool,
        /// 即使已是最新版本（或源码构建）也重新安装最新正式版
        #[arg(long)]
        force: bool,
        /// 输出 JSON
        #[arg(long)]
        json: bool,
    },
    /// 密钥管理
    Key {
        #[command(subcommand)]
        action: KeyAction,
    },
    /// 跨会话时间线（按时间合并多 chat 消息）
    Timeline {
        #[command(flatten)]
        args: QueryArgs,
        /// 按会话统计全部匹配记录，不输出原文
        #[arg(long, conflicts_with_all = ["limit", "offset", "cursor", "all", "order"])]
        count_by_chat: bool,
        /// 限定会话，可重复
        #[arg(long = "in", value_name = "CHAT")]
        chats: Vec<String>,
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 游标：只返回比该时间更旧的消息
        #[arg(long = "older-than")]
        after: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// 实时监听新消息（轮询 session.db）
    Watch {
        #[command(flatten)]
        progress: new_messages::Progress,
        #[command(flatten)]
        privacy: Privacy,
        /// 每条消息输出一行紧凑 JSON
        #[arg(long, conflicts_with = "json")]
        jsonl: bool,
        /// 轮询间隔毫秒
        #[arg(long = "interval-ms", default_value = "1500")]
        interval: u64,
        /// 每轮拉取条数，保留末秒内的全部消息
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
    /// 列出和导出本地媒体
    Media {
        #[command(subcommand)]
        action: MediaAction,
    },
}

#[derive(Subcommand)]
enum KeyAction {
    /// 扫描进程内存 / LLDB hook 提取密钥（建议 sudo）
    Extract {
        #[arg(long)]
        hook_seconds: Option<u64>,
    },
    /// 列出 all_keys.json 中的密钥
    List {
        #[arg(long)]
        json: bool,
        /// 输出完整 enc_key（默认仅 preview，防误粘贴泄露）
        #[arg(long)]
        show_secrets: bool,
    },
    /// 手动写入某个 DB 的密钥
    Set {
        /// 相对路径，如 message/message_1.db
        db: String,
        /// 64 位 hex
        enc_key: String,
    },
}

#[derive(Subcommand)]
enum MomentsAction {
    /// 朋友圈互动通知：别人对我的朋友圈点赞/评论 + 我评过的帖子下的跟帖
    Notifications {
        /// 显示数量
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 起始时间，如 7d、12h、today、本地日期时间、RFC3339、Unix 秒
        #[arg(long)]
        since: Option<String>,
        /// 结束时间，日期包含当日
        #[arg(long)]
        until: Option<String>,
        /// 包含已读通知（默认仅未读）
        #[arg(long)]
        include_read: bool,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 朋友圈时间线：按时间/作者筛选本地缓存的朋友圈
    Feed {
        /// 显示数量
        #[arg(short = 'n', long, default_value = "20", value_parser = selection::positive_limit)]
        limit: usize,
        /// 起始时间，如 7d、12h、today、本地日期时间、RFC3339、Unix 秒
        #[arg(long)]
        since: Option<String>,
        /// 结束时间，日期包含当日
        #[arg(long)]
        until: Option<String>,
        /// 只看指定作者（昵称 / 备注名 / 微信 ID，模糊匹配）
        #[arg(long = "author")]
        user: Option<String>,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 朋友圈全文搜索：匹配正文关键词
    Search {
        /// 关键词
        keyword: String,
        /// 结果数量
        #[arg(short = 'n', long, default_value = "20", value_parser = selection::positive_limit)]
        limit: usize,
        /// 起始时间，如 7d、12h、today、本地日期时间、RFC3339、Unix 秒
        #[arg(long)]
        since: Option<String>,
        /// 结束时间，日期包含当日
        #[arg(long)]
        until: Option<String>,
        /// 限定作者（昵称 / 备注名 / 微信 ID）
        #[arg(long = "author")]
        user: Option<String>,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum MediaAction {
    /// 列出某会话的图片附件，返回不透明 attachment_id
    List {
        /// 会话名称（联系人显示名 / wxid / @chatroom username 都可以）
        chat: String,
        /// 类型（当前仅支持 image）
        #[arg(long = "type", value_name = "TYPE",
              value_parser = ["image"])]
        kinds: Vec<String>,
        /// 显示数量
        #[arg(short = 'n', long, default_value = "50", value_parser = selection::positive_limit)]
        limit: usize,
        /// 分页偏移
        #[arg(long, default_value = "0")]
        offset: usize,
        /// 起始时间，如 7d、12h、today、本地日期时间、RFC3339、Unix 秒
        #[arg(long)]
        since: Option<String>,
        /// 结束时间，日期包含当日
        #[arg(long)]
        until: Option<String>,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },
    /// 把单个 attachment_id 对应的资源解密写到指定文件路径
    Export {
        /// 由 `welink media list` 输出的不透明 ID（base64url 字符串）
        attachment_id: String,
        /// 输出文件路径（绝对或相对当前工作目录均可；扩展名建议保留为 .jpg 等）
        #[arg(short = 'o', long)]
        output: String,
        /// 目标已存在时覆盖
        #[arg(long)]
        overwrite: bool,
        /// 输出 JSON（默认 YAML）
        #[arg(long)]
        json: bool,
    },

    /// 按 svr_id 从 message/media_0.db 导出语音 silk 原始数据
    Voice {
        /// 消息 server id / svr_id
        svr_id: i64,
        /// 可选 chat username（加速定位）
        #[arg(long)]
        chat: Option<String>,
        /// 输出路径（.silk）
        #[arg(short = 'o', long)]
        output: String,
    },
}

#[derive(Subcommand)]
pub enum DaemonCommands {
    /// 查看 daemon 运行状态
    Status,
    /// 停止 daemon
    Stop,
    /// 查看 daemon 日志
    Logs {
        /// 持续输出（tail -f）
        #[arg(short = 'f', long)]
        follow: bool,
        /// 显示最近 N 行
        #[arg(short = 'n', long, default_value = "50")]
        lines: usize,
    },
}

pub fn run() {
    let cli = Cli::parse();
    if matches!(cli.command, Commands::Update { .. }) {
        update::cleanup_previous_update();
    }
    if let Err(e) = dispatch(cli) {
        eprintln!("错误: {}", e);
        std::process::exit(1);
    }
}

fn dispatch(cli: Cli) -> Result<()> {
    transport::configure(cli.backend, cli.with_meta || cli.debug_source);
    let base_with_meta = cli.with_meta;
    let base_debug_source = cli.debug_source;
    match cli.command {
        Commands::Capabilities { json } => capabilities::run(json),
        Commands::Init {
            force,
            hook_seconds,
        } => init::cmd_init(force, hook_seconds),
        Commands::Sessions { limit, json } => sessions::cmd_sessions(
            limit,
            OutputOpts {
                json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            },
        ),
        Commands::History {
            args,
            position,
            chat,
            limit,
            after,
            before,
            json,
        } => history::cmd_history(
            args,
            position,
            chat,
            limit,
            after,
            before,
            OutputOpts {
                json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            },
        ),
        Commands::Search {
            args,
            count_by_chat,
            keyword,
            chats,
            limit,
            json,
        } => search::cmd_search(
            args,
            count_by_chat,
            keyword,
            chats,
            limit,
            OutputOpts {
                json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            },
        ),
        Commands::Contacts { query, chat_type, limit, json } => contacts::cmd_contacts(query, chat_type, limit, json),
        Commands::Export {
            args,
            chat,
            limit,
            format,
            output,
        } => {
            let export_json = format == "json";
            export::cmd_export(
                args,
                chat,
                limit,
                format,
                output,
                OutputOpts {
                    json: export_json,
                    with_meta: base_with_meta,
                    debug_source: base_debug_source,
                },
            )
        }
        Commands::Unread {
            limit,
            filter,
            json,
        } => unread::cmd_unread(
            limit,
            filter,
            OutputOpts {
                json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            },
        ),
        Commands::Members { chat, json } => members::cmd_members(chat, json),
        Commands::NewMessages { privacy, progress, limit, json } => new_messages::cmd_new_messages(
            progress,
            privacy,
            limit,
            OutputOpts {
                json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            },
        ),
        Commands::Stats(args) => {
            let opts = OutputOpts {
                json: args.json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            };
            args.run(opts)
        }
        Commands::Favorites {
            limit,
            fav_type,
            query,
            json,
        } => favorites::cmd_favorites(limit, fav_type, query, json),
        Commands::Moments { action } => match action {
            MomentsAction::Notifications {
                limit,
                since,
                until,
                include_read,
                json,
            } => sns_notifications::cmd_sns_notifications(limit, since, until, include_read, json),
            MomentsAction::Feed {
                limit,
                since,
                until,
                user,
                json,
            } => sns_feed::cmd_sns_feed(limit, since, until, user, json),
            MomentsAction::Search {
                keyword,
                limit,
                since,
                until,
                user,
                json,
            } => sns_search::cmd_sns_search(keyword, limit, since, until, user, json),
        },
        Commands::Articles {
            limit,
            account,
            since,
            until,
            unread,
            json,
        } => biz_articles::cmd_biz_articles(limit, account, since, until, unread, json),
        Commands::Daemon { cmd } => daemon_cmd::cmd_daemon(cmd),
        Commands::Doctor { json, fix } => doctor::cmd_doctor(json, fix),
        Commands::Update { check, force, json } => update::cmd_update(check, force, json),
        Commands::Key { action } => match action {
            KeyAction::Extract { hook_seconds } => key_cmd::cmd_key_extract(hook_seconds),
            KeyAction::List { json, show_secrets } => key_cmd::cmd_key_list(json, show_secrets),
            KeyAction::Set { db, enc_key } => key_cmd::cmd_key_set(&db, &enc_key),
        },
        Commands::Timeline {
            args,
            count_by_chat,
            chats,
            limit,
            after,
            json,
        } => timeline::cmd_timeline(
            args,
            count_by_chat,
            chats,
            limit,
            after,
            OutputOpts {
                json,
                with_meta: base_with_meta,
                debug_source: base_debug_source,
            },
        ),
        Commands::Watch {
            progress,
            privacy,
            jsonl,
            interval,
            limit,
            json,
        } => watch::cmd_watch(
            progress,
            privacy,
            jsonl,
            interval,
            limit,
            OutputOpts {
                json,
                with_meta: false,
                debug_source: false,
            },
        ),
        Commands::Media { action } => match action {
            MediaAction::List {
                chat,
                kinds,
                limit,
                offset,
                since,
                until,
                json,
            } => attachments::cmd_attachments(
                chat,
                kinds,
                limit,
                offset,
                since,
                until,
                OutputOpts {
                    json,
                    with_meta: base_with_meta,
                    debug_source: base_debug_source,
                },
            ),
            MediaAction::Export {
                attachment_id,
                output,
                overwrite,
                json,
            } => extract::cmd_extract(attachment_id, output, overwrite, json),
            MediaAction::Voice {
                svr_id,
                chat,
                output,
            } => media::cmd_voice_export(svr_id, chat, output),
        },
    }
}

#[cfg(test)]
mod clap_msg_type_wiring_tests {
    use super::Cli;
    use clap::Parser;

    /// Keep CLI filters aligned with machine-readable type IDs.
    #[test]
    fn history_accepts_appmsg_card_revoke_and_digit_type() {
        for ty in [
            "appmsg", "card", "revoke", "49", "link", "file", "quote", "forward",
            "miniprogram", "text", "type_123",
        ] {
            let cli = Cli::try_parse_from(["welink", "history", "someone", "--type", ty])
                .unwrap_or_else(|e| panic!("--type {ty} must parse: {e}"));
            match cli.command {
                super::Commands::History { args, .. } => {
                    assert_eq!(args.selection.filters.msg_type, vec![ty.parse().unwrap()]);
                }
                _ => panic!("expected History for --type {ty}"),
            }
        }
    }

    #[test]
    fn search_and_timeline_accept_appmsg() {
        let s = Cli::try_parse_from(["welink", "search", "kw", "--type", "appmsg"])
            .expect("search --type appmsg");
        match s.command {
            super::Commands::Search { args, .. } => {
                assert_eq!(args.selection.filters.msg_type, vec!["appmsg".parse().unwrap()]);
            }
            _ => panic!("expected Search"),
        }
        let t = Cli::try_parse_from(["welink", "timeline", "--type", "57"]).expect("timeline --type 57");
        match t.command {
            super::Commands::Timeline { args, .. } => {
                assert_eq!(args.selection.filters.msg_type, vec!["57".parse().unwrap()]);
            }
            _ => panic!("expected Timeline"),
        }
    }

    #[test]
    fn clap_rejects_unknown_type_before_dispatch() {
        let err = match Cli::try_parse_from(["welink", "history", "x", "--type", "nope"]) {
            Ok(_) => panic!("unknown --type must fail at clap parse"),
            Err(e) => e,
        };
        let msg = err.to_string();
        assert!(
            msg.contains("未知消息类型") || msg.contains("nope"),
            "unexpected error: {msg}"
        );
    }

    #[test]
    fn update_flags_parse() {
        let cli = Cli::try_parse_from(["welink", "update"]).expect("update");
        match cli.command {
            super::Commands::Update { check, force, json } => {
                assert!(!check && !force && !json);
            }
            _ => panic!("expected Update"),
        }
        let cli = Cli::try_parse_from(["welink", "update", "--check", "--json"])
            .expect("update --check --json");
        match cli.command {
            super::Commands::Update { check, force, json } => {
                assert!(check && !force && json);
            }
            _ => panic!("expected Update"),
        }
        let cli = Cli::try_parse_from(["welink", "update", "--force"]).expect("update --force");
        assert!(matches!(
            cli.command,
            super::Commands::Update { force: true, .. }
        ));
    }
}
