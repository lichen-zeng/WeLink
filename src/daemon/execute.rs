//! IPC 和进程内执行共用的业务分发。服务生命周期请求只在 server 处理。
use super::{cache::DbCache, query, query::Names};
use crate::ipc::Request;
use anyhow::Result;
use serde_json::Value;
use std::sync::Arc;

pub(super) async fn execute(req: Request, db: &DbCache, names: Arc<Names>) -> Result<Value> {
    use Request::*;
    match req {
        Scan { query: scan } => query::selection::run(db, names, *scan).await,
        Sessions {
            limit,
            with_meta,
            debug_source,
        } => query::q_sessions(db, &names, limit, with_meta, debug_source).await,
        Contacts {
            query,
            chat_type,
            limit,
        } => query::q_contacts(&names, query.as_deref(), &chat_type, limit),
        Unread {
            limit,
            filter,
            with_meta,
            debug_source,
        } => query::q_unread(db, &names, limit, filter, with_meta, debug_source).await,
        Members { chat } => query::q_members(db, &names, &chat).await,
        NewMessages {
            baseline,
            state,
            limit,
            with_meta,
            debug_source,
        } => {
            query::q_new_messages(db, &names, state, limit, baseline, with_meta, debug_source).await
        }
        Favorites {
            limit,
            fav_type,
            query,
        } => query::q_favorites(db, limit, fav_type, query).await,
        SnsNotifications {
            limit,
            since,
            until,
            include_read,
        } => query::q_sns_notifications(db, &names, limit, since, until, include_read).await,
        SnsFeed {
            limit,
            since,
            until,
            user,
        } => query::q_sns_feed(db, &names, None, limit, since, until, user.as_deref()).await,
        SnsSearch {
            keyword,
            limit,
            since,
            until,
            user,
        } => {
            query::q_sns_feed(
                db,
                &names,
                Some(&keyword),
                limit,
                since,
                until,
                user.as_deref(),
            )
            .await
        }
        BizArticles {
            limit,
            account,
            since,
            until,
            unread,
        } => query::q_biz_articles(db, &names, limit, account, since, until, unread).await,
        Attachments {
            chat,
            kinds,
            limit,
            offset,
            since,
            until,
            with_meta,
            debug_source,
        } => {
            query::q_attachments(
                db,
                &names,
                &chat,
                kinds,
                limit,
                offset,
                since,
                until,
                with_meta,
                debug_source,
            )
            .await
        }
        Extract {
            attachment_id,
            output,
            overwrite,
        } => query::q_extract(db, &names, &attachment_id, &output, overwrite).await,
        Ping | ReloadConfig => anyhow::bail!("管理请求需要 daemon"),
    }
}
