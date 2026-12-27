use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::{Worker, append_log};
use acumen_contract::{ConversationKind, strip_private_prefix};
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

mod admin;
mod agent;
mod catalog;
mod directory;
mod dispatch;
mod group;
mod history;
mod jobs;
mod kv_schedule;
mod media;
mod network;
mod receipts_svc;
mod resources;
mod routes;
mod social;
mod system_update;
pub(crate) use admin::*;
pub(crate) use agent::*;
pub(crate) use catalog::*;
pub(crate) use directory::*;
pub(crate) use dispatch::*;
pub(crate) use group::*;
pub(crate) use history::*;
pub(crate) use jobs::*;
pub(crate) use kv_schedule::*;
pub(crate) use media::*;
pub(crate) use network::*;
pub(crate) use receipts_svc::*;
pub(crate) use resources::*;
pub(crate) use routes::*;
pub(crate) use social::*;
pub(crate) use system_update::*;

pub(crate) fn require_grant(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<Grant, ProtoError> {
    let token = params
        .get("token")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_token", "missing invocation token"))?;
    let grant = app
        .grant(token)
        .ok_or_else(|| ProtoError::new("stale_token", "invocation token expired or revoked"))?;
    if grant.feature != worker.feature
        || grant.worker_id != worker.worker_id
        || grant.generation != worker.generation
    {
        return Err(ProtoError::new(
            "stale_token",
            "token does not belong to this worker generation",
        ));
    }
    if worker.revoked.load(Ordering::Relaxed)
        || !app.supervisor.is_active(&worker.feature, worker.worker_id)
    {
        return Err(ProtoError::new(
            "stale_token",
            "worker generation is no longer active",
        ));
    }
    if !grant.login_id.is_empty()
        && grant.session_epoch > 0
        && let Some(conn) = app.satori.lookup_connection(&grant.login_id)
        && (conn.session_epoch > grant.session_epoch
            || (!grant.session_id.is_empty() && conn.session_id != grant.session_id))
    {
        return Err(ProtoError::new(
            "stale_session",
            "adapter session rotated; invocation grant from an old session rejected",
        ));
    }
    if let Some(job_id) = &grant.job_id {
        if crate::jobs::job_is_cancelled(app, job_id) {
            return Err(ProtoError::new(
                "job_cancelled",
                "background job was cancelled; stale result rejected",
            ));
        }
        if grant.deadline_at_ms > 0 && crate::util::now_ms() > grant.deadline_at_ms {
            return Err(ProtoError::new(
                "job_expired",
                "background job deadline passed; stale result rejected",
            ));
        }
        // 服务调用会把同一 job_id 传给提供方 worker：任务仍处于 running 即可，
        // 不能要求 job.feature 等于当前 worker.feature（那会把跨插件服务调用误判为过期）。
        let live = crate::jobs::get_job(app, job_id)
            .map(|job| job.get("status").and_then(Value::as_str) == Some("running"))
            .unwrap_or(false);
        if !live {
            return Err(ProtoError::new(
                "job_expired",
                "background job is no longer active",
            ));
        }
    }
    Ok(grant)
}

/// 任务授权下的长外部调用可被打断：取消标志或截止时间到达即中止等待。
async fn cancellable<F: std::future::Future>(
    app: &Arc<App>,
    grant: &Grant,
    fut: F,
) -> Result<F::Output, ProtoError> {
    let Some(job_id) = grant.job_id.clone() else {
        return Ok(fut.await);
    };
    tokio::pin!(fut);
    loop {
        if crate::jobs::job_is_cancelled(app, &job_id) {
            return Err(ProtoError::new("cancelled", "job cancelled"));
        }
        if grant.deadline_at_ms > 0 && crate::util::now_ms() > grant.deadline_at_ms {
            return Err(ProtoError::new("deadline", "job deadline exceeded"));
        }
        tokio::select! {
            out = &mut fut => return Ok(out),
            _ = tokio::time::sleep(Duration::from_millis(60)) => {}
        }
    }
}

pub(crate) fn require_perm(worker: &Arc<Worker>, perm: &str) -> Result<(), ProtoError> {
    if worker.manifest.requires_permission(perm) {
        Ok(())
    } else {
        Err(ProtoError::new(
            "permission_denied",
            format!("package did not declare permission {perm}"),
        ))
    }
}

pub async fn handle_plugin_request(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    method: &str,
    params: Value,
    _deadline_ms: u64,
) -> Result<Value, ProtoError> {
    match method {
        "send_message" => crate::receipts::send_message(app, worker, params).await,
        "send_file" => crate::receipts::send_file(app, worker, params).await,
        "upload_media" => upload_media(app, worker, params).await,
        "target.resolve" => target_resolve(app, worker, params),
        "message.send" => message_send(app, worker, params).await,
        "media.upload" => media_upload(app, worker, params).await,
        "fetch_media" => fetch_media(app, worker, params).await,
        "self_config_update" => self_config_update(app, worker, params).await,
        "message_get" => message_get(app, worker, params).await,
        "forward_read" => forward_read(app, worker, params).await,
        "recall_message" => recall_message(app, worker, params).await,
        "group_action" => group_action(app, worker, params).await,
        "history_query" => history_query(app, worker, params),
        "history_search" => history_search(app, worker, params).await,
        "kv_get" => kv_get(app, worker, params),
        "kv_set" => kv_set(app, worker, params),
        "kv_del" => kv_del(app, worker, params),
        "schedule_set" => schedule_set(app, worker, params),
        "schedule_cancel" => schedule_cancel(app, worker, params),
        "schedule_once" => schedule_once(app, worker, params),
        "http_get" => http_get(app, worker, params).await,
        "matcher_wait" => matcher_wait(app, worker, params).await,
        "matcher_submit" => matcher_submit(app, worker, params),
        "matcher_cancel" => matcher_cancel(app, worker, params),
        "receipt_get" => receipt_get(app, worker, params),
        "receipt_reconcile" => receipt_reconcile(app, worker, params).await,
        "http_request" => http_request(app, worker, params).await,
        "http_download" => http_download(app, worker, params).await,
        "service_call" => service_call(app, worker, params).await,
        "help_catalog" => help_catalog(app, worker, params),
        "features_list" => features_list(app, worker, params),
        "stats_query" => stats_query(app, worker, params),
        "member_get" => member_get(app, worker, params).await,
        "sticker_list" => sticker_list(app, worker, params),
        "sticker_import" => sticker_import(app, worker, params).await,
        "sticker_export" => sticker_export(app, worker, params).await,
        "sticker_stage" => sticker_stage(app, worker, params),
        "sticker_update" => sticker_update(app, worker, params),
        "sticker_auto_label" => sticker_auto_label(app, worker, params),
        "sticker_delete" => sticker_delete(app, worker, params),
        "member_list" => member_list(app, worker, params).await,
        "satori_logins" => satori_logins(app, worker, params),
        "platform_info" => platform_info(app, worker, params),
        "capabilities_get" => capabilities_get(app, worker, params),
        "avatar_url" => avatar_url(app, worker, params),
        "directory_query" => directory_query(app, worker, params).await,
        "activity_query" => activity_query(app, worker, params),
        "text_corpus" => text_corpus(app, worker, params),
        "notify" => notify(app, worker, params).await,
        "screenshot" => screenshot_html(app, worker, params).await,
        "resource_open" => resource_open(app, worker, params),
        "resource_read" => resource_read(app, worker, params),
        "resource_close" => resource_close(app, worker, params),
        "job_submit" => job_submit(app, worker, params),
        "job_get" => job_get(app, worker, params),
        "job_cancel" => job_cancel(app, worker, params),
        "job_cancel_op" => job_cancel_op(app, worker, params),
        "job_update" => job_update(app, worker, params),
        "log" => log_service(app, worker, params),
        "satori_api" => satori_api(app, worker, params).await,
        "command_proxy" => command_proxy(app, worker, params).await,
        "plugin_admin" => plugin_admin(app, worker, params).await,
        "db_query" => db_query(app, worker, params).await,
        "exec_command" => exec_command(app, worker, params).await,
        "system_update" => system_update_service(app, worker, params).await,
        other => Err(ProtoError::new(
            "unknown_method",
            format!("unknown service method {other}"),
        )),
    }
}
