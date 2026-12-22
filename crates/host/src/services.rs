use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::{append_log, Worker};
use acumen_proto::ProtoError;
use serde_json::{json, Value};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

fn require_grant(app: &Arc<App>, worker: &Arc<Worker>, params: &Value) -> Result<Grant, ProtoError> {
    let token = params.get("token").and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_token", "missing invocation token"))?;
    let grant = app.grant(token).ok_or_else(|| ProtoError::new("stale_token", "invocation token expired or revoked"))?;
    if grant.feature != worker.feature || grant.worker_id != worker.worker_id || grant.generation != worker.generation {
        return Err(ProtoError::new("stale_token", "token does not belong to this worker generation"));
    }
    if worker.revoked.load(Ordering::Relaxed) || !app.supervisor.is_active(&worker.feature, worker.worker_id) {
        return Err(ProtoError::new("stale_token", "worker generation is no longer active"));
    }
    Ok(grant)
}

fn require_perm(worker: &Arc<Worker>, perm: &str) -> Result<(), ProtoError> {
    if worker.manifest.requires_permission(perm) {
        Ok(())
    } else {
        Err(ProtoError::new("permission_denied", format!("package did not declare permission {perm}")))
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
        "send_message" => send_message(app, worker, params, deadline_ms).await,
        "recall_message" => recall_message(app, worker, params).await,
        "group_action" => group_action(app, worker, params).await,
        "history_query" => history_query(app, worker, params),
        "kv_get" => kv_get(app, worker, params),
        "kv_set" => kv_set(app, worker, params),
        "kv_del" => kv_del(app, worker, params),
        "schedule_set" => schedule_set(app, worker, params),
        "schedule_cancel" => schedule_cancel(app, worker, params),
        "http_get" => http_get(app, worker, params).await,
        "matcher_wait" => matcher_wait(app, worker, params).await,
        "resource_open" => resource_open(app, worker, params),
        "resource_read" => resource_read(app, worker, params),
        "resource_close" => resource_close(app, worker, params),
        "log" => log_service(app, worker, params),
        other => Err(ProtoError::new("unknown_method", format!("unknown service method {other}"))),
    };
    result
}

fn receipt_to_json(receipt_id: &str, op_id: &str, status: &str, channel_id: &str, login_id: &str, platform: &str, message_ids: &str, detail: &str) -> Value {
    let ids: Vec<String> = serde_json::from_str(message_ids).unwrap_or_default();
    json!({
        "receipt_id": receipt_id, "op_id": op_id, "status": status,
        "channel_id": channel_id, "login_id": login_id, "platform": platform,
        "message_ids": ids, "detail": detail,
    })
}

fn find_receipt(app: &App, op_id: &str) -> Option<Value> {
    let rows = app.db.query(
        "SELECT receipt_id, op_id, status, channel_id, login_id, platform, message_ids, detail FROM receipts WHERE op_id = ? LIMIT 1",
        &[SqlVal::Text(op_id.to_string())],
    ).ok()?;
    let row = rows.first()?;
    if row.len() < 8 { return None; }
    Some(receipt_to_json(row[0].as_str(), row[1].as_str(), row[2].as_str(), row[3].as_str(), row[4].as_str(), row[5].as_str(), row[6].as_str(), row[7].as_str()))
}

async fn send_message(app: &Arc<App>, worker: &Arc<Worker>, params: Value, _deadline_ms: u64) -> Result<Value, ProtoError> {
    require_perm(worker, "send_message")?;
    let grant = require_grant(app, worker, &params)?;
    let text = params.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    if text.trim().is_empty() || text.chars().count() > 8000 {
        return Err(ProtoError::new("bad_params", "text must be 1..=8000 chars"));
    }
    let requested = params.get("channel_id").and_then(Value::as_str).filter(|s| !s.is_empty());
    let channel = requested.unwrap_or(&grant.channel_id).to_string();
    if channel != grant.channel_id && !grant.allowed_targets.iter().any(|t| t == &channel) {
        return Err(ProtoError::new("cross_channel_denied", "target channel is outside this invocation grant"));
    }
    let reply_to = params.get("reply_to").and_then(Value::as_str).map(str::to_string);
    let op_id = params.get("op_id").and_then(Value::as_str).unwrap_or("").to_string();
    if !op_id.is_empty() {
        if let Some(existing) = find_receipt(app, &op_id) {
            return Ok(existing);
        }
    }
    let receipt_id = format!("rc-{}", crate::util::random_hex(10));
    let same_channel = channel == grant.channel_id;
    let group_id = if same_channel { grant.group_id.clone() } else { None };
    let user_id = if group_id.is_some() {
        None
    } else if same_channel {
        Some(grant.actor.user_id.clone())
    } else {
        Some(channel.clone())
    };
    let actor_json = serde_json::to_string(&grant.actor).unwrap_or_default();
    let chain_json = serde_json::to_string(&grant.actor.call_chain).unwrap_or_default();
    let now = crate::util::now_secs();
    app.db.execute(
        "INSERT INTO receipts(receipt_id, op_id, plugin_id, feature, generation, channel_id, group_id, login_id, platform, actor, call_chain, status, message_ids, detail, created_at, updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        &[
            SqlVal::Text(receipt_id.clone()), SqlVal::Text(op_id.clone()), SqlVal::Text(worker.package_id.clone()),
            SqlVal::Text(worker.feature.clone()), SqlVal::Int(worker.generation as i64), SqlVal::Text(channel.clone()),
            SqlVal::Text(group_id.clone().unwrap_or_default()), SqlVal::Text(grant.login_id.clone()), SqlVal::Text(grant.platform.clone()),
            SqlVal::Text(actor_json), SqlVal::Text(chain_json), SqlVal::Text("pending".into()),
            SqlVal::Text("[]".into()), SqlVal::Text(String::new()), SqlVal::Int(now), SqlVal::Int(now),
        ],
    ).map_err(|e| ProtoError::new("db", e))?;
    match app.satori.send(&grant, &channel, group_id.as_deref(), user_id.as_deref(), &text, reply_to.as_deref()).await {
        Ok(ids) => {
            let ids_json = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into());
            let now = crate::util::now_secs();
            app.db.execute(
                "UPDATE receipts SET status='sent', message_ids=?, detail='', updated_at=? WHERE receipt_id=?",
                &[SqlVal::Text(ids_json.clone()), SqlVal::Int(now), SqlVal::Text(receipt_id.clone())],
            ).map_err(|e| ProtoError::new("db", e))?;
            Ok(receipt_to_json(&receipt_id, &op_id, "sent", &channel, &grant.login_id, &grant.platform, &ids_json, ""))
        }
        Err(error) => {
            let status = if error.ambiguous { "unknown" } else { "failed" };
            let now = crate::util::now_secs();
            app.db.execute(
                "UPDATE receipts SET status=?, detail=?, updated_at=? WHERE receipt_id=?",
                &[SqlVal::Text(status.into()), SqlVal::Text(error.message.clone()), SqlVal::Int(now), SqlVal::Text(receipt_id.clone())],
            ).map_err(|e| ProtoError::new("db", e))?;
            let code = if error.ambiguous { "send_unknown" } else { "send_failed" };
            Err(ProtoError::new(code, error.message))
        }
    }
}

async fn recall_message(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "recall_message")?;
    let grant = require_grant(app, worker, &params)?;
    let message_id = params.get("message_id").and_then(Value::as_str).unwrap_or("");
    if message_id.is_empty() {
        return Err(ProtoError::new("bad_params", "message_id required"));
    }
    let result = app.satori.call_api(&grant.login_id, "message.delete", json!({
        "message_id": message_id, "channel_id": grant.channel_id, "group_id": grant.group_id,
    })).await;
    match result {
        Ok(value) => {
            let detail = json!({"action": "recall", "message_id": message_id, "actor": grant.actor}).to_string();
            let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
                SqlVal::Int(crate::util::now_secs()), SqlVal::Text(grant.actor.user_id.clone()),
                SqlVal::Text("recall".into()), SqlVal::Text(detail),
            ]);
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(if error.ambiguous { "action_unknown" } else { "action_failed" }, error.message)),
    }
}

async fn group_action(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "group_action")?;
    let grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let group_id = params.get("group_id").and_then(Value::as_str).unwrap_or("");
    let allowed = grant.group_id.as_deref() == Some(group_id)
        || grant.allowed_targets.iter().any(|t| t == group_id);
    if group_id.is_empty() || !allowed {
        return Err(ProtoError::new("cross_group_denied", "action target is outside this invocation grant"));
    }
    let user_id = params.get("user_id").and_then(Value::as_str).unwrap_or("");
    if user_id.is_empty() {
        return Err(ProtoError::new("bad_params", "user_id required"));
    }
    let op_id = params.get("op_id").and_then(Value::as_str).unwrap_or("").to_string();
    if !op_id.is_empty() {
        let key = format!("action:{op_id}");
        if let Ok(rows) = app.db.query("SELECT value FROM meta WHERE key = ?", &[SqlVal::Text(key)]) {
            if let Some(v) = rows.first().and_then(|r| r.first()).map(|v| v.as_str().to_string()) {
                return Ok(serde_json::from_str(&v).unwrap_or_else(|_| json!({"ok": true, "replayed": true})));
            }
        }
    }
    let (method, body) = match action {
        "kick" => ("guild.member.kick", json!({"guild_id": group_id, "user_id": user_id, "permanent": false})),
        "mute" => {
            let minutes = params.get("minutes").and_then(Value::as_u64).unwrap_or(10).min(43200);
            ("guild.member.mute", json!({"guild_id": group_id, "user_id": user_id, "duration": minutes * 60 * 1000}))
        }
        other => return Err(ProtoError::new("bad_params", format!("unsupported group action {other}"))),
    };
    match app.satori.call_api(&grant.login_id, method, body).await {
        Ok(value) => {
            let detail = json!({"action": action, "group_id": group_id, "user_id": user_id, "actor": grant.actor, "result": value}).to_string();
            let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
                SqlVal::Int(crate::util::now_secs()), SqlVal::Text(grant.actor.user_id.clone()),
                SqlVal::Text(action.to_string()), SqlVal::Text(detail),
            ]);
            if !op_id.is_empty() {
                let saved = json!({"ok": true, "result": value}).to_string();
                let _ = app.db.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?, ?)", &[SqlVal::Text(format!("action:{op_id}")), SqlVal::Text(saved)]);
            }
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(if error.ambiguous { "action_unknown" } else { "action_failed" }, error.message)),
    }
}

fn history_query(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "history_read")?;
    let grant = require_grant(app, worker, &params)?;
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 200);
    let mut sql = String::from("SELECT event_id, platform, login_id, channel_id, group_id, user_id, message_id, text, timestamp, received_at FROM messages WHERE 1=1");
    let mut args: Vec<SqlVal> = Vec::new();
    if let Some(group) = &grant.group_id {
        if let Some(req) = params.get("group_id").and_then(Value::as_str) {
            if req != group { return Err(ProtoError::new("cross_scope_denied", "history query outside grant group")); }
        }
        sql.push_str(" AND group_id = ?");
        args.push(SqlVal::Text(group.clone()));
    } else {
        let req = params.get("channel_id").and_then(Value::as_str).unwrap_or(&grant.channel_id);
        if req != grant.channel_id { return Err(ProtoError::new("cross_scope_denied", "history query outside grant channel")); }
        sql.push_str(" AND channel_id = ?");
        args.push(SqlVal::Text(grant.channel_id.clone()));
    }
    if let Some(user) = params.get("user_id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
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
    sql.push_str(" ORDER BY timestamp ASC, id ASC LIMIT ?");
    args.push(SqlVal::Int(limit as i64));
    let rows = app.db.query(&sql, &args).map_err(|e| ProtoError::new("db", e))?;
    let messages: Vec<Value> = rows.iter().map(|r| json!({
        "event_id": r[0].as_str(), "platform": r[1].as_str(), "login_id": r[2].as_str(),
        "channel_id": r[3].as_str(), "group_id": r[4].as_str(), "user_id": r[5].as_str(),
        "message_id": r[6].as_str(), "text": r[7].as_str(), "timestamp": r[8].as_i64(), "received_at": r[9].as_i64(),
    })).collect();
    Ok(json!({"messages": messages}))
}

fn kv_get(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params.get("key").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    let rows = app.db.query("SELECT value FROM kv WHERE feature = ? AND key = ?", &[
        SqlVal::Text(worker.feature.clone()), SqlVal::Text(key.to_string()),
    ]).map_err(|e| ProtoError::new("db", e))?;
    let value = rows.first().and_then(|r| r.first()).map(|v| serde_json::from_str::<Value>(v.as_str()).unwrap_or(Value::Null)).unwrap_or(Value::Null);
    Ok(json!({"value": value}))
}

fn kv_set(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params.get("key").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    if key.len() > 200 { return Err(ProtoError::new("bad_params", "key too long")); }
    let value = params.get("value").cloned().unwrap_or(Value::Null);
    let encoded = serde_json::to_string(&value).map_err(|e| ProtoError::new("bad_params", e.to_string()))?;
    if encoded.len() > 512 * 1024 { return Err(ProtoError::new("bad_params", "value too large")); }
    app.db.execute(
        "INSERT INTO kv(feature, plugin_id, key, value, updated_at) VALUES(?,?,?,?,?) ON CONFLICT(feature, key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        &[SqlVal::Text(worker.feature.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(key.to_string()), SqlVal::Text(encoded), SqlVal::Int(crate::util::now_secs())],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

fn kv_del(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params.get("key").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    app.db.execute("DELETE FROM kv WHERE feature = ? AND key = ?", &[SqlVal::Text(worker.feature.clone()), SqlVal::Text(key.to_string())])
        .map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

fn schedule_set(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let grant = require_grant(app, worker, &params)?;
    let id = params.get("id").and_then(Value::as_str).filter(|s| !s.is_empty() && s.len() <= 80)
        .ok_or_else(|| ProtoError::new("bad_params", "schedule id required"))?;
    let every = params.get("every_seconds").and_then(Value::as_u64).ok_or_else(|| ProtoError::new("bad_params", "every_seconds required"))?;
    if every < 5 { return Err(ProtoError::new("bad_params", "every_seconds must be >= 5")); }
    let channel = params.get("channel_id").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(&grant.channel_id).to_string();
    if channel.is_empty() {
        return Err(ProtoError::new("bad_params", "channel_id required for schedule"));
    }
    if grant.topic != "init" && channel != grant.channel_id && !grant.allowed_targets.iter().any(|t| t == &channel) {
        return Err(ProtoError::new("cross_channel_denied", "schedule target outside grant"));
    }
    let group_id = params.get("group_id").and_then(Value::as_str).map(str::to_string)
        .or_else(|| if channel == grant.channel_id { grant.group_id.clone() } else { None });
    let mut payload = params.get("payload").cloned().unwrap_or_else(|| json!({}));
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("__group_id".into(), json!(group_id));
        obj.insert("__platform".into(), json!(grant.platform));
        obj.insert("__adapter".into(), json!(grant.adapter));
        obj.insert("__self_id".into(), json!(grant.self_id));
    }
    let payload_text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    let full_id = format!("{}:{}", worker.feature, id);
    let next_run = crate::util::now_secs() + every as i64;
    let now = crate::util::now_secs();
    app.db.execute(
        "INSERT INTO tasks(id, plugin_id, feature, generation, login_id, channel_id, payload, every_seconds, next_run, active, created_at, updated_at) VALUES(?,?,?,?,?,?,?,?,?,1,?,?) ON CONFLICT(id) DO UPDATE SET generation=excluded.generation, login_id=excluded.login_id, channel_id=excluded.channel_id, payload=excluded.payload, every_seconds=excluded.every_seconds, next_run=excluded.next_run, active=1, updated_at=excluded.updated_at",
        &[SqlVal::Text(full_id.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(worker.feature.clone()), SqlVal::Int(worker.generation as i64), SqlVal::Text(grant.login_id.clone()), SqlVal::Text(channel), SqlVal::Text(payload_text), SqlVal::Int(every as i64), SqlVal::Int(next_run), SqlVal::Int(now), SqlVal::Int(now)],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"id": id, "next_run": next_run}))
}

fn schedule_cancel(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let _grant = require_grant(app, worker, &params)?;
    let id = params.get("id").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "schedule id required"))?;
    let full_id = format!("{}:{}", worker.feature, id);
    app.db.execute("DELETE FROM tasks WHERE id = ? AND feature = ?", &[SqlVal::Text(full_id), SqlVal::Text(worker.feature.clone())])
        .map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

fn check_url(raw: &str) -> Result<url::Url, ProtoError> {
    let url = url::Url::parse(raw).map_err(|e| ProtoError::new("bad_params", format!("bad url: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProtoError::new("bad_params", "only http/https allowed"));
    }
    let host = url.host_str().unwrap_or("").to_lowercase();
    if std::env::var("ACUMEN2_ALLOW_PRIVATE_HTTP").ok().as_deref() == Some("1") {
        return Ok(url);
    }
    if host.is_empty() || host == "localhost" || host.ends_with(".local") || host.ends_with(".internal") {
        return Err(ProtoError::new("network_denied", "local host is blocked"));
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        let blocked = match ip {
            std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified(),
            std::net::IpAddr::V6(v6) => v6.is_loopback() || v6.is_unspecified(),
        };
        if blocked {
            return Err(ProtoError::new("network_denied", "private address is blocked"));
        }
    }
    Ok(url)
}

async fn http_get(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "network")?;
    let _grant = require_grant(app, worker, &params)?;
    let raw_url = params.get("url").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "url required"))?;
    let url = check_url(raw_url)?;
    let max_bytes = params.get("max_bytes").and_then(Value::as_u64).unwrap_or(512 * 1024).clamp(1, 2 * 1024 * 1024) as usize;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().map_err(|e| ProtoError::new("http", e.to_string()))?;
    let response = client.get(url.clone()).send().await.map_err(|e| ProtoError::retryable("http", e.to_string()))?;
    let status = response.status().as_u16();
    if let Some(len) = response.content_length() {
        if len > (max_bytes as u64) * 4 {
            return Err(ProtoError::new("too_large", format!("response is {len} bytes")));
        }
    }
    let bytes = response.bytes().await.map_err(|e| ProtoError::retryable("http", e.to_string()))?;
    let truncated = bytes.len() > max_bytes;
    let body = String::from_utf8_lossy(&bytes[..bytes.len().min(max_bytes)]).to_string();
    Ok(json!({"status": status, "body": body, "truncated": truncated, "url": url.as_str()}))
}

async fn matcher_wait(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let grant = require_grant(app, worker, &params)?;
    let timeout_ms = params.get("timeout_ms").and_then(Value::as_u64).unwrap_or(30_000).clamp(100, 300_000);
    let group = params.get("group_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).or_else(|| grant.group_id.clone());
    if grant.group_id.is_some() && group != grant.group_id {
        return Err(ProtoError::new("cross_group_denied", "matcher group outside grant"));
    }
    let user = params.get("user_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let event = app.matcher.wait(group, user, timeout_ms).await;
    Ok(json!({"event": event}))
}

fn resource_open(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    let id = params.get("id").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "resource id required"))?;
    let decl = worker.manifest.resources.iter().find(|r| r.id == id)
        .ok_or_else(|| ProtoError::new("not_found", format!("undeclared resource {id}")))?;
    let path = worker.dir.join(&decl.path);
    let bytes = std::fs::read(&path).map_err(|e| ProtoError::new("io", format!("read resource: {e}")))?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(ProtoError::new("too_large", "resource exceeds 8 MiB"));
    }
    if !decl.sha256.is_empty() && crate::util::sha256_hex(&bytes) != decl.sha256 {
        return Err(ProtoError::new("tampered", "resource digest does not match manifest"));
    }
    let handle = crate::util::random_hex(12);
    let size = bytes.len();
    app.resource_handles.lock().unwrap().insert(handle.clone(), Arc::new(bytes));
    Ok(json!({"handle": handle, "size": size}))
}

fn resource_read(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    let handle = params.get("handle").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "handle required"))?;
    let data = app.resource_handles.lock().unwrap().get(handle).cloned()
        .ok_or_else(|| ProtoError::new("not_found", "resource handle is closed"))?;
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let len = params.get("len").and_then(Value::as_u64).unwrap_or(4096).clamp(1, 65536) as usize;
    if offset > data.len() {
        return Err(ProtoError::new("bad_params", "offset out of range"));
    }
    let end = (offset + len).min(data.len());
    Ok(json!({"offset": offset, "len": end - offset, "eof": end >= data.len(), "data_hex": hex::encode(&data[offset..end])}))
}

fn resource_close(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    if let Some(handle) = params.get("handle").and_then(Value::as_str) {
        app.resource_handles.lock().unwrap().remove(handle);
    }
    Ok(json!({"ok": true}))
}

fn log_service(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let level = params.get("level").and_then(Value::as_str).unwrap_or("info");
    let message = params.get("message").and_then(Value::as_str).unwrap_or("");
    append_log(&app.instance.logs_dir(), &worker.feature, &format!("{level}: {message}"));
    Ok(json!({"ok": true}))
}
