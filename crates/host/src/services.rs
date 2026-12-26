use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::{Worker, append_log};
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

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
    deadline_ms: u64,
) -> Result<Value, ProtoError> {
    let result = match method {
        "send_message" => crate::receipts::send_message(app, worker, params).await,
        "send_file" => crate::receipts::send_file(app, worker, params).await,
        "upload_media" => upload_media(app, worker, params).await,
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
        other => Err(ProtoError::new(
            "unknown_method",
            format!("unknown service method {other}"),
        )),
    };
    result
}

fn sticker_gate(app: &Arc<App>, worker: &Arc<Worker>, params: &Value) -> Result<(), ProtoError> {
    require_perm(worker, "send_file")?;
    let _ = require_grant(app, worker, params)?;
    Ok(())
}

fn sticker_id(params: &Value) -> Result<u32, ProtoError> {
    let raw = params.get("id").and_then(|v| {
        v.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().trim_start_matches('#').parse::<u32>().ok())
        })
    });
    raw.ok_or_else(|| ProtoError::new("bad_params", "sticker id required"))
}

fn sticker_list(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    Ok(crate::social::list_json(&app.instance))
}

async fn sticker_import(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if rel.is_empty() {
        return Err(ProtoError::new("bad_params", "path required"));
    }
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    let _ = std::fs::create_dir_all(&plugin_data);
    let meta = crate::social::ImportMeta {
        label: params
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        source: params
            .get("source")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&worker.feature)
            .to_string(),
        group: params
            .get("group")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        from_user: params
            .get("from_user")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        replace_label: params
            .get("replace_label")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let max = params.get("max").and_then(Value::as_u64).unwrap_or(0) as usize;
    let (entry, duplicate) =
        crate::social::import_from_plugin_path(&app.instance, &plugin_data, rel, meta, max)
            .await
            .map_err(|e| {
                ProtoError::new(
                    match e {
                        crate::social::SocialError::Bad(_) => "bad_params",
                        crate::social::SocialError::NotFound(_) => "not_found",
                        crate::social::SocialError::Internal(_) => "io",
                    },
                    e.to_string(),
                )
            })?;
    Ok(json!({"ok": true, "duplicate": duplicate, "sticker": entry.public()}))
}

async fn sticker_export(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    let _ = std::fs::create_dir_all(&plugin_data);
    crate::social::export_to_plugin(&app.instance, id, &plugin_data).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })
}

fn sticker_stage(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    crate::social::stage_for_plugin(&app.instance, id, &plugin_data).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })
}

fn sticker_auto_label(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let label = params.get("label").and_then(Value::as_str).unwrap_or("");
    let digest = params.get("digest").and_then(Value::as_str).unwrap_or("");
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (entry, changed) = crate::social::apply_auto_label(&app.instance, id, digest, label, force)
        .map_err(|e| {
            ProtoError::new(
                match e {
                    crate::social::SocialError::Bad(_) => "bad_params",
                    crate::social::SocialError::NotFound(_) => "not_found",
                    crate::social::SocialError::Internal(_) => "io",
                },
                e.to_string(),
            )
        })?;
    Ok(json!({ "ok": true, "changed": changed, "sticker": entry.public() }))
}

fn sticker_update(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let label = params.get("label").and_then(Value::as_str).unwrap_or("");
    let entry = crate::social::update_label(&app.instance, id, label).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })?;
    Ok(json!({"ok": true, "sticker": entry.public()}))
}

fn sticker_delete(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    crate::social::delete(&app.instance, id).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })
}

async fn recall_message(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "recall_message")?;
    let grant = require_grant(app, worker, &params)?;
    let message_id = params
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if message_id.is_empty() {
        return Err(ProtoError::new("bad_params", "message_id required"));
    }
    let result = app.satori.call_api(&grant.login_id, "message.delete", json!({
        "message_id": message_id, "channel_id": grant.channel_id, "group_id": grant.group_id,
    })).await;
    match result {
        Ok(value) => {
            let detail =
                json!({"action": "recall", "message_id": message_id, "actor": grant.actor})
                    .to_string();
            let _ = app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    SqlVal::Int(crate::util::now_secs()),
                    SqlVal::Text(grant.actor.user_id.clone()),
                    SqlVal::Text("recall".into()),
                    SqlVal::Text(detail),
                ],
            );
            crate::eventlog::action(
                app,
                &grant,
                grant.group_id.as_deref().unwrap_or(""),
                "action.recall",
                "",
                "",
                json!({"message_id": message_id}),
            );
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

async fn group_action(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "group_action")?;
    let grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let group_id = params.get("group_id").and_then(Value::as_str).unwrap_or("");
    let allowed = grant.group_id.as_deref() == Some(group_id)
        || grant.allowed_targets.iter().any(|t| t == group_id)
        || worker.manifest.requires_permission("broadcast");
    if group_id.is_empty() || !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "action target is outside this invocation grant",
        ));
    }
    let user_id = params.get("user_id").and_then(Value::as_str).unwrap_or("");
    if user_id.is_empty() {
        return Err(ProtoError::new("bad_params", "user_id required"));
    }
    let op_id = params
        .get("op_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !op_id.is_empty() {
        let key = format!("action:{op_id}");
        if let Ok(rows) = app
            .db
            .query("SELECT value FROM meta WHERE key = ?", &[SqlVal::Text(key)])
        {
            if let Some(v) = rows
                .first()
                .and_then(|r| r.first())
                .map(|v| v.as_str().to_string())
            {
                return Ok(serde_json::from_str(&v)
                    .unwrap_or_else(|_| json!({"ok": true, "replayed": true})));
            }
        }
    }
    let (method, body, event_topic, event_meta) = match action {
        "kick" => {
            let permanent = params
                .get("permanent")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (
                "guild.member.kick",
                json!({"guild_id": group_id, "user_id": user_id, "permanent": permanent}),
                "action.kick",
                json!({"permanent": permanent}),
            )
        }
        "mute" => {
            let minutes = params
                .get("minutes")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .min(43200);
            (
                "guild.member.mute",
                json!({"guild_id": group_id, "user_id": user_id, "duration": minutes * 60 * 1000}),
                "action.mute",
                json!({"duration_ms": minutes * 60 * 1000}),
            )
        }
        other => {
            return Err(ProtoError::new(
                "bad_params",
                format!("unsupported group action {other}"),
            ));
        }
    };
    match app.satori.call_api(&grant.login_id, method, body).await {
        Ok(value) => {
            crate::eventlog::action(app, &grant, group_id, event_topic, user_id, "", event_meta);
            let detail = json!({"action": action, "group_id": group_id, "user_id": user_id, "actor": grant.actor, "result": value}).to_string();
            let _ = app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    SqlVal::Int(crate::util::now_secs()),
                    SqlVal::Text(grant.actor.user_id.clone()),
                    SqlVal::Text(action.to_string()),
                    SqlVal::Text(detail),
                ],
            );
            if !op_id.is_empty() {
                let saved = json!({"ok": true, "result": value}).to_string();
                let _ = app.db.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES(?, ?)",
                    &[SqlVal::Text(format!("action:{op_id}")), SqlVal::Text(saved)],
                );
            }
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

fn history_query(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 200);
    let desc = params
        .get("order")
        .and_then(Value::as_str)
        .is_some_and(|o| o.eq_ignore_ascii_case("desc"));
    let msg_id_filter = params
        .get("message_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut sql = String::from(
        "SELECT event_id, platform, login_id, channel_id, group_id, user_id, message_id, text, timestamp, received_at, self_id, payload FROM messages WHERE 1=1",
    );
    let mut args: Vec<SqlVal> = Vec::new();
    if let Some(group) = grant.group_id.as_deref().filter(|g| !g.is_empty()) {
        if let Some(req) = params.get("group_id").and_then(Value::as_str) {
            if req != group {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history query outside grant group",
                ));
            }
        }
        if let Some(req_ch) = params
            .get("channel_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if req_ch != group && req_ch != grant.channel_id {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history query outside grant channel",
                ));
            }
        }
        sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.to_string()));
    } else {
        let req_ch = params
            .get("channel_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(req) = req_ch {
            let grant_peer = crate::receipts::strip_private_prefix(&grant.channel_id);
            let req_peer = crate::receipts::strip_private_prefix(req);
            let same_conv = req == grant.channel_id
                || (!grant.channel_id.is_empty()
                    && req_peer == grant_peer
                    && !req.ends_with("@chatroom")
                    && !grant.channel_id.ends_with("@chatroom"));
            if !same_conv && !(grant.topic == "init" && grant.channel_id.is_empty()) {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history query outside grant channel",
                ));
            }
        }
        let effective_ch = req_ch.unwrap_or(&grant.channel_id);
        if !effective_ch.is_empty() {
            if effective_ch.starts_with("private:") {
                let bare = crate::receipts::strip_private_prefix(effective_ch);
                sql.push_str(" AND (channel_id = ? OR channel_id = ?)");
                args.push(SqlVal::Text(effective_ch.to_string()));
                args.push(SqlVal::Text(bare.to_string()));
            } else {
                sql.push_str(" AND channel_id = ?");
                args.push(SqlVal::Text(effective_ch.to_string()));
            }
        } else if msg_id_filter.is_none() {
            return Err(ProtoError::new(
                "bad_params",
                "history query needs channel context or message_id",
            ));
        }
    }
    if !grant.login_id.is_empty() {
        sql.push_str(" AND login_id = ?");
        args.push(SqlVal::Text(grant.login_id.clone()));
    }
    if let Some(mid) = &msg_id_filter {
        sql.push_str(" AND message_id = ?");
        args.push(SqlVal::Text(mid.clone()));
    }
    if let Some(user) = params
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        sql.push_str(" AND user_id = ?");
        args.push(SqlVal::Text(user.to_string()));
    }
    if let Some(since) = params.get("since").and_then(Value::as_i64) {
        sql.push_str(" AND timestamp >= ?");
        args.push(SqlVal::Int(since));
    }
    if let Some(before) = params.get("before").and_then(Value::as_i64) {
        sql.push_str(" AND timestamp < ?");
        args.push(SqlVal::Int(before));
    }
    sql.push_str(if desc {
        " ORDER BY timestamp DESC, id DESC LIMIT ?"
    } else {
        " ORDER BY timestamp ASC, id ASC LIMIT ?"
    });
    args.push(SqlVal::Int(limit as i64));
    let rows = app
        .db
        .query(&sql, &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let messages: Vec<Value> = rows.iter().map(|r| {
        let raw: Value = serde_json::from_str(r[11].as_str()).unwrap_or(Value::Null);
        let raw_content = raw.pointer("/message/content").and_then(Value::as_str)
            .or_else(|| raw.get("content").and_then(Value::as_str)).unwrap_or("");
        let text = r[7].as_str();
        let content = if raw_content.is_empty() { text } else { raw_content };
        let segments = if !content.is_empty() {
            crate::satori::parse_content(content).1
        } else {
            Value::Array(Vec::new())
        };
        json!({
            "event_id": r[0].as_str(), "platform": r[1].as_str(), "login_id": r[2].as_str(),
            "channel_id": r[3].as_str(), "group_id": r[4].as_str(), "user_id": r[5].as_str(),
            "message_id": r[6].as_str(), "text": text, "timestamp": r[8].as_i64(), "received_at": r[9].as_i64(),
            "self_id": r[10].as_str(), "content": content, "segments": segments,
        })
    }).collect();
    Ok(json!({"messages": messages}))
}

/// 长期记忆全文检索（插件服务）：权限 history_read；作用域强制绑定授权——群聊只能搜本群，
/// 私聊只能搜本对话，并绑定调用账号 login_id；无范围的 init 授权才允许全局检索。
async fn history_search(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let mut sp = crate::search::SearchParams::from_value(&params);
    if let Some(group) = grant.group_id.as_deref().filter(|g| !g.is_empty()) {
        if let Some(req) = sp.group_id.as_deref().filter(|g| !g.is_empty()) {
            if req != group {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history search outside grant group",
                ));
            }
        }
        if let Some(req_ch) = sp.channel_id.as_deref().filter(|s| !s.is_empty()) {
            if req_ch != group && req_ch != grant.channel_id {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history search outside grant channel",
                ));
            }
        }
        sp.group_id = Some(group.to_string());
        sp.channel_id = None;
    } else {
        let req_ch = sp.channel_id.clone().filter(|s| !s.is_empty());
        if let Some(req) = &req_ch {
            let grant_peer = crate::receipts::strip_private_prefix(&grant.channel_id);
            let req_peer = crate::receipts::strip_private_prefix(req);
            let same_conv = req == &grant.channel_id
                || (!grant.channel_id.is_empty()
                    && req_peer == grant_peer
                    && !req.ends_with("@chatroom")
                    && !grant.channel_id.ends_with("@chatroom"));
            if !same_conv && !(grant.topic == "init" && grant.channel_id.is_empty()) {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history search outside grant channel",
                ));
            }
        }
        if grant.channel_id.is_empty() {
            if grant.topic != "init" {
                return Err(ProtoError::new(
                    "bad_params",
                    "history search needs channel context",
                ));
            }
            sp.channel_id = req_ch;
        } else {
            let mut chans = vec![grant.channel_id.clone()];
            if grant.channel_id.starts_with("private:") {
                let bare = crate::receipts::strip_private_prefix(&grant.channel_id).to_string();
                if !bare.is_empty() && bare != grant.channel_id {
                    chans.push(bare);
                }
            }
            sp.channel_ids = chans;
            sp.channel_id = None;
        }
    }
    if !grant.login_id.is_empty() {
        if let Some(req) = sp.login_id.as_deref().filter(|s| !s.is_empty()) {
            if req != grant.login_id {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "history search outside grant login",
                ));
            }
        }
        sp.login_id = Some(grant.login_id.clone());
    }
    sp.limit = sp.limit.clamp(1, 50);
    sp.offset = sp.offset.min(300);
    let index = app.search.clone();
    let out = tokio::task::spawn_blocking(move || index.search(&sp))
        .await
        .map_err(|e| ProtoError::new("search_failed", format!("search task failed: {e}")))?
        .map_err(|e| ProtoError::new("bad_params", e))?;
    Ok(out)
}

fn kv_get(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    let rows = app
        .db
        .query(
            "SELECT value FROM kv WHERE feature = ? AND key = ?",
            &[
                SqlVal::Text(worker.feature.clone()),
                SqlVal::Text(key.to_string()),
            ],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    let value = rows
        .first()
        .and_then(|r| r.first())
        .map(|v| serde_json::from_str::<Value>(v.as_str()).unwrap_or(Value::Null))
        .unwrap_or(Value::Null);
    Ok(json!({"value": value}))
}

fn kv_set(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    if key.len() > 200 {
        return Err(ProtoError::new("bad_params", "key too long"));
    }
    let value = params.get("value").cloned().unwrap_or(Value::Null);
    let encoded =
        serde_json::to_string(&value).map_err(|e| ProtoError::new("bad_params", e.to_string()))?;
    if encoded.len() > 512 * 1024 {
        return Err(ProtoError::new("bad_params", "value too large"));
    }
    app.db.execute(
        "INSERT INTO kv(feature, plugin_id, key, value, updated_at) VALUES(?,?,?,?,?) ON CONFLICT(feature, key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        &[SqlVal::Text(worker.feature.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(key.to_string()), SqlVal::Text(encoded), SqlVal::Int(crate::util::now_secs())],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

fn kv_del(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    app.db
        .execute(
            "DELETE FROM kv WHERE feature = ? AND key = ?",
            &[
                SqlVal::Text(worker.feature.clone()),
                SqlVal::Text(key.to_string()),
            ],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

fn schedule_set(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .ok_or_else(|| ProtoError::new("bad_params", "schedule id required"))?;
    let every = params
        .get("every_seconds")
        .and_then(Value::as_u64)
        .ok_or_else(|| ProtoError::new("bad_params", "every_seconds required"))?;
    if every < 5 {
        return Err(ProtoError::new("bad_params", "every_seconds must be >= 5"));
    }
    if params
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .is_none()
        && grant.channel_id.is_empty()
    {
        return Err(ProtoError::new(
            "bad_params",
            "channel_id required for schedule",
        ));
    }
    let requested_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_adapter = params
        .get("adapter")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // 调度任务必须绑定明确的发送账号/平台；事件上下文的定时任务沿用当前登录。
    let (task_login, task_platform, task_adapter, task_self) =
        match (requested_login, requested_platform) {
            (Some(login), platform) => {
                let conn = app.satori.lookup_connection(&login).ok_or_else(|| {
                    ProtoError::new("not_connected", format!("login {login} is not connected"))
                })?;
                if let Some(platform) = platform.as_deref().filter(|p| *p != conn.platform) {
                    return Err(ProtoError::new(
                        "bad_params",
                        format!(
                            "login {login} belongs to platform {}, not {platform}",
                            conn.platform
                        ),
                    ));
                }
                if let Some(adapter) = requested_adapter.as_deref().filter(|a| *a != conn.adapter) {
                    return Err(ProtoError::new(
                        "bad_params",
                        format!("login {login} uses adapter {}, not {adapter}", conn.adapter),
                    ));
                }
                if !grant.login_id.is_empty()
                    && login != grant.login_id
                    && !worker.manifest.requires_permission("broadcast")
                {
                    return Err(ProtoError::new(
                        "cross_scope_denied",
                        "schedule login outside grant",
                    ));
                }
                (
                    login,
                    conn.platform.clone(),
                    conn.adapter.clone(),
                    conn.self_id.clone(),
                )
            }
            (None, Some(platform)) => {
                if !grant.login_id.is_empty()
                    && grant.platform != platform
                    && !worker.manifest.requires_permission("broadcast")
                {
                    return Err(ProtoError::new(
                        "cross_scope_denied",
                        "schedule platform outside grant",
                    ));
                }
                if platform.len() > 64
                    || !platform
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return Err(ProtoError::new("bad_params", "invalid target platform"));
                }
                let adapter = requested_adapter.unwrap_or_default();
                // 已知平台时若只有一个同平台账号，可顺便绑定 login_id；未连接或尚未启动时只保存 platform。
                let live: Vec<String> = app
                    .satori
                    .connections
                    .read()
                    .unwrap()
                    .values()
                    .filter(|c| {
                        c.platform == platform && (adapter.is_empty() || c.adapter == adapter)
                    })
                    .map(|c| c.login_id.clone())
                    .collect();
                let (login_id, self_id) = match live.as_slice() {
                    [one] => match app.satori.lookup_connection(one) {
                        Some(conn) => (one.clone(), conn.self_id.clone()),
                        None => (one.clone(), String::new()),
                    },
                    _ => (String::new(), String::new()),
                };
                (login_id, platform, adapter, self_id)
            }
            (None, None) => {
                if grant.login_id.is_empty() && grant.platform.is_empty() {
                    return Err(ProtoError::new(
                        "target_platform_required",
                        "schedule requires explicit platform or login_id in background context",
                    ));
                }
                (
                    grant.login_id.clone(),
                    grant.platform.clone(),
                    grant.adapter.clone(),
                    grant.self_id.clone(),
                )
            }
        };
    let mut target_grant = grant.clone();
    target_grant.platform = task_platform.clone();
    target_grant.adapter = task_adapter.clone();
    if !task_login.is_empty() {
        target_grant.login_id = task_login.clone();
    }
    if task_platform != grant.platform {
        target_grant.channel_id = String::new();
    }
    let target = crate::receipts::resolve_target(worker, &target_grant, &params)?;
    if target.channel.is_empty() {
        return Err(ProtoError::new(
            "bad_params",
            "channel_id required for schedule",
        ));
    }
    let channel = target.channel.clone();
    let group_id = target.group_id.clone();
    let mut payload = params.get("payload").cloned().unwrap_or_else(|| json!({}));
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("__group_id".into(), json!(group_id));
        obj.insert("__platform".into(), json!(task_platform));
        obj.insert("__adapter".into(), json!(task_adapter));
        obj.insert("__self_id".into(), json!(task_self));
    }
    let payload_text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    let full_id = format!("{}:{}", worker.feature, id);
    let next_run = crate::util::now_secs() + every as i64;
    let now = crate::util::now_secs();
    app.db.execute(
        "INSERT INTO tasks(id, plugin_id, feature, generation, login_id, platform, adapter, channel_id, payload, every_seconds, next_run, active, created_at, updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,1,?,?) ON CONFLICT(id) DO UPDATE SET generation=excluded.generation, login_id=excluded.login_id, platform=excluded.platform, adapter=excluded.adapter, channel_id=excluded.channel_id, payload=excluded.payload, every_seconds=excluded.every_seconds, next_run=excluded.next_run, active=1, updated_at=excluded.updated_at",
        &[SqlVal::Text(full_id.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(worker.feature.clone()), SqlVal::Int(worker.generation as i64), SqlVal::Text(task_login), SqlVal::Text(task_platform), SqlVal::Text(task_adapter), SqlVal::Text(channel), SqlVal::Text(payload_text), SqlVal::Int(every as i64), SqlVal::Int(next_run), SqlVal::Int(now), SqlVal::Int(now)],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"id": id, "next_run": next_run}))
}

fn schedule_once(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .ok_or_else(|| ProtoError::new("bad_params", "timer id required"))?
        .to_string();
    let delay_ms = params
        .get("delay_ms")
        .and_then(Value::as_u64)
        .filter(|v| (1..=60_000).contains(v))
        .ok_or_else(|| ProtoError::new("bad_params", "delay_ms must be 1..=60000"))?;
    let payload = params.get("payload").cloned().unwrap_or_else(|| json!({}));
    let target = crate::receipts::resolve_target(worker, &grant, &params)?;
    let channel = target.channel.clone();
    let group_id = target.group_id.clone();
    let feature = worker.feature.clone();
    let stamp = crate::util::now_ms() as i64;
    let event_id = format!("timer:{feature}:{id}:{stamp}");
    let event = crate::event::InboundEvent {
        topic: "timer.fired".into(),
        event_id,
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(),
        channel_id: channel,
        group_id,
        user_id: grant.actor.user_id.clone(),
        message_id: format!("timer:{id}"),
        text: String::new(),
        reply_to: None,
        segments: Value::Null,
        raw: payload,
        timestamp: crate::util::now_secs(),
        received_at: crate::util::now_ms(),
        is_self: false,
        actor: Some(grant.actor.clone()),
        call_chain: Vec::new(),
        skip_features: Vec::new(),
    };
    let app2 = app.clone();
    let task_id = id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        if app2.shutdown.load(Ordering::Relaxed) {
            return;
        }
        if let Err(error) = app2
            .invoke_feature(
                &feature,
                "pipeline",
                &event,
                None,
                crate::pipeline::event_timeout_ms(),
            )
            .await
        {
            app2.log_line(&format!("timer {task_id} for {feature} failed: {error}"));
        }
    });
    Ok(json!({"ok": true, "id": id, "fire_at_ms": stamp + delay_ms as i64}))
}

fn schedule_cancel(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "schedule id required"))?;
    let full_id = format!("{}:{}", worker.feature, id);
    app.db
        .execute(
            "DELETE FROM tasks WHERE id = ? AND feature = ?",
            &[SqlVal::Text(full_id), SqlVal::Text(worker.feature.clone())],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

fn blocked_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
        }
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_multicast()
        }
    }
}

async fn validate_url(raw: &str) -> Result<url::Url, ProtoError> {
    let url =
        url::Url::parse(raw).map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProtoError::new("bad_params", "only http/https allowed"));
    }
    if crate::util::env_var("ACUMEN_ALLOW_PRIVATE_HTTP")
        .ok()
        .as_deref()
        == Some("1")
    {
        return Ok(url);
    }
    let host = url.host_str().unwrap_or("").to_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(ProtoError::new("network_denied", "local host is blocked"));
    }
    if let Ok(ip) = host
        .trim_matches(|c| c == '[' || c == ']')
        .parse::<std::net::IpAddr>()
    {
        if blocked_ip(ip) {
            return Err(ProtoError::new(
                "network_denied",
                "private address is blocked",
            ));
        }
        return Ok(url);
    }
    let port = url.port_or_known_default().unwrap_or(80);
    match tokio::net::lookup_host((host.as_str(), port)).await {
        Ok(addrs) => {
            let mut any = false;
            for addr in addrs {
                any = true;
                if blocked_ip(addr.ip()) {
                    return Err(ProtoError::new(
                        "network_denied",
                        "host resolves to a private address",
                    ));
                }
            }
            if !any {
                return Err(ProtoError::retryable("dns", "host resolved to no address"));
            }
        }
        Err(error) => {
            return Err(ProtoError::retryable(
                "dns",
                format!("resolve {host}: {error}"),
            ));
        }
    }
    Ok(url)
}

fn header_map(response: &reqwest::Response) -> Value {
    let mut map = serde_json::Map::new();
    for (name, value) in response.headers() {
        if let Ok(text) = value.to_str() {
            let key = name.as_str().to_ascii_lowercase();
            // 重复的同名头（尤其 set-cookie）不能互相覆盖：按出现顺序用换行拼在一起。
            match map.get_mut(&key) {
                Some(Value::String(existing)) => {
                    existing.push('\n');
                    existing.push_str(text);
                }
                _ => {
                    map.insert(key, json!(text));
                }
            }
        }
    }
    Value::Object(map)
}

fn check_url(raw: &str) -> Result<url::Url, ProtoError> {
    let url =
        url::Url::parse(raw).map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProtoError::new("bad_params", "only http/https allowed"));
    }
    let host = url.host_str().unwrap_or("").to_lowercase();
    if crate::util::env_var("ACUMEN_ALLOW_PRIVATE_HTTP")
        .ok()
        .as_deref()
        == Some("1")
    {
        return Ok(url);
    }
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(ProtoError::new("network_denied", "local host is blocked"));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        let blocked = match ip {
            std::net::IpAddr::V4(v4) => {
                v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified()
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        };
        if blocked {
            return Err(ProtoError::new(
                "network_denied",
                "private address is blocked",
            ));
        }
    }
    Ok(url)
}

fn allowed_method(raw: &str) -> Result<reqwest::Method, ProtoError> {
    match raw.to_ascii_uppercase().as_str() {
        "GET" => Ok(reqwest::Method::GET),
        "POST" => Ok(reqwest::Method::POST),
        "PUT" => Ok(reqwest::Method::PUT),
        "PATCH" => Ok(reqwest::Method::PATCH),
        "DELETE" => Ok(reqwest::Method::DELETE),
        "HEAD" => Ok(reqwest::Method::HEAD),
        other => Err(ProtoError::new(
            "bad_params",
            format!("unsupported http method {other}"),
        )),
    }
}

fn apply_headers(mut req: reqwest::RequestBuilder, params: &Value) -> reqwest::RequestBuilder {
    if let Some(headers) = params.get("headers").and_then(Value::as_object) {
        for (key, value) in headers {
            if let Some(value) = value.as_str() {
                req = req.header(key.as_str(), value);
            }
        }
    }
    req
}

async fn http_request(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let grant = require_grant(app, worker, &params)?;
    let raw_url = params
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let url = validate_url(raw_url).await?;
    let method = allowed_method(
        params
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET"),
    )?;
    let response_file = params
        .get("response_file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let response_cap: u64 = if response_file.is_some() {
        64 * 1024 * 1024
    } else {
        16 * 1024 * 1024
    };
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(512 * 1024)
        .clamp(1, response_cap) as usize;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(20_000)
        .clamp(500, 600_000);
    let client = crate::http::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?;
    let mut req = client.request(method, url.clone());
    req = apply_headers(req, &params);
    // 大请求体不走 JSON/帧传输：插件先把原始字节写到自己的数据目录，这里按安全相对路径读取后直接作为 HTTP body 发出。
    // 这样突破 1 MiB 协议帧与 2 MiB 字符串 body 限制，DeepSeek 图片搜索等 48 MiB 级请求也能稳定提交。
    if let Some(body) = params.get("body").and_then(Value::as_str) {
        if body.len() > 2 * 1024 * 1024 {
            return Err(ProtoError::new("bad_params", "request body exceeds 2 MiB"));
        }
        req = req.body(body.to_string());
    } else if let Some(body_b64) = params.get("body_base64").and_then(Value::as_str) {
        use base64::Engine as _;
        if body_b64.len() > 24 * 1024 * 1024 {
            return Err(ProtoError::new(
                "bad_params",
                "base64 request body exceeds 24 MiB",
            ));
        }
        let raw = base64::engine::general_purpose::STANDARD
            .decode(body_b64)
            .map_err(|e| ProtoError::new("bad_params", format!("invalid body_base64: {e}")))?;
        if raw.len() > 16 * 1024 * 1024 {
            return Err(ProtoError::new("bad_params", "request body exceeds 16 MiB"));
        }
        req = req.body(raw);
    } else if let Some(rel) = params
        .get("body_file")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let (base_canon, full) = plugin_data_file_path(app, worker, rel)?;
        let canon = full
            .canonicalize()
            .map_err(|e| ProtoError::new("not_found", format!("body_file not found: {e}")))?;
        if !canon.starts_with(&base_canon) {
            return Err(ProtoError::new(
                "bad_params",
                "body_file escapes plugin data directory",
            ));
        }
        let meta = std::fs::metadata(&canon)
            .map_err(|e| ProtoError::new("io", format!("stat body_file: {e}")))?;
        if !meta.is_file() {
            return Err(ProtoError::new(
                "bad_params",
                "body_file is not a regular file",
            ));
        }
        if meta.len() > 48 * 1024 * 1024 {
            return Err(ProtoError::new("too_large", "request body exceeds 48 MiB"));
        }
        let raw = std::fs::read(&canon)
            .map_err(|e| ProtoError::new("io", format!("read body_file: {e}")))?;
        req = req.body(raw);
    }
    let response = cancellable(app, &grant, req.send())
        .await?
        .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
    let status = response.status().as_u16();
    let headers = header_map(&response);
    if let Some(len) = response.content_length() {
        if len > (max_bytes as u64) * 4 + 65536 {
            return Err(ProtoError::new(
                "too_large",
                format!("response is {len} bytes"),
            ));
        }
    }
    let bytes = cancellable(app, &grant, response.bytes())
        .await?
        .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
    let truncated = bytes.len() > max_bytes;
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let body = if response_file.is_some() {
        // 落盘时只回传一小段预览（错误响应的 message 也能带回去），避免响应体把协议帧撑爆。
        String::from_utf8_lossy(&slice[..slice.len().min(16 * 1024)])
            .chars()
            .take(4000)
            .collect()
    } else {
        String::from_utf8_lossy(slice).to_string()
    };
    let mut result = json!({"status": status, "headers": headers, "body": body, "truncated": truncated, "url": url.as_str()});
    if let Some(rel) = response_file {
        let (base_canon, dest) = plugin_data_file_path(app, worker, rel)?;
        crate::util::atomic_write(&dest, slice, 0o600)
            .map_err(|e| ProtoError::new("io", format!("write response_file: {e}")))?;
        let canon = dest
            .canonicalize()
            .map_err(|e| ProtoError::new("io", format!("canonicalize response_file: {e}")))?;
        if !canon.starts_with(&base_canon) {
            let _ = std::fs::remove_file(&dest);
            return Err(ProtoError::new(
                "bad_params",
                "response_file escapes plugin data directory",
            ));
        }
        result["saved"] = json!(true);
        result["path"] = json!(rel);
        result["size"] = json!(slice.len());
        result["sha256"] = json!(crate::util::sha256_hex(slice));
    } else if params
        .get("response_base64")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        use base64::Engine as _;
        result["body_base64"] = json!(base64::engine::general_purpose::STANDARD.encode(slice));
    }
    Ok(result)
}

async fn http_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let mut req = params.clone();
    if let Some(obj) = req.as_object_mut() {
        obj.insert("method".into(), json!("GET"));
    }
    let result = http_request(app, worker, req).await?;
    Ok(json!({
        "status": result.get("status").cloned().unwrap_or(json!(0)),
        "body": result.get("body").cloned().unwrap_or(json!("")),
        "truncated": result.get("truncated").cloned().unwrap_or(json!(false)),
        "url": result.get("url").cloned().unwrap_or(json!("")),
        "headers": result.get("headers").cloned().unwrap_or(json!({}))
    }))
}

/// 插件更新自身配置（只能改 worker.feature 对应的那一节），走宿主统一的校验、备份、热加载链路。
/// 这样聊天指令、专用面板与 WebUI 改的是同一份 config.toml，不再用 KV 覆盖配置造成“改了不生效”。
async fn self_config_update(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let patch = params.get("config").cloned().unwrap_or(Value::Null);
    if !patch.is_object() {
        return Err(ProtoError::new(
            "bad_params",
            "config patch must be an object",
        ));
    }
    let patch_text = patch.to_string();
    let report = app
        .update_plugin_config(&worker.feature, patch)
        .await
        .map_err(|e| ProtoError::new("config_failed", e))?;
    if !report.ok {
        let errs: Vec<String> = report
            .errors
            .iter()
            .map(|e| format!("{}: {}", e.key, e.message))
            .collect();
        return Err(ProtoError::new(
            "bad_config",
            format!("配置校验未通过：{}", errs.join("；")),
        ));
    }
    let detail = json!({"feature": worker.feature, "changed": report.changed_fields, "patch": crate::configapi::redact_toml_text(&patch_text.chars().take(600).collect::<String>())});
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            SqlVal::Int(crate::util::now_secs()),
            SqlVal::Text(format!("plugin:{}", worker.feature)),
            SqlVal::Text("plugin.self_config".into()),
            SqlVal::Text(detail.to_string()),
        ],
    );
    Ok(json!({"ok": true, "config": report.config, "changed_fields": report.changed_fields}))
}

fn plugin_data_file_path(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    rel: &str,
) -> Result<(std::path::PathBuf, std::path::PathBuf), ProtoError> {
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe file path"));
    }
    let base = app.instance.plugin_data_dir(&worker.feature);
    std::fs::create_dir_all(&base)
        .map_err(|e| ProtoError::new("io", format!("create data dir: {e}")))?;
    let canonical_base = base
        .canonicalize()
        .map_err(|e| ProtoError::new("io", format!("canonicalize data dir: {e}")))?;
    let full = base.join(rel);
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ProtoError::new("io", format!("create parent dir: {e}")))?;
    }
    Ok((canonical_base, full))
}

/// 把插件目录内的本地文件上传到 Satori，换回可直接放进 XML（含合并转发节点）的 internal: 资源链接。
async fn upload_media(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "send_file")?;
    let grant = require_grant(app, worker, &params)?;
    let grant = crate::receipts::effective_grant(app, worker, &grant, &params)?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    let (base_canon, full) = plugin_data_file_path(app, worker, rel)?;
    let canonical = full
        .canonicalize()
        .map_err(|e| ProtoError::new("not_found", format!("file not found: {e}")))?;
    if !canonical.starts_with(&base_canon) {
        return Err(ProtoError::new(
            "bad_params",
            "file path escapes plugin data directory",
        ));
    }
    let bytes =
        std::fs::read(&canonical).map_err(|e| ProtoError::new("io", format!("read file: {e}")))?;
    if bytes.is_empty() || bytes.len() > 64 * 1024 * 1024 {
        return Err(ProtoError::new(
            "too_large",
            "upload_media requires 1 byte..=64 MiB file",
        ));
    }
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "media.bin".into());
    let mime = params
        .get("mime")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("application/octet-stream");
    let url = app
        .satori
        .upload_file(&grant.login_id, &name, mime, bytes)
        .await
        .map_err(|e| {
            ProtoError::new(
                "action_failed",
                format!("upload.create failed: {}", e.message),
            )
        })?;
    Ok(json!({"ok": true, "url": url}))
}

/// 下载图片/语音等媒体到插件数据目录：支持 internal: 资源链接、Satori 端点 URL、公网 http(s)、file:// 与 base64:/data:。
/// 对 internal: 和本实例 Satori 端点直接内网取回（不受 SSRF 公网限制），其余 http(s) 仍走 validate_url SSRF 校验。
async fn fetch_media(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let grant = require_grant(app, worker, &params)?;
    let grant = crate::receipts::effective_grant(app, worker, &grant, &params).unwrap_or(grant);
    let raw_url = params
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(16 * 1024 * 1024)
        .clamp(1024, 64 * 1024 * 1024) as usize;
    let (base_canon, dest) = plugin_data_file_path(app, worker, rel)?;

    let mut bytes: Option<Vec<u8>> = None;
    if let Some(b64) = raw_url.strip_prefix("base64://") {
        use base64::Engine;
        let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
        if clean.len() > max_bytes.saturating_mul(2) {
            return Err(ProtoError::new("too_large", "base64 media too large"));
        }
        bytes = base64::engine::general_purpose::STANDARD.decode(clean).ok();
    } else if let Some(rest) = raw_url.strip_prefix("data:") {
        if let Some((_, payload)) = rest.split_once(";base64,") {
            use base64::Engine;
            if payload.len() > max_bytes.saturating_mul(2) {
                return Err(ProtoError::new("too_large", "data uri too large"));
            }
            bytes = base64::engine::general_purpose::STANDARD
                .decode(payload)
                .ok();
        }
    } else if raw_url.starts_with("internal:") {
        // internal:<platform>/<selfId>/<path>
        let tail = raw_url.trim_start_matches("internal:");
        let mut it = tail.splitn(3, '/');
        let (plat, sid, sub) = (
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
            it.next().unwrap_or(""),
        );
        if plat.is_empty() || sid.is_empty() || !sub.starts_with("_tmp/") || sub.contains("..") {
            return Err(ProtoError::new(
                "bad_params",
                "malformed internal media url",
            ));
        }
        let conn = app
            .satori
            .lookup_connection(&grant.login_id)
            .ok_or_else(|| ProtoError::new("not_connected", "login not connected"))?;
        let url = format!(
            "{}/v1/internal/{}/{}/{}",
            conn.endpoint.trim_end_matches('/'),
            plat,
            sid,
            sub
        );
        bytes = Some(fetch_media_http(app, &conn, &url, max_bytes, true).await?);
    } else if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
        let parsed = url::Url::parse(raw_url)
            .map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
        let is_satori_endpoint = app.satori.connections.read().unwrap().values().any(|c| {
            url::Url::parse(&c.endpoint).ok().is_some_and(|base| {
                base.host_str() == parsed.host_str()
                    && base.port_or_known_default().unwrap_or(80)
                        == parsed.port_or_known_default().unwrap_or(80)
            })
        });
        if is_satori_endpoint {
            let conn = app
                .satori
                .lookup_connection(&grant.login_id)
                .ok_or_else(|| ProtoError::new("not_connected", "login not connected"))?;
            bytes = Some(fetch_media_http(app, &conn, raw_url, max_bytes, true).await?);
        } else {
            let _ = validate_url(raw_url).await?;
            bytes = Some(
                fetch_media_http(
                    app,
                    &app.satori.lookup_connection(&grant.login_id).unwrap(),
                    raw_url,
                    max_bytes,
                    false,
                )
                .await?,
            );
        }
    } else {
        return Err(ProtoError::new(
            "bad_params",
            "unsupported media url scheme (use internal:, http(s), base64:// or data:)",
        ));
    };

    let bytes = bytes
        .filter(|b| !b.is_empty())
        .ok_or_else(|| ProtoError::new("io", "media download returned empty bytes"))?;
    if bytes.len() > max_bytes {
        return Err(ProtoError::new(
            "too_large",
            format!("media {} bytes exceeds limit {}", bytes.len(), max_bytes),
        ));
    }
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, &bytes).map_err(|e| ProtoError::new("io", format!("write media: {e}")))?;
    std::fs::rename(&tmp, &dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        ProtoError::new("io", format!("rename media: {e}"))
    })?;
    let canon = dest
        .canonicalize()
        .map_err(|e| ProtoError::new("io", e.to_string()))?;
    if !canon.starts_with(&base_canon) {
        let _ = std::fs::remove_file(&dest);
        return Err(ProtoError::new("bad_params", "media path escapes data dir"));
    }
    Ok(json!({"ok": true, "path": rel, "size": bytes.len()}))
}

async fn fetch_media_http(
    app: &Arc<App>,
    conn: &crate::satori::Connection,
    raw_url: &str,
    max_bytes: usize,
    trusted_local: bool,
) -> Result<Vec<u8>, ProtoError> {
    let _ = app;
    let mut req = crate::http::builder()
        .timeout(Duration::from_secs(25))
        .redirect(if trusted_local {
            reqwest::redirect::Policy::limited(4)
        } else {
            reqwest::redirect::Policy::none()
        })
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?
        .get(raw_url)
        .header("Satori-Platform", &conn.platform)
        .header("Satori-User-ID", &conn.self_id);
    if !conn.token.is_empty() {
        req = req.bearer_auth(&conn.token);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| ProtoError::new("http", format!("media fetch failed: {e}")))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(ProtoError::new(
            "http",
            format!("media fetch HTTP {}", status.as_u16()),
        ));
    }
    if resp.content_length().is_some_and(|l| l > max_bytes as u64) {
        return Err(ProtoError::new(
            "too_large",
            "media content-length exceeds limit",
        ));
    }
    let data = resp
        .bytes()
        .await
        .map_err(|e| ProtoError::new("http", format!("media read failed: {e}")))?;
    if data.len() > max_bytes {
        return Err(ProtoError::new("too_large", "media body exceeds limit"));
    }
    Ok(data.to_vec())
}

async fn http_download(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let grant = require_grant(app, worker, &params)?;
    let raw_url = params
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let url = validate_url(raw_url).await?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe download path"));
    }
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(8 * 1024 * 1024)
        .clamp(1, 64 * 1024 * 1024) as usize;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(120_000)
        .clamp(1000, 600_000);
    let client = crate::http::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| ProtoError::new("http", e.to_string()))?;
    let method = allowed_method(
        params
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or("GET"),
    )?;
    let body = params
        .get("body")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(body) = &body {
        if body.len() > 2 * 1024 * 1024 {
            return Err(ProtoError::new("bad_params", "request body exceeds 2 MiB"));
        }
    }
    let mut current = url.clone();
    for _ in 0..6 {
        let mut req = apply_headers(client.request(method.clone(), current.clone()), &params);
        if let Some(body) = &body {
            req = req.body(body.clone());
        }
        let response = cancellable(app, &grant, req.send())
            .await?
            .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
        let status = response.status().as_u16();
        let headers = header_map(&response);
        if (300..400).contains(&status) {
            let location = headers
                .get("location")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if location.is_empty() {
                return Ok(
                    json!({"status": status, "headers": headers, "saved": false, "url": current.as_str()}),
                );
            }
            let next = current
                .join(location)
                .or_else(|_| url::Url::parse(location))
                .map_err(|e| ProtoError::new("http", format!("bad redirect: {e}")))?;
            current = validate_url(next.as_str()).await?;
            continue;
        }
        if !(200..300).contains(&status) {
            return Ok(
                json!({"status": status, "headers": headers, "saved": false, "url": current.as_str()}),
            );
        }
        if let Some(len) = response.content_length() {
            if len > max_bytes as u64 {
                return Err(ProtoError::new(
                    "too_large",
                    format!("download is {len} bytes, limit {max_bytes}"),
                ));
            }
        }
        let bytes = cancellable(app, &grant, response.bytes())
            .await?
            .map_err(|e| ProtoError::retryable("http", e.to_string()))?;
        if bytes.len() > max_bytes {
            return Err(ProtoError::new(
                "too_large",
                format!("download is {} bytes, limit {max_bytes}", bytes.len()),
            ));
        }
        let dest = app.instance.plugin_data_dir(&worker.feature).join(rel);
        crate::util::atomic_write(&dest, &bytes, 0o600)
            .map_err(|e| ProtoError::new("io", format!("write download: {e}")))?;
        return Ok(json!({
            "status": status, "headers": headers, "saved": true, "path": rel,
            "size": bytes.len(), "sha256": crate::util::sha256_hex(&bytes), "url": current.as_str()
        }));
    }
    Err(ProtoError::new("http", "too many redirects"))
}

async fn matcher_wait(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let grant = require_grant(app, worker, &params)?;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(30_000);
    app.matcher
        .wait_for(worker, &grant, &params, timeout_ms)
        .await
}

async fn service_call(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "service")?;
    let grant = require_grant(app, worker, &params)?;
    let service = params
        .get("service")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "service required"))?;
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "method required"))?;
    let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
    let use_decl = worker
        .manifest
        .uses
        .iter()
        .find(|u| u.name == service)
        .ok_or_else(|| {
            ProtoError::new(
                "service_not_declared",
                format!("package does not declare use of service {service}"),
            )
        })?;
    let index = app.index();
    let provider = index
        .features
        .values()
        .filter(|f| f.enabled && f.manifest.provides.iter().any(|p| p == service))
        .min_by(|a, b| a.feature.cmp(&b.feature))
        .cloned();
    let Some(provider) = provider else {
        let fallback = if use_decl.optional {
            use_decl.fallback.clone()
        } else {
            String::new()
        };
        return Err(ProtoError::new(
            "dependency_unavailable",
            if fallback.is_empty() {
                format!("service {service} is unavailable")
            } else {
                format!("service {service} is unavailable; fallback: {fallback}")
            },
        ));
    };
    if provider.feature == worker.feature {
        return Err(ProtoError::new(
            "cycle",
            "service cannot call its own provider",
        ));
    }
    let frontier = format!("service:{service}.{method}");
    let mut chain = grant.actor.call_chain.clone();
    if chain
        .iter()
        .any(|c| c.contains(&format!("service:{service}")))
    {
        return Err(ProtoError::new("cycle", "service call cycle detected"));
    }
    chain.push(frontier);
    let provider_worker = app.supervisor.ensure(app, &provider.feature).await?;
    let mut actor = grant.actor.clone();
    actor.call_chain = chain;
    actor.on_behalf_of = Some(format!("{}:{}", worker.feature, grant.actor.user_id));
    let token = app.create_grant(Grant {
        feature: provider.feature.clone(),
        package_id: provider_worker.package_id.clone(),
        worker_id: provider_worker.worker_id,
        generation: provider_worker.generation,
        login_id: grant.login_id.clone(),
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        self_id: grant.self_id.clone(),
        channel_id: grant.channel_id.clone(),
        group_id: grant.group_id.clone(),
        actor,
        event_id: grant.event_id.clone(),
        topic: "service".into(),
        trigger_message_id: grant.trigger_message_id.clone(),
        allowed_targets: Vec::new(),
        created_at: crate::util::now_secs() as u64,
        job_id: grant.job_id.clone(),
        deadline_at_ms: grant.deadline_at_ms,
    });
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .clamp(100, 180_000);
    let result = provider_worker
        .call(
            "service_call",
            json!({"token": token, "service": service, "method": method, "params": inner}),
            timeout_ms,
        )
        .await;
    app.revoke_grant(&token);
    result
}

fn matcher_submit(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let grant = require_grant(app, worker, &params)?;
    let _ = app;
    app.matcher.submit(worker, &grant, &params)
}

fn matcher_cancel(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let _grant = require_grant(app, worker, &params)?;
    let wait_id = params
        .get("wait_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "wait_id required"))?;
    let removed = app.matcher.cancel(&worker.feature, wait_id);
    Ok(json!({"ok": true, "removed": removed}))
}

fn help_catalog(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let index = app.index();
    let cfg = app.config.read().unwrap().clone();
    let mut features = Vec::new();
    for f in index.features.values().filter(|f| f.enabled) {
        let m = &f.manifest;
        features.push(json!({
            "id": f.feature, "package_id": f.package_id, "version": f.version,
            "display_name": m.display_name, "summary": m.summary, "tagline": m.tagline,
            "section": m.section, "rank": m.rank, "keywords": m.keywords,
            "help_text": m.help_text, "commands": m.commands, "permissions": m.permissions,
            "provides": m.provides, "uses": m.uses, "panels": m.panels
        }));
    }
    features.sort_by_key(|v| {
        (
            v["section"].as_str().unwrap_or("").to_string(),
            v["rank"].as_u64().unwrap_or(50),
            v["display_name"].as_str().unwrap_or("").to_string(),
        )
    });
    Ok(json!({"prefixes": cfg.command_prefix, "features": features}))
}

fn features_list(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let index = app.index();
    let cfg = app.config.read().unwrap().clone();
    let rows: Vec<Value> = index
        .features
        .values()
        .map(|f| {
            json!({
                "id": f.feature, "package_id": f.package_id, "version": f.version,
                "enabled": f.enabled && cfg.plugin_enabled(&f.feature),
                "config_errors": f.config_errors,
                "display_name": f.manifest.display_name,
                "commands": f.manifest.commands.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
                "provides": f.manifest.provides, "uses": f.manifest.uses,
                "permissions": f.manifest.permissions,
                "status": app.supervisor.status_for(&f.feature)
            })
        })
        .collect();
    Ok(json!({"features": rows, "prefixes": cfg.command_prefix}))
}

fn receipt_grant(worker: &Arc<Worker>) -> Result<(), ProtoError> {
    if worker.manifest.requires_permission("send_message")
        || worker.manifest.requires_permission("send_file")
    {
        Ok(())
    } else {
        Err(ProtoError::new(
            "permission_denied",
            "package did not declare send_message or send_file",
        ))
    }
}

fn find_receipt_for_plugin(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<Option<Value>, ProtoError> {
    if let Some(id) = params
        .get("receipt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let found = crate::receipts::by_id(app, id);
        return Ok(found.filter(|v| {
            v.get("feature").and_then(Value::as_str).is_none()
                || found_matches_feature(app, v, &worker.feature)
        }));
    }
    if let Some(op_id) = params
        .get("op_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Ok(crate::receipts::by_op_scoped(app, &worker.feature, op_id));
    }
    Ok(None)
}

fn found_matches_feature(app: &Arc<App>, receipt: &Value, feature: &str) -> bool {
    let id = receipt
        .get("receipt_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if id.is_empty() {
        return false;
    }
    let rows = app
        .db
        .query(
            "SELECT feature FROM receipts WHERE receipt_id = ? LIMIT 1",
            &[SqlVal::Text(id.to_string())],
        )
        .unwrap_or_default();
    rows.first()
        .and_then(|r| r.first())
        .is_some_and(|f| f.as_str() == feature)
}

fn receipt_get(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    receipt_grant(worker)?;
    let _grant = require_grant(app, worker, &params)?;
    let receipt = find_receipt_for_plugin(app, worker, &params)?;
    Ok(json!({"receipt": receipt}))
}

async fn receipt_reconcile(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    receipt_grant(worker)?;
    let _grant = require_grant(app, worker, &params)?;
    let Some(receipt) = find_receipt_for_plugin(app, worker, &params)? else {
        return Err(ProtoError::new("not_found", "receipt not found"));
    };
    let id = receipt
        .get("receipt_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let updated = crate::receipts::reconcile(app, &id)
        .await
        .map_err(|e| ProtoError::new("reconcile", e))?;
    Ok(json!({"receipt": updated}))
}

fn resource_open(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "resource id required"))?;
    let decl = worker
        .manifest
        .resources
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| ProtoError::new("not_found", format!("undeclared resource {id}")))?;
    let path = worker.dir.join(&decl.path);
    let bytes =
        std::fs::read(&path).map_err(|e| ProtoError::new("io", format!("read resource: {e}")))?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(ProtoError::new("too_large", "resource exceeds 8 MiB"));
    }
    if !decl.sha256.is_empty() && crate::util::sha256_hex(&bytes) != decl.sha256 {
        return Err(ProtoError::new(
            "tampered",
            "resource digest does not match manifest",
        ));
    }
    let handle = crate::util::random_hex(12);
    let size = bytes.len();
    app.resource_handles
        .lock()
        .unwrap()
        .insert(handle.clone(), Arc::new(bytes));
    Ok(json!({"handle": handle, "size": size}))
}

fn resource_read(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    let handle = params
        .get("handle")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "handle required"))?;
    let data = app
        .resource_handles
        .lock()
        .unwrap()
        .get(handle)
        .cloned()
        .ok_or_else(|| ProtoError::new("not_found", "resource handle is closed"))?;
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let len = params
        .get("len")
        .and_then(Value::as_u64)
        .unwrap_or(4096)
        .clamp(1, 65536) as usize;
    if offset > data.len() {
        return Err(ProtoError::new("bad_params", "offset out of range"));
    }
    let end = (offset + len).min(data.len());
    Ok(
        json!({"offset": offset, "len": end - offset, "eof": end >= data.len(), "data_hex": hex::encode(&data[offset..end])}),
    )
}

fn resource_close(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    if let Some(handle) = params.get("handle").and_then(Value::as_str) {
        app.resource_handles.lock().unwrap().remove(handle);
    }
    Ok(json!({"ok": true}))
}

fn text_corpus(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let broadcast = worker.manifest.requires_permission("broadcast");
    let since = params.get("since").and_then(Value::as_i64).unwrap_or(0);
    let until = params
        .get("until")
        .and_then(Value::as_i64)
        .unwrap_or(crate::util::now_secs() + 1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20000)
        .clamp(1, 50000) as i64;
    let req_group = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut sql = String::from(
        "SELECT text FROM messages WHERE timestamp >= ? AND timestamp < ? AND user_id != ? AND text != ''",
    );
    let mut args = vec![
        SqlVal::Int(since),
        SqlVal::Int(until),
        SqlVal::Text(grant.self_id.clone()),
    ];
    if !grant.login_id.is_empty() {
        sql.push_str(" AND login_id = ?");
        args.push(SqlVal::Text(grant.login_id.clone()));
    }
    if broadcast {
        if let Some(group) = &req_group {
            sql.push_str(" AND group_id = ?");
            args.push(SqlVal::Text(group.clone()));
        }
    } else if let Some(group) = &grant.group_id {
        if let Some(req) = &req_group {
            if req != group {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "corpus query outside grant group",
                ));
            }
        }
        sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.clone()));
    } else {
        if req_group.is_some() {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "corpus query outside grant channel",
            ));
        }
        sql.push_str(" AND channel_id = ?");
        args.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if let Some(user) = &req_user {
        sql.push_str(" AND user_id = ?");
        args.push(SqlVal::Text(user.clone()));
    }
    sql.push_str(" ORDER BY timestamp DESC LIMIT ?");
    args.push(SqlVal::Int(limit));
    let rows = app
        .db
        .query(&sql, &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let mut texts: Vec<String> = Vec::new();
    let mut bytes = 0usize;
    let mut truncated = false;
    for row in rows {
        let text = row
            .first()
            .map(|v| v.as_str().to_string())
            .unwrap_or_default();
        if text.is_empty() {
            continue;
        }
        if bytes + text.len() > 512 * 1024 {
            truncated = true;
            break;
        }
        bytes += text.len();
        texts.push(text);
    }
    Ok(serde_json::json!({"texts": texts, "count": texts.len(), "truncated": truncated}))
}

fn activity_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let group_id = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| grant.group_id.clone())
        .ok_or_else(|| ProtoError::new("bad_params", "group_id required"))?;
    let allowed = grant.group_id.as_deref() == Some(group_id.as_str())
        || grant.allowed_targets.iter().any(|t| t == &group_id)
        || worker.manifest.requires_permission("broadcast");
    if !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "activity query outside grant group",
        ));
    }
    let since = params
        .get("since")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let until = params
        .get("until")
        .and_then(Value::as_i64)
        .unwrap_or(crate::util::now_secs() + 1)
        .max(since);
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let broadcast = worker.manifest.requires_permission("broadcast");
    let query_login = if let Some(login) = req_login {
        if !grant.login_id.is_empty() && login != grant.login_id && !broadcast {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "activity query login outside grant",
            ));
        }
        login.to_string()
    } else {
        grant.login_id.clone()
    };
    let query_self = params
        .get("self_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| grant.self_id.clone());
    const DAY: i64 = 86_400;
    let mut merged: std::collections::BTreeMap<String, (i64, i64)> =
        std::collections::BTreeMap::new();
    let merge_row = |merged: &mut std::collections::BTreeMap<String, (i64, i64)>,
                     user: &str,
                     count: i64,
                     last: i64| {
        let entry = merged.entry(user.to_string()).or_insert((0, 0));
        entry.0 += count;
        if last > entry.1 {
            entry.1 = last;
        }
    };
    let full_lo = ((since + DAY - 1) / DAY) * DAY;
    let now = crate::util::now_secs();
    // 直到「此刻」或更晚时，当前天的日桶天然完整覆盖 [day_start, until)，无需再扫原表。
    let bucket_until = if until > now {
        until.max(now + 1)
    } else {
        until
    };
    let full_hi = if bucket_until > now {
        ((bucket_until + DAY - 1) / DAY) * DAY
    } else {
        (bucket_until / DAY) * DAY
    };
    let mut raw_ranges: Vec<(i64, i64)> = Vec::new();
    if full_lo < full_hi && since <= full_lo {
        let rows = app.db.query(
            "SELECT user_id, SUM(count), MAX(last_ts) FROM message_activity INDEXED BY idx_message_activity_cover
             WHERE login_id = ? AND group_id = ? AND user_id != ? AND day >= ? AND day < ?
             GROUP BY user_id",
            &[SqlVal::Text(query_login.clone()), SqlVal::Text(group_id.clone()), SqlVal::Text(query_self.clone()),
              SqlVal::Int(full_lo / DAY), SqlVal::Int(full_hi / DAY)],
        ).map_err(|e| ProtoError::new("db", e))?;
        for r in rows {
            merge_row(&mut merged, r[0].as_str(), r[1].as_i64(), r[2].as_i64());
        }
        if since < full_lo {
            raw_ranges.push((since, full_lo));
        }
        // 未来时间戳不在当前天之前的桶里，保持与原始查询一致的边界处理
        if full_hi < until {
            raw_ranges.push((full_hi, until));
        }
    } else if since < until {
        raw_ranges.push((since, until));
    }
    for (lo, hi) in raw_ranges {
        if lo >= hi {
            continue;
        }
        let mut args = vec![
            SqlVal::Text(group_id.clone()),
            SqlVal::Int(lo),
            SqlVal::Int(hi),
            SqlVal::Text(query_self.clone()),
        ];
        let mut sql = String::from(
            "SELECT user_id, COUNT(*), MAX(timestamp) FROM messages WHERE group_id = ? AND timestamp >= ? AND timestamp < ? AND user_id != ?",
        );
        if !query_login.is_empty() {
            sql.push_str(" AND login_id = ?");
            args.push(SqlVal::Text(query_login.clone()));
        }
        sql.push_str(" GROUP BY user_id");
        let rows = app
            .db
            .query(&sql, &args)
            .map_err(|e| ProtoError::new("db", e))?;
        for r in rows {
            merge_row(&mut merged, r[0].as_str(), r[1].as_i64(), r[2].as_i64());
        }
    }
    let activity: Vec<Value> = merged
        .into_iter()
        .map(|(user, (count, last))| {
            serde_json::json!({
                "user_id": user, "count": count, "last": last,
            })
        })
        .collect();
    let mut result = serde_json::json!({"group_id": group_id, "since": since, "until": until, "activity": activity});
    if params.get("slots").and_then(Value::as_bool) == Some(true) {
        let mut args = vec![
            SqlVal::Text(group_id.clone()),
            SqlVal::Int(since),
            SqlVal::Int(until),
            SqlVal::Text(query_self.clone()),
        ];
        let mut sql = String::from(
            "SELECT DISTINCT timestamp / 600 FROM messages WHERE group_id = ? AND timestamp >= ? AND timestamp < ? AND user_id != ?",
        );
        if !query_login.is_empty() {
            sql.push_str(" AND login_id = ?");
            args.push(SqlVal::Text(query_login.clone()));
        }
        sql.push_str(" ORDER BY 1");
        let rows = app
            .db
            .query(&sql, &args)
            .map_err(|e| ProtoError::new("db", e))?;
        let slots: Vec<i64> = rows
            .iter()
            .filter_map(|r| r.first().map(|v| v.as_i64() * 600))
            .collect();
        if let Some(obj) = result.as_object_mut() {
            obj.insert("slots".into(), serde_json::json!(slots));
        }
    }
    Ok(result)
}

fn satori_logins(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "satori_read")?;
    let _grant = require_grant(app, worker, &params)?;
    let connections: Vec<Value> = app.satori.connections.read().unwrap().values().map(|c| json!({
        "login_id": c.login_id, "platform": c.platform, "adapter": c.adapter, "self_id": c.self_id,
        "online": c.online.load(Ordering::Relaxed), "events_live": c.events_live.load(Ordering::Relaxed),
        "connected_at": c.connected_at.load(Ordering::Relaxed), "last_pong": c.last_pong.load(Ordering::Relaxed),
    })).collect();
    Ok(json!({"connections": connections}))
}

async fn directory_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "satori_read")?;
    let _grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_plat = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_adapter = params.get("adapter").and_then(Value::as_str).unwrap_or("");

    // 显式指定账号/平台时走对应连接（QQ 与微信均可），未指定时保持原有微信优先逻辑兼容旧调用
    let selected: Option<String> = if let Some(l) = req_login {
        let conn = app
            .satori
            .lookup_connection(l)
            .ok_or_else(|| ProtoError::new("not_connected", format!("login {l} not connected")))?;
        Some(conn.login_id.clone())
    } else if let Some(p) = req_plat {
        let conn = app
            .satori
            .resolve_connection(p, req_adapter, "")
            .map_err(|(code, msg)| ProtoError::new(code, msg))?;
        Some(conn.login_id.clone())
    } else {
        None
    };

    if action == "groups" || action == "guilds" || action == "friends" {
        let login = match selected {
            Some(l) => l,
            None => {
                let mut live: Vec<String> = app
                    .satori
                    .connections
                    .read()
                    .unwrap()
                    .values()
                    .filter(|c| {
                        c.online.load(Ordering::Relaxed) || c.events_live.load(Ordering::Relaxed)
                    })
                    .map(|c| c.login_id.clone())
                    .collect();
                live.sort();
                live.into_iter().next().ok_or_else(|| {
                    ProtoError::new("not_connected", "no online satori connection")
                })?
            }
        };
        let method = if action == "friends" {
            "friend.list"
        } else {
            "guild.list"
        };
        let mut body = json!({"limit": params.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 100)});
        if let Some(next) = params
            .get("next")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            body["next"] = json!(next);
        }
        return match app.satori.call_api(&login, method, body).await {
            Ok(value) => Ok(value),
            Err(error) => Err(ProtoError::new(
                if error.ambiguous {
                    "action_unknown"
                } else {
                    "action_failed"
                },
                error.message,
            )),
        };
    }

    let (method, body) = match action {
        "contacts" => {
            let query = params
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let login_hint = selected
                .clone()
                .and_then(|l| app.satori.lookup_connection(&l).map(|c| c.platform.clone()))
                .unwrap_or_default();
            if !login_hint.is_empty() && login_hint != "wechat" {
                ("friend.list", json!({"limit": 100}))
            } else if query.is_empty() {
                ("friend.list", json!({"limit": 100}))
            } else {
                ("internal/contact.search", json!({"query": query}))
            }
        }
        "recent" => ("internal/conversation.list", json!({})),
        "members" => {
            let group = params
                .get("group")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if group.is_empty() {
                return Err(ProtoError::new("bad_params", "group required"));
            }
            let mut body = json!({"guild_id": group});
            if let Some(next) = params
                .get("next")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                body["next"] = json!(next);
            }
            ("guild.member.list", body)
        }
        other => {
            return Err(ProtoError::new(
                "bad_params",
                format!("unknown directory action {other}"),
            ));
        }
    };
    let login_id = if let Some(l) = selected {
        l
    } else {
        let candidates: Vec<(String, String)> = app
            .satori
            .connections
            .read()
            .unwrap()
            .values()
            .filter(|c| {
                c.platform == "wechat"
                    && (c.events_live.load(Ordering::Relaxed) || c.online.load(Ordering::Relaxed))
            })
            .map(|c| (c.login_id.clone(), c.adapter.clone()))
            .collect();
        if candidates.len() == 1 {
            candidates[0].0.clone()
        } else if candidates.len() > 1 {
            let wx: Vec<_> = candidates
                .iter()
                .filter(|(_, adapter)| adapter.contains("wx"))
                .collect();
            if wx.len() == 1 {
                wx[0].0.clone()
            } else {
                return Err(ProtoError::new(
                    "multiple_accounts",
                    "登录了多个微信账号，无法确定发送账号",
                ));
            }
        } else {
            return Err(ProtoError::new(
                "not_connected",
                "微信暂未连接；连上后这里就能按名字找人和群",
            ));
        }
    };
    match app.satori.call_api(&login_id, method, body).await {
        Ok(value) => {
            // contacts 对 QQ/空搜索用 friend.list，若带 query 在这里做一次名称过滤；contact.search 失败时回退 friend.list
            Ok(value)
        }
        Err(error) => {
            if action == "contacts" && method == "internal/contact.search" {
                let fallback = app
                    .satori
                    .call_api(&login_id, "friend.list", json!({"limit": 100}))
                    .await;
                if let Ok(v) = fallback {
                    return Ok(v);
                }
            }
            Err(ProtoError::new(
                if error.ambiguous {
                    "action_unknown"
                } else {
                    "action_failed"
                },
                error.message,
            ))
        }
    }
}

async fn member_list(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "member_read")?;
    let grant = require_grant(app, worker, &params)?;
    let group_id = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| grant.group_id.clone())
        .ok_or_else(|| ProtoError::new("bad_params", "group_id required"))?;
    let allowed = grant.group_id.as_deref() == Some(group_id.as_str())
        || grant.allowed_targets.iter().any(|t| t == &group_id)
        || worker.manifest.requires_permission("broadcast");
    if !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "member list outside grant group",
        ));
    }
    let mut body = json!({"guild_id": group_id});
    if let Some(next) = params
        .get("next")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        body["next"] = json!(next);
    }
    if params.get("refresh").and_then(Value::as_bool) == Some(true) {
        body["refresh"] = json!(true);
    }
    match app
        .satori
        .call_api(&grant.login_id, "guild.member.list", body)
        .await
    {
        Ok(value) => {
            let data = value
                .get("data")
                .and_then(Value::as_array)
                .cloned()
                .or_else(|| value.as_array().cloned())
                .unwrap_or_default();
            let next = value
                .get("next")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Ok(json!({"data": data, "next": next, "raw": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

fn safe_path_join(base: &std::path::Path, rel: &str) -> Result<std::path::PathBuf, ProtoError> {
    let candidate = base.join(rel);
    let parent = candidate
        .parent()
        .ok_or_else(|| ProtoError::new("bad_params", "path has no parent"))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| ProtoError::new("io", format!("create dir: {e}")))?;
    Ok(candidate)
}

/// 整页截图：CDP 量高后拉大视口整页截取，原始 PNG 写入插件数据目录 cache/full-*.png。
/// 切片与压缩降质由 webshot 插件用 image crate 完成，宿主不依赖图像编解码重库。
async fn screenshot_full_page(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<Value, ProtoError> {
    let html = params.get("html").and_then(Value::as_str);
    let target_url = params
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if html.is_none() && target_url.is_none() {
        return Err(ProtoError::new("bad_params", "html or url required"));
    }
    if let Some(html) = html {
        if html.trim().is_empty() || html.len() > 512 * 1024 {
            return Err(ProtoError::new("bad_params", "html must be 1..=512 KiB"));
        }
    }
    let width = params
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(608)
        .clamp(200, 2000) as u32;
    let scale = params
        .get("scale")
        .and_then(Value::as_f64)
        .unwrap_or(1.0)
        .clamp(1.0, 4.0);
    let image_format = if params.get("format").and_then(Value::as_str) == Some("jpeg") {
        "jpeg"
    } else {
        "png"
    };
    let quality = params
        .get("quality")
        .and_then(Value::as_u64)
        .unwrap_or(90)
        .clamp(30, 100) as u8;
    let min_height = params
        .get("min_height")
        .and_then(Value::as_u64)
        .or_else(|| params.get("height").and_then(Value::as_u64))
        .unwrap_or(800)
        .clamp(1, 30_000) as u32;
    let max_height = params
        .get("max_height")
        .and_then(Value::as_u64)
        .unwrap_or(30_000)
        .clamp(600, 60_000) as u32;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(25_000)
        .clamp(1000, 45_000);
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe screenshot path"));
    }
    let validated_url = match target_url {
        Some(url) => Some(validate_url(url).await?.to_string()),
        None => None,
    };
    let data_dir = app.instance.plugin_data_dir(&worker.feature);
    let cache_dir = data_dir.join("cache");
    std::fs::create_dir_all(&cache_dir)
        .map_err(|e| ProtoError::new("io", format!("create cache: {e}")))?;
    let measure_gaps = params.get("gaps").and_then(Value::as_bool).unwrap_or(false);
    let user_agent = params
        .get("user_agent")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let view = crate::cdp_shot::ViewOptions {
        user_agent,
        mobile: params
            .get("mobile")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        wechat_rehydrate: params
            .get("wechat_rehydrate")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        verify_path: params
            .get("verify_path")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty()),
    };
    let shot = crate::cdp_shot::capture_formatted(
        if validated_url.is_some() { None } else { html },
        validated_url.as_deref(),
        width,
        scale,
        min_height,
        max_height,
        image_format,
        quality,
        measure_gaps,
        &view,
        Duration::from_millis(timeout_ms),
        &cache_dir,
    )
    .await
    .map_err(|e| {
        if e.starts_with(crate::cdp_shot::VERIFY_PAGE_PREFIX) {
            ProtoError::new("verification_page", e)
        } else if e.contains("timed out") {
            ProtoError::new("screenshot_timeout", e)
        } else {
            ProtoError::new("screenshot_failed", e)
        }
    })?;
    let ext = if image_format == "jpeg" { "jpg" } else { "png" };
    let raw_rel = format!("cache/full-{}.{ext}", crate::util::random_hex(8));
    let raw_path = safe_path_join(&data_dir, &raw_rel)?;
    std::fs::write(&raw_path, &shot.png)
        .map_err(|e| ProtoError::new("io", format!("write screenshot: {e}")))?;
    Ok(json!({
        "ok": true, "full_page": true, "raw_path": raw_rel, "bytes": shot.png.len(),
        "width": shot.width, "height": shot.height, "page_height": shot.page_height,
        "truncated": shot.truncated, "scale": scale, "format": image_format,
        "mime": if image_format == "jpeg" { "image/jpeg" } else { "image/png" },
        "gaps": shot.gaps.iter().map(|(top, bottom)| json!([top, bottom])).collect::<Vec<_>>(),
        "landed_url": shot.landed_url,
    }))
}

async fn screenshot_html(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "screenshot")?;
    let _grant = require_grant(app, worker, &params)?;
    if params
        .get("full_page")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return screenshot_full_page(app, worker, &params).await;
    }
    let html = params.get("html").and_then(Value::as_str);
    let target_url = params
        .get("url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    if html.is_none() && target_url.is_none() {
        return Err(ProtoError::new("bad_params", "html or url required"));
    }
    if let Some(html) = html {
        if html.trim().is_empty() || html.len() > 512 * 1024 {
            return Err(ProtoError::new("bad_params", "html must be 1..=512 KiB"));
        }
    }
    let width = params
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(608)
        .clamp(200, 2000);
    let height = params
        .get("height")
        .and_then(Value::as_u64)
        .unwrap_or(800)
        .clamp(200, 8000);
    let scale = params
        .get("scale")
        .and_then(Value::as_f64)
        .unwrap_or(2.0)
        .clamp(1.0, 3.0);
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(20_000)
        .clamp(1000, 40_000);
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe screenshot path"));
    }
    let data_dir = app.instance.plugin_data_dir(&worker.feature);
    let dest = safe_path_join(&data_dir, rel)?;
    let stamp = crate::util::random_hex(8);
    let (target_arg, temp_html) = if let Some(url) = target_url {
        let validated = validate_url(url).await?;
        (validated.to_string(), None)
    } else {
        let html = html.unwrap_or("");
        let tmp_dir = data_dir.join("cache");
        std::fs::create_dir_all(&tmp_dir)
            .map_err(|e| ProtoError::new("io", format!("create cache: {e}")))?;
        let html_path = tmp_dir.join(format!("shot-{stamp}.html"));
        std::fs::write(&html_path, html.as_bytes())
            .map_err(|e| ProtoError::new("io", format!("write html: {e}")))?;
        (format!("file://{}", html_path.display()), Some(html_path))
    };
    let _ = std::fs::remove_file(&dest);
    let bin =
        crate::util::env_var("ACUMEN_CHROMIUM_BIN").unwrap_or_else(|_| "chromium-browser".into());
    let mut command = tokio::process::Command::new(&bin);
    command
        .args([
            "--headless",
            "--disable-gpu",
            "--no-sandbox",
            "--hide-scrollbars",
        ])
        .arg(format!("--window-size={width},{height}"))
        .arg(format!("--force-device-scale-factor={scale}"))
        .args(["--virtual-time-budget=4000"])
        .arg(format!("--screenshot={}", dest.display()))
        .arg(target_arg)
        .kill_on_drop(true);
    let output =
        match tokio::time::timeout(Duration::from_millis(timeout_ms), command.output()).await {
            Ok(Ok(output)) => output,
            Ok(Err(error)) => {
                if let Some(path) = &temp_html {
                    let _ = std::fs::remove_file(path);
                }
                return Err(ProtoError::new(
                    "screenshot_failed",
                    format!("cannot run {bin}: {error}"),
                ));
            }
            Err(_) => {
                if let Some(path) = &temp_html {
                    let _ = std::fs::remove_file(path);
                }
                return Err(ProtoError::new(
                    "screenshot_timeout",
                    "chromium screenshot timed out",
                ));
            }
        };
    if let Some(path) = &temp_html {
        let _ = std::fs::remove_file(path);
    }
    if !dest.is_file() {
        let _ = std::fs::remove_file(&dest);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(ProtoError::new(
            "screenshot_failed",
            format!(
                "chromium produced no image: {}",
                stderr.chars().take(200).collect::<String>()
            ),
        ));
    }
    let bytes =
        std::fs::read(&dest).map_err(|e| ProtoError::new("io", format!("read screenshot: {e}")))?;
    if bytes.len() < 100 || bytes.len() > 16 * 1024 * 1024 {
        let _ = std::fs::remove_file(&dest);
        return Err(ProtoError::new(
            "screenshot_failed",
            "screenshot size invalid",
        ));
    }
    let sha = crate::util::sha256_hex(&bytes);
    Ok(json!({"ok": true, "path": rel, "size": bytes.len(), "sha256": sha}))
}

async fn notify(_app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "notify")?;
    let _grant = require_grant(_app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "notify id required"))?;
    let title = params
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("知微");
    let content = params.get("content").and_then(Value::as_str).unwrap_or("");
    if title.chars().count() > 200 || content.chars().count() > 4000 || id.len() > 120 {
        return Err(ProtoError::new("bad_params", "notification too large"));
    }
    let bin =
        crate::util::env_var("ACUMEN_NOTIFY_BIN").unwrap_or_else(|_| "termux-notification".into());
    let mut command = tokio::process::Command::new(bin);
    command
        .args(["--id", id, "--title", title, "--content", content])
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(4), command.output()).await {
        Ok(Ok(output)) if output.status.success() => Ok(json!({"ok": true})),
        Ok(Ok(output)) => Err(ProtoError::new(
            "notify_failed",
            format!("notification command exited with {}", output.status),
        )),
        Ok(Err(error)) => Err(ProtoError::new(
            "notify_unavailable",
            format!("cannot run termux-notification: {error}"),
        )),
        Err(_) => Err(ProtoError::new(
            "notify_timeout",
            "notification command timed out",
        )),
    }
}

fn stats_query(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let now = crate::util::now_secs();
    let since = params
        .get("since")
        .and_then(Value::as_i64)
        .unwrap_or(now - 7 * 86400);
    let before = params
        .get("before")
        .and_then(Value::as_i64)
        .unwrap_or(now + 1);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100) as i64;
    let detail = params
        .get("detail")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let broadcast = worker.manifest.requires_permission("broadcast");
    let scope_param = params.get("scope").and_then(Value::as_str).unwrap_or("");
    let scope_all = scope_param == "all";
    let scope_user = scope_param == "user";
    if scope_all && !broadcast {
        return Err(ProtoError::new(
            "permission_denied",
            "all-group stats requires broadcast permission",
        ));
    }
    let mut req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if scope_user && req_user.is_none() {
        req_user = Some(grant.actor.user_id.clone());
    }
    if let Some(user) = &req_user {
        if !broadcast && user != &grant.actor.user_id {
            return Err(ProtoError::new(
                "permission_denied",
                "stats for another user requires broadcast",
            ));
        }
    }
    let cross_scope = scope_all || scope_user;
    let mut where_sql = String::from("WHERE timestamp >= ? AND timestamp < ?");
    let mut args = vec![SqlVal::Int(since), SqlVal::Int(before)];
    if !grant.login_id.is_empty() {
        where_sql.push_str(" AND login_id = ?");
        args.push(SqlVal::Text(grant.login_id.clone()));
    }
    let mut scope_group: Option<String> = None;
    if cross_scope {
        // 跨群：只看本登录账号下的群消息，不再限定当前群。
        where_sql.push_str(" AND group_id != ''");
        if scope_all {
            if let Some(group) = params
                .get("group_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                where_sql.push_str(" AND group_id = ?");
                args.push(SqlVal::Text(group.to_string()));
                scope_group = Some(group.to_string());
            }
        }
    } else if let Some(group) = &grant.group_id {
        if let Some(req) = params.get("group_id").and_then(Value::as_str) {
            if req != group {
                return Err(ProtoError::new(
                    "cross_scope_denied",
                    "stats query outside grant group",
                ));
            }
        }
        where_sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.clone()));
        scope_group = Some(group.clone());
    } else {
        let req = params
            .get("channel_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let channel = req.unwrap_or(&grant.channel_id);
        if !grant.channel_id.is_empty() && channel != grant.channel_id {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "stats query outside grant channel",
            ));
        }
        where_sql.push_str(" AND channel_id = ?");
        args.push(SqlVal::Text(channel.to_string()));
    }
    if !grant.self_id.is_empty() {
        where_sql.push_str(" AND user_id != ?");
        args.push(SqlVal::Text(grant.self_id.clone()));
    }
    if let Some(user) = &req_user {
        where_sql.push_str(" AND user_id = ?");
        args.push(SqlVal::Text(user.clone()));
    }
    let total = app
        .db
        .query(&format!("SELECT COUNT(*) FROM messages {where_sql}"), &args)
        .map_err(|e| ProtoError::new("db", e))?
        .first()
        .and_then(|r| r.first())
        .map(|v| v.as_i64())
        .unwrap_or(0);
    let mut user_args = args.clone();
    user_args.push(SqlVal::Int(limit));
    let by_user_rows = app.db.query(&format!("SELECT user_id, COUNT(*) AS c FROM messages {where_sql} GROUP BY user_id ORDER BY c DESC LIMIT ?"), &user_args)
        .map_err(|e| ProtoError::new("db", e))?;
    let by_user: Vec<Value> = by_user_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let by_day_rows = app.db.query(&format!("SELECT date(timestamp, 'unixepoch', '+8 hours') AS day, COUNT(*) AS c FROM messages {where_sql} GROUP BY day ORDER BY day ASC"), &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let by_day: Vec<Value> = by_day_rows
        .iter()
        .map(|r| json!({"day": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let hour_rows = app.db.query(&format!("SELECT strftime('%H', timestamp, 'unixepoch', '+8 hours') AS hour, COUNT(*) AS c FROM messages {where_sql} GROUP BY hour ORDER BY hour ASC"), &args)
        .map_err(|e| ProtoError::new("db", e))?;
    let by_hour: Vec<Value> = hour_rows
        .iter()
        .map(|r| json!({"hour": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let mut out = json!({"since": since, "before": before, "total": total, "by_user": by_user, "by_day": by_day, "by_hour": by_hour});
    if !detail {
        return Ok(out);
    }

    // ---------- 详细指标（V1 对齐） ----------
    let backfilled = app.db.stats_backfill_done();
    let chars_expr = if backfilled {
        "msg_chars"
    } else {
        "CASE WHEN msg_chars > 0 THEN msg_chars ELSE LENGTH(COALESCE(text,'')) END"
    };
    let pure_expr = if backfilled {
        "CASE WHEN image_count = 0 AND is_anim = 0 AND msg_chars > 0 THEN 1 ELSE 0 END"
    } else {
        "CASE WHEN image_count = 0 AND is_anim = 0 AND (msg_chars > 0 OR LENGTH(COALESCE(text,'')) > 0) THEN 1 ELSE 0 END"
    };
    // 用户明细（rank_by 决定排行列，避免先按消息数截断漏掉高字数/高表情用户）
    let rank_expr = match params
        .get("rank_by")
        .and_then(Value::as_str)
        .unwrap_or("count")
    {
        "chars" => format!("SUM({chars_expr})"),
        "text_count" => format!("SUM({pure_expr})"),
        "emoji" => "SUM(face_count + is_anim)".to_string(),
        "reply_given" => "SUM(CASE WHEN reply_user != '' THEN 1 ELSE 0 END)".to_string(),
        _ => "COUNT(*)".to_string(),
    };
    let mut dargs = args.clone();
    dargs.push(SqlVal::Int(limit));
    let rows = app.db.query(&format!(
        "SELECT user_id, COUNT(*), COALESCE(SUM({chars_expr}),0), COALESCE(SUM({pure_expr}),0), COALESCE(SUM(face_count + is_anim),0), COALESCE(SUM(CASE WHEN reply_user != '' THEN 1 ELSE 0 END),0) FROM messages {where_sql} GROUP BY user_id ORDER BY {rank_expr} DESC LIMIT ?"
    ), &dargs).map_err(|e| ProtoError::new("db", e))?;
    let mut users: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "user_id": r[0].as_str(), "count": r[1].as_i64(), "chars": r[2].as_i64(),
                "text_count": r[3].as_i64(), "emoji": r[4].as_i64(), "reply_given": r[5].as_i64(),
            })
        })
        .collect();
    // 艾特表
    let mlog = if grant.login_id.is_empty() {
        String::new()
    } else {
        " AND login_id = ?".to_string()
    };
    let mut margs = vec![SqlVal::Int(since), SqlVal::Int(before)];
    if !grant.login_id.is_empty() {
        margs.push(SqlVal::Text(grant.login_id.clone()));
    }
    let mut mwhere = format!("WHERE ts >= ? AND ts < ?{mlog}");
    if let Some(group) = &scope_group {
        mwhere.push_str(" AND group_id = ?");
        margs.push(SqlVal::Text(group.clone()));
    } else if cross_scope {
        // 跨群不加群限制
    } else {
        mwhere.push_str(" AND channel_id = ?");
        margs.push(SqlVal::Text(grant.channel_id.clone()));
    }
    let self_id = grant.self_id.clone();
    if !self_id.is_empty() {
        mwhere.push_str(" AND from_user != ?");
        margs.push(SqlVal::Text(self_id.clone()));
    }
    let mention_given_rows = app.db.query(&format!("SELECT from_user, COUNT(*) FROM message_mentions {mwhere} GROUP BY from_user ORDER BY 2 DESC LIMIT ?"), &{ let mut a = margs.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let mention_given: Vec<Value> = mention_given_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let mut mrecv_where = mwhere.clone();
    if !self_id.is_empty() {
        mrecv_where.push_str(" AND to_user != ?");
        margs.push(SqlVal::Text(self_id.clone()));
    }
    let mention_received_rows = app.db.query(&format!("SELECT to_user, COUNT(*) FROM message_mentions {mrecv_where} GROUP BY to_user ORDER BY 2 DESC LIMIT ?"), &{ let mut a = margs.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let mention_received: Vec<Value> = mention_received_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    // 回复榜
    let reply_given_rows = app.db.query(&format!("SELECT user_id, COUNT(*) FROM messages {where_sql} AND reply_user != '' GROUP BY user_id ORDER BY 2 DESC LIMIT ?"), &{ let mut a = args.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let reply_given: Vec<Value> = reply_given_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    let reply_received_rows = app.db.query(&format!("SELECT reply_user, COUNT(*) FROM messages {where_sql} AND reply_user != '' GROUP BY reply_user ORDER BY 2 DESC LIMIT ?"), &{ let mut a = args.clone(); a.push(SqlVal::Int(limit)); a }).unwrap_or_default();
    let reply_received: Vec<Value> = reply_received_rows
        .iter()
        .map(|r| json!({"user_id": r[0].as_str(), "count": r[1].as_i64()}))
        .collect();
    // 合并进用户明细
    let mut gmap: std::collections::HashMap<String, i64> = mention_given
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    let mut rmap: std::collections::HashMap<String, i64> = mention_received
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    let mut g2map: std::collections::HashMap<String, i64> = reply_given
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    let mut r2map: std::collections::HashMap<String, i64> = reply_received
        .iter()
        .filter_map(|v| {
            v.get("user_id").and_then(Value::as_str).map(|k| {
                (
                    k.to_string(),
                    v.get("count").and_then(Value::as_i64).unwrap_or(0),
                )
            })
        })
        .collect();
    for u in users.iter_mut() {
        let uid = u
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        u["mention_given"] = json!(gmap.remove(&uid).unwrap_or(0));
        u["mention_received"] = json!(rmap.remove(&uid).unwrap_or(0));
        u["reply_given"] = json!(g2map.remove(&uid).unwrap_or(0));
        u["reply_received"] = json!(r2map.remove(&uid).unwrap_or(0));
    }
    // 消息类型
    let type_rows = app.db.query(&format!(
        "SELECT COALESCE(SUM({pure_expr}),0), COALESCE(SUM(image_count - is_anim),0), COALESCE(SUM(is_voice),0), COALESCE(SUM(is_video),0), COALESCE(SUM(is_anim),0), COALESCE(SUM(face_count),0) FROM messages {where_sql}"
    ), &args).map_err(|e| ProtoError::new("db", e))?;
    let types = type_rows
        .first()
        .map(|r| {
            json!({
                "text": r[0].as_i64(), "image": r[1].as_i64(), "voice": r[2].as_i64(),
                "video": r[3].as_i64(), "anim_emoji": r[4].as_i64(), "face": r[5].as_i64(),
            })
        })
        .unwrap_or_else(|| json!({"text":0,"image":0,"voice":0,"video":0,"anim_emoji":0,"face":0}));
    // 按日趋势（完整指标）
    let trend_rows = app.db.query(&format!(
        "SELECT date(timestamp, 'unixepoch', '+8 hours') d, COUNT(*), COALESCE(SUM({chars_expr}),0), COALESCE(SUM({pure_expr}),0), COALESCE(SUM(face_count + is_anim),0), COALESCE(SUM(CASE WHEN reply_user != '' THEN 1 ELSE 0 END),0) FROM messages {where_sql} GROUP BY d ORDER BY d"
    ), &args).unwrap_or_default();
    let mut trend: std::collections::BTreeMap<String, Value> = std::collections::BTreeMap::new();
    for r in &trend_rows {
        trend.insert(r[0].as_str().to_string(), json!({
            "day": r[0].as_str(), "count": r[1].as_i64(), "chars": r[2].as_i64(), "text_count": r[3].as_i64(),
            "emoji": r[4].as_i64(), "reply_given": r[5].as_i64(), "mention_given": 0, "mention_received": 0, "reply_received": 0,
        }));
    }
    for (key, query, extra_args) in [
        (
            "mention_given",
            format!(
                "SELECT date(ts, 'unixepoch', '+8 hours') d, COUNT(*) FROM message_mentions {mwhere} GROUP BY d"
            ),
            margs.clone(),
        ),
        (
            "mention_received",
            format!(
                "SELECT date(ts, 'unixepoch', '+8 hours') d, COUNT(*) FROM message_mentions {mrecv_where} GROUP BY d"
            ),
            margs.clone(),
        ),
    ] {
        if let Ok(rows) = app.db.query(&query, &extra_args) {
            for r in rows {
                let day = r[0].as_str().to_string();
                let entry = trend.entry(day.clone()).or_insert_with(|| json!({"day": day, "count": 0, "chars": 0, "text_count": 0, "emoji": 0, "reply_given": 0, "mention_given": 0, "mention_received": 0, "reply_received": 0}));
                entry[key] = json!(r[1].as_i64());
            }
        }
    }
    if let Ok(rows) = app.db.query(&format!("SELECT date(timestamp, 'unixepoch', '+8 hours') d, COUNT(*) FROM messages {where_sql} AND reply_user != '' GROUP BY d"), &args) {
        for r in rows {
            let day = r[0].as_str().to_string();
            let entry = trend.entry(day.clone()).or_insert_with(|| json!({"day": day, "count": 0, "chars": 0, "text_count": 0, "emoji": 0, "reply_given": 0, "mention_given": 0, "mention_received": 0, "reply_received": 0}));
            entry["reply_received"] = json!(r[1].as_i64());
        }
    }
    let trend: Vec<Value> = trend.into_values().collect();
    let trend_type_rows = app.db.query(&format!(
        "SELECT date(timestamp, 'unixepoch', '+8 hours') d, COALESCE(SUM({pure_expr}),0), COALESCE(SUM(image_count - is_anim),0), COALESCE(SUM(is_voice),0), COALESCE(SUM(is_video),0), COALESCE(SUM(is_anim),0), COALESCE(SUM(face_count),0) FROM messages {where_sql} GROUP BY d ORDER BY d"
    ), &args).unwrap_or_default();
    let trend_types: Vec<Value> = trend_type_rows.iter().map(|r| json!({
        "day": r[0].as_str(), "text": r[1].as_i64(), "image": r[2].as_i64(), "voice": r[3].as_i64(),
        "video": r[4].as_i64(), "anim_emoji": r[5].as_i64(), "face": r[6].as_i64(),
    })).collect();
    // 禁言榜
    let bans = if let Some(group) = scope_group.as_ref().filter(|_| !cross_scope) {
        let rows = app.db.query(
            "SELECT user_id, operator_id, time, duration FROM member_bans WHERE guild_id = ? AND time >= ? ORDER BY user_id, time LIMIT 20000",
            &[SqlVal::Text(group.clone()), SqlVal::Int(since)],
        ).unwrap_or_default();
        let events: Vec<BanEvent> = rows
            .iter()
            .map(|r| BanEvent {
                user_id: r[0].as_str().to_string(),
                operator_id: r[1].as_str().to_string(),
                time: r[2].as_i64(),
                duration: r[3].as_i64(),
            })
            .collect();
        json!({
            "by_member": bans_tally(&events, since, before, true).rows.iter().map(|t| t.to_json()).collect::<Vec<_>>(),
            "by_operator": bans_tally(&events, since, before, false).rows.iter().map(|t| t.to_json()).collect::<Vec<_>>(),
            "unattributed": bans_tally(&events, since, before, false).unattributed,
            "cut_short": bans_tally(&events, since, before, true).cut_short,
            "ongoing": bans_tally(&events, since, before, true).ongoing,
        })
    } else {
        json!({"by_member": [], "by_operator": [], "unattributed": 0, "cut_short": 0, "ongoing": 0})
    };
    out["detail"] = json!({
        "users": users, "types": types, "trend": trend, "trend_types": trend_types,
        "mention_given": mention_given, "mention_received": mention_received,
        "reply_given": reply_given, "reply_received": reply_received,
        "bans": bans,
    });
    Ok(out)
}

#[derive(Clone)]
struct BanEvent {
    user_id: String,
    operator_id: String,
    time: i64,
    duration: i64,
}

#[derive(Clone, Default)]
struct BanTally {
    person_id: String,
    times: i64,
    secs: i64,
    longest: i64,
    declared: i64,
    undeclared: i64,
    unknown: i64,
}
impl BanTally {
    fn to_json(&self) -> Value {
        json!({"user_id": self.person_id, "times": self.times, "secs": self.secs, "longest": self.longest,
            "declared": self.declared, "undeclared": self.undeclared, "unknown": self.unknown})
    }
}
struct BanBoard {
    rows: Vec<BanTally>,
    unattributed: i64,
    cut_short: i64,
    ongoing: i64,
}

fn bans_tally(events: &[BanEvent], start: i64, end: i64, by_member: bool) -> BanBoard {
    let mut rows: std::collections::BTreeMap<String, BanTally> = std::collections::BTreeMap::new();
    let mut unattributed = 0i64;
    let mut cut_short = 0i64;
    let mut ongoing = 0i64;
    let mut i = 0usize;
    while i < events.len() {
        let mut j = i + 1;
        while j < events.len() && events[j].user_id == events[i].user_id {
            j += 1;
        }
        for k in i..j {
            let event = &events[k];
            if event.duration == 0 || event.time < start || event.time >= end {
                continue;
            }
            let next = if k + 1 < j {
                Some(&events[k + 1])
            } else {
                None
            };
            let real_end: Option<i64> = match event.duration {
                -1 => next.filter(|n| n.duration == 0).map(|n| n.time),
                declared => {
                    let expires = event.time.saturating_add(declared);
                    Some(next.map_or(expires, |n| n.time.min(expires)))
                }
            };
            let served = real_end.map(|re| (re.min(end) - event.time).max(0));
            let cut = match (event.duration, real_end) {
                (-1, _) | (_, None) => false,
                (declared, Some(re)) => re < event.time.saturating_add(declared),
            };
            let person = if by_member {
                event.user_id.clone()
            } else {
                if event.operator_id.is_empty()
                    || event.operator_id == "0"
                    || event.operator_id == event.user_id
                {
                    unattributed += 1;
                    continue;
                }
                event.operator_id.clone()
            };
            let row = rows.entry(person.clone()).or_insert_with(|| BanTally {
                person_id: person,
                ..Default::default()
            });
            row.times += 1;
            if cut {
                cut_short += 1;
            }
            if real_end.is_some_and(|re| re > end) {
                ongoing += 1;
            }
            if event.duration > 0 {
                row.declared += event.duration;
            } else {
                row.undeclared += 1;
            }
            match served {
                Some(secs) => {
                    row.secs += secs;
                    row.longest = row.longest.max(secs);
                }
                None => row.unknown += 1,
            }
        }
        i = j;
    }
    let mut rows: Vec<BanTally> = rows.into_values().collect();
    rows.sort_by(|a, b| b.times.cmp(&a.times).then_with(|| b.secs.cmp(&a.secs)));
    BanBoard {
        rows,
        unattributed,
        cut_short,
        ongoing,
    }
}

async fn forward_read(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "message_read")?;
    let grant = require_grant(app, worker, &params)?;
    let forward_id = params
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let message_id = params
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if forward_id.is_empty() && message_id.is_empty() {
        return Err(ProtoError::new("bad_params", "id or message_id required"));
    }
    let channel = params
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.channel_id)
        .to_string();
    if grant.topic != "init"
        && !grant.channel_id.is_empty()
        && channel != grant.channel_id
        && !grant.allowed_targets.iter().any(|t| t == &channel)
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "forward lookup outside grant channel",
        ));
    }
    let mut attempts: Vec<String> = Vec::new();
    if !message_id.is_empty() {
        attempts.push(format!("native:{message_id}"));
    }
    if !forward_id.is_empty() {
        attempts.push(forward_id.clone());
    }
    let mut last_error = String::new();
    let mut value: Option<Value> = None;
    for id in attempts {
        let mut body = json!({ "id": id });
        if !channel.is_empty() && id.starts_with("native:") {
            body["channel_id"] = json!(channel);
        } else if !channel.is_empty() {
            body["channel_id"] = json!(channel);
        }
        match app
            .satori
            .call_api(&grant.login_id, "internal/get_forward", body)
            .await
        {
            Ok(found) => {
                value = Some(found);
                break;
            }
            Err(error) => last_error = error.message,
        }
    }
    let Some(value) = value else {
        return Err(ProtoError::new(
            "action_failed",
            if last_error.is_empty() {
                "forward read failed".into()
            } else {
                last_error
            },
        ));
    };
    let mut nodes = Vec::new();
    for item in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let raw_content = item.get("content").and_then(Value::as_str).unwrap_or("");
        let (text, segments, reply_to) = crate::satori::parse_content(raw_content);
        if text.is_empty() && !segments.as_array().is_some_and(|items| !items.is_empty()) {
            continue;
        }
        let id = item
            .get("id")
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();
        let user = item
            .get("user")
            .cloned()
            .or_else(|| item.get("author").cloned())
            .unwrap_or(Value::Null);
        let created = item
            .get("created_at")
            .and_then(Value::as_i64)
            .or_else(|| item.get("time").and_then(Value::as_i64))
            .unwrap_or(0);
        nodes.push(json!({
            "message_id": id,
            "user": user,
            "time": created,
            "text": text,
            "segments": segments,
            "reply_to": reply_to,
        }));
    }
    Ok(json!({ "ok": true, "nodes": nodes }))
}

async fn message_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "message_read")?;
    let grant = require_grant(app, worker, &params)?;
    let message_id = params
        .get("message_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "message_id required"))?;
    let channel = params
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.channel_id);
    if grant.topic != "init"
        && !grant.channel_id.is_empty()
        && channel != grant.channel_id
        && !grant.allowed_targets.iter().any(|t| t == channel)
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "message lookup outside grant channel",
        ));
    }
    let mut body = json!({"message_id": message_id});
    if !channel.is_empty() {
        body["channel_id"] = json!(channel);
    }
    match app
        .satori
        .call_api(&grant.login_id, "message.get", body)
        .await
    {
        Ok(value) => {
            let message = if let Some(arr) = value.as_array() {
                arr.first().cloned().unwrap_or(Value::Null)
            } else {
                value.clone()
            };
            let content = message.get("content").and_then(Value::as_str).unwrap_or("");
            let (text, segments, reply_to) = crate::satori::parse_content(content);
            Ok(
                json!({"message": message, "text": text, "segments": segments, "reply_to": reply_to}),
            )
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

async fn member_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "member_read")?;
    let grant = require_grant(app, worker, &params)?;
    let group_id = params
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| grant.group_id.clone())
        .ok_or_else(|| ProtoError::new("bad_params", "group_id required"))?;
    let allowed = grant.group_id.as_deref() == Some(group_id.as_str())
        || grant.allowed_targets.iter().any(|t| t == &group_id)
        || worker.manifest.requires_permission("broadcast");
    if !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "member lookup outside grant group",
        ));
    }
    let user_id = params
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "user_id required"))?;
    match app
        .satori
        .call_api(
            &grant.login_id,
            "guild.member.get",
            json!({"guild_id": group_id, "user_id": user_id}),
        )
        .await
    {
        Ok(value) => Ok(json!({"member": value})),
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

fn job_submit(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    crate::jobs::submit_job(app, worker, &grant, &params)
}

fn job_get(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("job_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "job_id required"))?;
    let Some(job) = crate::jobs::get_job(app, id) else {
        return Err(ProtoError::new("not_found", format!("job {id} not found")));
    };
    if job.get("feature").and_then(Value::as_str) != Some(worker.feature.as_str()) {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "job belongs to another feature",
        ));
    }
    Ok(job)
}

fn job_cancel(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("job_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "job_id required"))?;
    let Some(job) = crate::jobs::get_job(app, id) else {
        return Err(ProtoError::new("not_found", format!("job {id} not found")));
    };
    if job.get("feature").and_then(Value::as_str) != Some(worker.feature.as_str()) {
        return Err(ProtoError::new(
            "cross_scope_denied",
            "job belongs to another feature",
        ));
    }
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("cancelled by plugin");
    crate::jobs::cancel_job(app, id, reason)
}

fn job_cancel_op(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let op_key = params
        .get("op_key")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "op_key required"))?;
    let reason = params
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("cancelled by plugin");
    let cancelled = crate::jobs::cancel_jobs_by_op(app, &worker.feature, op_key, reason);
    Ok(json!({"ok": true, "cancelled": cancelled, "count": cancelled.len()}))
}

fn job_update(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    crate::jobs::update_job(app, worker, &grant, &params)
}

/// 把智能体/插件发起的 Satori 调用转发给当前账号的实现端。
///
/// 读方法只要求 satori_read；写与管理方法要求 group_action。参数里的群/频道必须落在
/// 本次调用授权范围内，跨账号或跨群要求 broadcast。未知方法一律拒绝，避免把宿主变成
/// 任意协议跳板。
async fn satori_api(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let grant = require_grant(app, worker, &params)?;
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "method required"))?;
    let args = params.get("params").cloned().unwrap_or_else(|| json!({}));
    let class = satori_method_class(method, &args)?;
    if class == "read" {
        require_perm(worker, "satori_read")?;
    } else {
        require_perm(worker, "group_action")?;
    }
    let broadcast = worker.manifest.requires_permission("broadcast");
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let req_adapter = params.get("adapter").and_then(Value::as_str).unwrap_or("");
    let login_id = if let Some(login) = req_login {
        let conn = app.satori.lookup_connection(login).ok_or_else(|| {
            ProtoError::new("not_connected", format!("login {login} not connected"))
        })?;
        if !broadcast && !grant.login_id.is_empty() && conn.login_id != grant.login_id {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "satori_api login outside grant",
            ));
        }
        conn.login_id.clone()
    } else if let Some(platform) = req_platform {
        let conn = app
            .satori
            .resolve_connection(platform, req_adapter, "")
            .map_err(|(code, message)| ProtoError::new(code, message))?;
        if !broadcast && !grant.login_id.is_empty() && conn.login_id != grant.login_id {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "satori_api platform outside grant",
            ));
        }
        conn.login_id.clone()
    } else {
        if grant.login_id.is_empty() {
            return Err(ProtoError::new(
                "bad_params",
                "satori_api needs login context",
            ));
        }
        grant.login_id.clone()
    };
    // 授权范围：显式给出的群/频道必须落在当前会话、授权目标或 broadcast 内。
    let allowed_gid = |gid: &str| -> bool {
        broadcast
            || grant.group_id.as_deref() == Some(gid)
            || grant.allowed_targets.iter().any(|t| t == gid)
    };
    let obj = args
        .as_object()
        .ok_or_else(|| ProtoError::new("bad_params", "params must be an object"))?;
    for key in ["guild_id", "group_id"] {
        if let Some(gid) = obj
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            if !allowed_gid(gid) {
                return Err(ProtoError::new(
                    "cross_group_denied",
                    "satori_api target group outside grant",
                ));
            }
        }
    }
    if let Some(ch) = obj
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let same = ch == grant.channel_id
            || grant.group_id.as_deref() == Some(ch)
            || (grant.group_id.is_none()
                && crate::receipts::strip_private_prefix(ch)
                    == crate::receipts::strip_private_prefix(&grant.channel_id));
        if !allowed_gid(ch) && !same && !(grant.topic == "init" && grant.channel_id.is_empty()) {
            return Err(ProtoError::new(
                "cross_scope_denied",
                "satori_api channel outside grant",
            ));
        }
    }
    let record_args = if class == "write" {
        Some(args.clone())
    } else {
        None
    };
    match app.satori.call_api(&login_id, method, args).await {
        Ok(value) => {
            if let Some(args) = record_args.as_ref() {
                record_satori_action(app, &grant, &login_id, method, args);
            }
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

fn record_satori_action(app: &Arc<App>, grant: &Grant, login_id: &str, method: &str, args: &Value) {
    let bare = method.strip_prefix("internal/").unwrap_or(method);
    let gid = args
        .get("guild_id")
        .or_else(|| args.get("group_id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let uid = args.get("user_id").and_then(Value::as_str).unwrap_or("");
    let mut scoped = grant.clone();
    scoped.login_id = login_id.to_string();
    match bare {
        "guild.member.kick" | "group_kick" => {
            let permanent = args
                .get("permanent")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            crate::eventlog::action(
                app,
                &scoped,
                gid,
                "action.kick",
                uid,
                "",
                json!({"permanent": permanent}),
            );
        }
        "guild.member.mute" | "group_mute" => {
            let ms = args.get("duration").and_then(Value::as_i64).unwrap_or(0);
            crate::eventlog::action(
                app,
                &scoped,
                gid,
                "action.mute",
                uid,
                "",
                json!({"duration_ms": ms}),
            );
        }
        "special_title" => {
            let title = args.get("title").and_then(Value::as_str).unwrap_or("");
            let topic = if title.trim().is_empty() {
                "action.title_clear"
            } else {
                "action.title"
            };
            crate::eventlog::action(app, &scoped, gid, topic, uid, title, json!({}));
        }
        "message.delete" => {
            let group = args.get("group_id").and_then(Value::as_str).unwrap_or(gid);
            let mid = args.get("message_id").cloned().unwrap_or(Value::Null);
            crate::eventlog::action(
                app,
                &scoped,
                group,
                "action.recall",
                "",
                "",
                json!({"message_id": mid}),
            );
        }
        "group_quit" => {
            crate::eventlog::action(app, &scoped, gid, "action.group_quit", "", "", json!({}));
        }
        "guild.member.approve" | "guild.approve" => {
            let approve = args.get("approve").and_then(Value::as_bool).unwrap_or(true);
            crate::eventlog::action(
                app,
                &scoped,
                gid,
                if approve {
                    "action.member_approve"
                } else {
                    "action.member_reject"
                },
                uid,
                "",
                json!({}),
            );
        }
        _ => {}
    }
}

fn satori_method_class(method: &str, args: &Value) -> Result<&'static str, ProtoError> {
    let bare = method.strip_prefix("internal/").unwrap_or(method);
    const READ: &[&str] = &[
        "guild.get",
        "guild.list",
        "guild.member.get",
        "guild.member.list",
        "guild.member.role.list",
        "guild.role.list",
        "guild.role.get",
        "friend.list",
        "friend.get",
        "user.get",
        "login.get",
        "channel.get",
        "channel.list",
        "message.get",
        "message.list",
        "reaction.list",
        "get_forward",
        "reaction_summary",
        "title_display",
        "title_list",
        "group_identity_list",
        "group_member_card",
        "group_profile_card",
        "group_detail",
        "group_join_info",
        "group_join_noverify",
        "group_file_list",
        "group_file_search",
        "group_file_get",
        "group_file_count",
        "group_essence_list",
        "group_essence_latest",
        "group_essence_cached",
        "group_bulletin_get",
        "group_honor",
        "group_honors",
        "group_shut_up_list",
        "group_remark",
        "group_join_link",
        "group_ext_list",
        "group_member_level",
        "chat_screenshot",
        "message_search",
        "message_context",
        "voice_to_text",
        "request_list",
        "search_probe",
        "status",
        "version",
        "capabilities",
        "compat",
        "stealth",
        "at_all_quota",
        "fav_emoji_list",
        "custom_face_list",
        "contact_card",
        "online_file_list",
        "temp_chat_info",
        "user_detail",
        "user_detail_by_uin",
        "user_simple_info",
        "user_info",
        "user_profile",
        "friend_remark_get",
        "message_abstract",
        "image_ocr",
        "ocr_data",
        "ocr_by_aio",
        "pskey",
        "group_files",
    ];
    if READ.contains(&method) || READ.contains(&bare) {
        if bare == "title_display" && (args.get("show").is_some() || args.get("enable").is_some()) {
            return Ok("write");
        }
        return Ok("read");
    }
    const WRITE: &[&str] = &[
        "message.create",
        "message.delete",
        "reaction.create",
        "reaction.delete",
        "channel.mute",
        "channel.update",
        "guild.update",
        "friend.delete",
        "friend.approve",
        "guild.approve",
        "guild.member.approve",
        "guild.member.kick",
        "guild.member.mute",
        "guild.member.role.set",
        "guild.member.role.unset",
        "special_title",
        "title_display",
        "title_wear",
        "essence",
        "card",
        "invite",
        "poke",
        "reaction_clear",
        "message_forward",
        "dice",
        "rps",
        "honor_display",
        "sign",
        "identity_title_info",
        "identity_level_info",
        "identity_level_names",
        "group_remark",
        "group_quit",
        "group_join",
        "group_bulletin_publish",
        "group_bulletin_delete",
        "group_file_folder_create",
        "group_file_folder_delete",
        "group_file_folder_rename",
        "group_file_delete",
        "group_file_rename",
        "group_file_move",
        "group_file_trans",
        "group_file_download",
        "group_file_upload",
        "group_settings",
        "group_kick",
        "group_mute",
        "group_transfer",
        "group_destroy",
        "group_msg_mask",
        "online_file_refuse",
        "typing",
        "mark_read",
        "mark_read_seq",
        "mark_all_read",
        "click_inline_keyboard",
        "reedit_recall",
        "long_nick",
        "nick",
        "avatar",
        "feed_publish",
        "friend_remark_set",
        "friend_category_add",
        "friend_category_delete",
        "friend_category_rename",
        "friend_category_set",
        "friend_category_set_batch",
        "friend_add",
        "profile_set",
        "online_status",
        "like",
        "friend_block",
        "session_top",
        "clean_cache",
        "restart",
    ];
    if WRITE.contains(&method) || WRITE.contains(&bare) {
        return Ok("write");
    }
    Err(ProtoError::new(
        "unsupported_method",
        format!("satori_api method not allowed: {method}"),
    ))
}

/// acumen_command：把一条 acumen 插件指令当作授权范围内那位用户亲手发进当前会话，
/// 走完整流水线，并收集这一趟插件真正发出的内容（文本/图片/文件）作为回执。
async fn command_proxy(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "command_proxy")?;
    let grant = require_grant(app, worker, &params)?;
    let raw = params
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if raw.is_empty() {
        return Err(ProtoError::new("bad_params", "command required"));
    }
    if raw.chars().count() > 2000 {
        return Err(ProtoError::new("bad_params", "command too long"));
    }
    let as_user = params
        .get("as_user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.actor.user_id);
    let peer = crate::receipts::strip_private_prefix(&grant.channel_id).to_string();
    let private = grant.group_id.is_none();
    if as_user != grant.actor.user_id && !(private && as_user == peer) {
        return Err(ProtoError::new(
            "permission_denied",
            "as_user_id must be the current asker",
        ));
    }
    if grant.channel_id.is_empty() {
        return Err(ProtoError::new(
            "bad_params",
            "command_proxy needs a live conversation context",
        ));
    }
    let index = app.index();
    let mut text = raw.clone();
    if index.parse_command(&text).is_none() {
        let mut found = None;
        for prefix in &index.prefixes {
            if prefix.is_empty() {
                continue;
            }
            let candidate = format!("{prefix}{raw}");
            if index.parse_command(&candidate).is_some() {
                found = Some(candidate);
                break;
            }
        }
        text = found
            .ok_or_else(|| ProtoError::new("bad_params", format!("未识别的 acumen 指令：{raw}")))?;
    }
    let message_id = {
        let rows = if let Some(group) = grant.group_id.as_deref().filter(|s| !s.is_empty()) {
            app.db.query("SELECT message_id FROM messages WHERE group_id = ? AND message_id != '' ORDER BY timestamp DESC, id DESC LIMIT 1", &[SqlVal::Text(group.to_string())])
        } else {
            app.db.query("SELECT message_id FROM messages WHERE channel_id = ? AND message_id != '' ORDER BY timestamp DESC, id DESC LIMIT 1", &[SqlVal::Text(grant.channel_id.clone())])
        };
        rows.ok()
            .and_then(|r| {
                r.first()
                    .and_then(|row| row.first())
                    .map(|v| v.as_str().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| format!("acumen-command-{}", crate::util::now_ms()))
    };
    let mut raw_payload = json!({
        "id": message_id, "type": "message-created", "platform": grant.platform, "self_id": grant.self_id,
        "timestamp": crate::util::now_ms(),
        "message": {"id": message_id, "content": text, "channel": {"id": grant.channel_id, "type": if private { 1 } else { 0 }}},
        "channel": {"id": grant.channel_id, "type": if private { 1 } else { 0 }},
        "user": {"id": as_user},
    });
    if let Some(group) = grant.group_id.as_deref().filter(|s| !s.is_empty()) {
        raw_payload["guild"] = json!({"id": group});
        raw_payload["message"]["guild"] = json!({"id": group});
        if !grant.login_id.is_empty() {
            if let Ok(member) = app
                .satori
                .call_api(
                    &grant.login_id,
                    "guild.member.get",
                    json!({"guild_id": group, "user_id": as_user}),
                )
                .await
            {
                raw_payload["member"] = member;
                if let Some(roles) = raw_payload
                    .pointer("/member/roles")
                    .and_then(Value::as_array)
                    .cloned()
                {
                    raw_payload["message"]["member"] =
                        json!({"user": {"id": as_user}, "roles": roles});
                }
            }
        }
    }
    let event_id = format!("proxy:{}:{}", worker.feature, crate::util::random_hex(8));
    let reply_to = params
        .get("reply_to")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let event = crate::event::InboundEvent {
        topic: "message.created".into(),
        event_id: event_id.clone(),
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(),
        channel_id: grant.channel_id.clone(),
        group_id: grant.group_id.clone(),
        user_id: as_user.to_string(),
        message_id: message_id.clone(),
        text: text.clone(),
        reply_to: reply_to.clone(),
        segments: json!([{"type": "text", "data": {"text": text}}]),
        raw: raw_payload,
        timestamp: crate::util::now_secs(),
        received_at: crate::util::now_ms(),
        is_self: false,
        actor: Some(acumen_sdk::Actor {
            user_id: as_user.to_string(),
            login_id: grant.login_id.clone(),
            platform: grant.platform.clone(),
            channel_id: grant.channel_id.clone(),
            group_id: grant.group_id.clone(),
            on_behalf_of: None,
            call_chain: vec![format!("proxy:{}", worker.feature)],
        }),
        call_chain: vec![format!("proxy:{}", worker.feature)],
        skip_features: vec![worker.feature.clone()],
    };
    let outcome =
        tokio::time::timeout(Duration::from_secs(30), app.clone().process_event(event)).await;
    let action = match outcome {
        Ok(result) => match result.action {
            acumen_sdk::EventAction::Continue => "continue",
            acumen_sdk::EventAction::Consume => "consume",
            acumen_sdk::EventAction::Stop => "stop",
        },
        Err(_) => {
            return Ok(
                json!({"ok": false, "error": "指令执行超时（插件可能仍在处理）", "sent": sent_records(app, &event_id)}),
            );
        }
    };
    let sent = sent_records(app, &event_id);
    Ok(json!({"ok": true, "action": action, "sent": sent}))
}

fn sent_records(app: &Arc<App>, event_id: &str) -> Vec<Value> {
    app.outbound_for_event(event_id)
        .into_iter()
        .map(|r| {
            json!({
                "kind": r.kind, "text": r.text, "message_ids": r.message_ids,
                "channel_id": r.channel_id, "group_id": r.group_id, "feature": r.feature,
            })
        })
        .collect()
}

/// 给智能体/管理工具用的插件管理接口：查看状态与配置（密钥脱敏）、启停、改配置、恢复默认。
/// 需要 package 声明 plugin_admin 权限；能否对谁开放由调用插件（如 oai 的 admins）判断。
async fn plugin_admin(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "plugin_admin")?;
    let _grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let state = app.state.read().unwrap().clone();
    let config = app.config.read().unwrap().clone();
    let find_pkg = |name: &str| -> Option<(String, crate::pkg::InstalledPackage)> {
        let key = name.trim().to_ascii_lowercase();
        for (id, pkg) in &state.packages {
            let feature = pkg
                .manifest
                .feature_ids()
                .into_iter()
                .next()
                .unwrap_or_default();
            if id.eq_ignore_ascii_case(&key)
                || feature.eq_ignore_ascii_case(&key)
                || pkg.manifest.id.eq_ignore_ascii_case(&key)
                || pkg.manifest.display_name.eq_ignore_ascii_case(name.trim())
            {
                return Some((feature, pkg.clone()));
            }
        }
        None
    };
    let feature_config = |feature: &str| -> Value {
        let table = config.plugin_table(feature);
        crate::index::toml_to_json(&toml::Value::Table(table))
    };
    match action {
        "list" => {
            let filter = params
                .get("filter")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let mut plugins = Vec::new();
            let mut entries: Vec<(String, crate::pkg::InstalledPackage)> = state
                .packages
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (_id, pkg) in entries {
                let feature = pkg
                    .manifest
                    .feature_ids()
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let enabled = config
                    .plugins
                    .get(&feature)
                    .and_then(|v| v.as_table())
                    .and_then(|t| t.get("enabled"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if filter == "on" && !enabled {
                    continue;
                }
                if filter == "off" && enabled {
                    continue;
                }
                if !filter.is_empty() && filter != "on" && filter != "off" {
                    let hay = format!(
                        "{} {} {} {}",
                        pkg.manifest.id, feature, pkg.manifest.display_name, pkg.manifest.summary
                    )
                    .to_lowercase();
                    if !hay.contains(&filter) {
                        continue;
                    }
                }
                plugins.push(json!({
                    "id": pkg.manifest.id, "feature": feature, "name": pkg.manifest.display_name,
                    "enabled": enabled, "version": pkg.manifest.version, "epoch": pkg.manifest.version_epoch,
                    "summary": pkg.manifest.summary,
                }));
            }
            Ok(json!({"ok": true, "plugins": plugins}))
        }
        "show" | "defaults" | "diff" => {
            let name = params.get("plugin").and_then(Value::as_str).unwrap_or("");
            let Some((feature, pkg)) = find_pkg(name) else {
                return Err(ProtoError::new("not_found", format!("未找到插件：{name}")));
            };
            let defaults = acumen_proto::schema_defaults(&pkg.manifest.config);
            let current = feature_config(&feature);
            let mut value = if action == "defaults" {
                defaults.clone()
            } else if action == "diff" {
                let cur = feature_config(&feature);
                let mut out = serde_json::Map::new();
                if let (Some(c), Some(d)) = (cur.as_object(), defaults.as_object()) {
                    for (k, dv) in d {
                        let cv = c.get(k).cloned().unwrap_or(Value::Null);
                        if &cv != dv {
                            out.insert(k.clone(), json!({"current": acumen_proto::redact_value(&pkg.manifest.config, &Value::Object([(k.clone(), cv)].into_iter().collect())).get(k), "default": dv}));
                        }
                    }
                }
                Value::Object(out)
            } else {
                current.clone()
            };
            if let Some(path) = params
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mut cur = value;
                for seg in path.split('.') {
                    let Some(next) = cur.get(seg).cloned() else {
                        return Err(ProtoError::new(
                            "not_found",
                            format!("配置路径不存在：{path}"),
                        ));
                    };
                    cur = next;
                }
                value = cur;
            }
            let shown = if action == "show" {
                acumen_proto::redact_value(&pkg.manifest.config, &value)
            } else {
                value
            };
            Ok(
                json!({"ok": true, "plugin": feature, "name": pkg.manifest.display_name, "config": shown}),
            )
        }
        "status" => {
            let enabled = config
                .plugins
                .iter()
                .filter(|(_, v)| {
                    v.as_table()
                        .and_then(|t| t.get("enabled"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true)
                })
                .count();
            Ok(
                json!({"ok": true, "version": env!("CARGO_PKG_VERSION"), "packages": state.packages.len(), "enabled": enabled,
                "uptime_seconds": crate::util::now_secs() - app.started_at as i64, "host_sha256": app.host_sha256}),
            )
        }
        "enable" | "disable" => {
            let on = action == "enable";
            let names = params
                .get("plugins")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let single = params
                .get("plugin")
                .and_then(Value::as_str)
                .map(|s| vec![json!(s)])
                .unwrap_or_default();
            let mut results = Vec::new();
            for item in names.iter().chain(single.iter()) {
                let Some(name) = item.as_str() else {
                    continue;
                };
                let Some((feature, _pkg)) = find_pkg(name) else {
                    results.push(json!({"plugin": name, "ok": false, "error": "未找到插件"}));
                    continue;
                };
                if !on && (feature == "oai" || feature == worker.feature) {
                    results.push(json!({"plugin": feature, "ok": false, "error": "不能通过智能体停用 oai 或自身"}));
                    continue;
                }
                match app.set_feature_enabled(&feature, on).await {
                    Ok(()) => results.push(json!({"plugin": feature, "ok": true, "enabled": on})),
                    Err(e) => results.push(json!({"plugin": feature, "ok": false, "error": e})),
                }
            }
            Ok(
                json!({"ok": results.iter().all(|r| r.get("ok").and_then(Value::as_bool) == Some(true)), "results": results}),
            )
        }
        "set" => {
            let name = params.get("plugin").and_then(Value::as_str).unwrap_or("");
            let Some((feature, pkg)) = find_pkg(name) else {
                return Err(ProtoError::new("not_found", format!("未找到插件：{name}")));
            };
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if path.is_empty() {
                return Err(ProtoError::new("bad_params", "set 需要 path"));
            }
            let low = path.to_ascii_lowercase();
            if (feature == "oai"
                && (low.starts_with("providers")
                    || low.starts_with("search.backends")
                    || low.starts_with("api_key")
                    || low.starts_with("deepseek")))
                || acumen_proto::secret_like_key(low.rsplit('.').next().unwrap_or(&low))
            {
                return Err(ProtoError::new(
                    "permission_denied",
                    "凭据、供应商与搜索后端配置不通过该入口修改",
                ));
            }
            let raw_value = params.get("value").cloned().unwrap_or(Value::Null);
            let top = path.split('.').next().unwrap_or(path);
            let string_field = pkg.manifest.config.iter().any(|f| {
                f.key == top && matches!(f.kind.as_str(), "string" | "secret" | "text" | "enum")
            });
            let value = match raw_value {
                Value::String(text) => {
                    if string_field {
                        Value::String(text)
                    } else {
                        serde_json::from_str(&text).unwrap_or(Value::String(text))
                    }
                }
                other => other,
            };
            let mut incoming = Value::Object(serde_json::Map::new());
            let segs: Vec<&str> = path.split('.').collect();
            let mut leaf = value;
            // 逐层反向套成对象；数组下标形式如 list.0 暂不支持，直接整体替换顶层即可。
            for seg in segs.iter().rev() {
                let mut map = serde_json::Map::new();
                map.insert((*seg).to_string(), leaf);
                leaf = Value::Object(map);
            }
            incoming = leaf;
            let report = app
                .update_plugin_config(&feature, incoming)
                .await
                .map_err(|e| ProtoError::new("config_failed", e))?;
            Ok(
                json!({"ok": report.ok, "plugin": feature, "path": path, "errors": report.errors, "warnings": report.warnings}),
            )
        }
        "reset" => {
            let name = params.get("plugin").and_then(Value::as_str).unwrap_or("");
            let Some((feature, pkg)) = find_pkg(name) else {
                return Err(ProtoError::new("not_found", format!("未找到插件：{name}")));
            };
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if path.is_empty() && matches!(feature.as_str(), "oai" | "ambient") {
                return Err(ProtoError::new(
                    "bad_params",
                    "该插件不能整份复位，请指明要复位哪一项（path）",
                ));
            }
            let defaults = acumen_proto::schema_defaults(&pkg.manifest.config);
            let incoming = if path.is_empty() {
                let mut m = defaults.as_object().cloned().unwrap_or_default();
                m.retain(|k, _| !acumen_proto::secret_like_key(k));
                Value::Object(m)
            } else {
                let top = path.split('.').next().unwrap_or(path);
                match defaults.get(top) {
                    Some(v) => {
                        let mut map = serde_json::Map::new();
                        map.insert(path.to_string(), v.clone());
                        Value::Object(map)
                    }
                    None => return Err(ProtoError::new("bad_params", "该配置项没有默认值")),
                }
            };
            let report = app
                .update_plugin_config(&feature, incoming)
                .await
                .map_err(|e| ProtoError::new("config_failed", e))?;
            Ok(json!({"ok": report.ok, "plugin": feature, "path": path, "errors": report.errors}))
        }
        "restart" => {
            Ok(json!({"ok": false, "error": "重启请通过本机控制台或 CLI 操作（acumen restart）"}))
        }
        other => Err(ProtoError::new(
            "bad_params",
            format!("未知插件管理动作：{other}"),
        )),
    }
}

fn log_service(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let level = params
        .get("level")
        .and_then(Value::as_str)
        .unwrap_or("info");
    let message = params.get("message").and_then(Value::as_str).unwrap_or("");
    append_log(
        &app.instance.logs_dir(),
        &worker.feature,
        &format!("{level}: {message}"),
    );
    Ok(json!({"ok": true}))
}
