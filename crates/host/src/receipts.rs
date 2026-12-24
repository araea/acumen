use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::Worker;
use crate::util::{now_ms, now_secs, random_hex};
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub const RECEIPT_COLS: &str = "receipt_id, op_id, status, channel_id, login_id, platform, message_ids, detail, text, reply_to, self_id, group_id, idem_key, created_at, updated_at, reconcile_attempts, resolved_at, dismissed_at, feature";

pub fn row_to_json(row: &[SqlVal]) -> Option<Value> {
    if row.len() < 17 {
        return None;
    }
    let ids: Vec<String> = serde_json::from_str(row[6].as_str()).unwrap_or_default();
    Some(json!({
        "receipt_id": row[0].as_str(),
        "op_id": row[1].as_str(),
        "status": row[2].as_str(),
        "channel_id": row[3].as_str(),
        "login_id": row[4].as_str(),
        "platform": row[5].as_str(),
        "message_ids": ids,
        "detail": row[7].as_str(),
        "text": row[8].as_str(),
        "reply_to": row[9].as_str(),
        "self_id": row[10].as_str(),
        "group_id": row[11].as_str(),
        "idem_key": row[12].as_str(),
        "created_at": row[13].as_i64(),
        "updated_at": row[14].as_i64(),
        "reconcile_attempts": row[15].as_i64(),
        "resolved_at": row[16].as_i64(),
        "dismissed_at": if row.len() > 17 { row[17].as_i64() } else { 0 },
        "feature": if row.len() > 18 { row[18].as_str() } else { "" }
    }))
}

pub fn by_id(app: &App, receipt_id: &str) -> Option<Value> {
    let sql = format!("SELECT {RECEIPT_COLS} FROM receipts WHERE receipt_id = ? LIMIT 1");
    let rows = app.db.query(&sql, &[SqlVal::Text(receipt_id.to_string())]).ok()?;
    rows.first().and_then(|r| row_to_json(r))
}

pub fn by_idem(app: &App, idem_key: &str) -> Option<Value> {
    if idem_key.is_empty() {
        return None;
    }
    let sql = format!("SELECT {RECEIPT_COLS} FROM receipts WHERE idem_key = ? ORDER BY created_at DESC, rowid DESC LIMIT 1");
    let rows = app.db.query(&sql, &[SqlVal::Text(idem_key.to_string())]).ok()?;
    rows.first().and_then(|r| row_to_json(r))
}

pub fn by_op_scoped(app: &App, feature: &str, op_id: &str) -> Option<Value> {
    let sql = format!("SELECT {RECEIPT_COLS} FROM receipts WHERE feature = ? AND op_id = ? ORDER BY created_at DESC LIMIT 1");
    let rows = app.db.query(&sql, &[SqlVal::Text(feature.to_string()), SqlVal::Text(op_id.to_string())]).ok()?;
    rows.first().and_then(|r| row_to_json(r))
}

pub fn list(app: &App, status: Option<&str>, limit: usize) -> Vec<Value> {
    list_filtered(app, status, limit, false)
}

pub fn list_filtered(app: &App, status: Option<&str>, limit: usize, include_dismissed: bool) -> Vec<Value> {
    let limit = limit.clamp(1, 500) as i64;
    let rows = match status {
        Some("failed") if !include_dismissed => app.db.query(
            &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE status = 'failed' AND COALESCE(dismissed_at, 0) = 0 ORDER BY created_at DESC LIMIT ?"),
            &[SqlVal::Int(limit)],
        ),
        Some(status) if !status.is_empty() && status != "all" => app.db.query(
            &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE status = ? ORDER BY created_at DESC LIMIT ?"),
            &[SqlVal::Text(status.to_string()), SqlVal::Int(limit)],
        ),
        _ => app.db.query(
            &format!("SELECT {RECEIPT_COLS} FROM receipts ORDER BY created_at DESC LIMIT ?"),
            &[SqlVal::Int(limit)],
        ),
    };
    rows.unwrap_or_default().iter().filter_map(|r| row_to_json(r)).collect()
}

pub fn failed_counts(app: &App) -> (usize, usize) {
    let rows = app.db.query(
        "SELECT COALESCE(SUM(CASE WHEN COALESCE(dismissed_at, 0) = 0 THEN 1 ELSE 0 END), 0), COALESCE(SUM(CASE WHEN COALESCE(dismissed_at, 0) > 0 THEN 1 ELSE 0 END), 0) FROM receipts WHERE status = 'failed'",
        &[],
    ).unwrap_or_default();
    let active = rows.first().and_then(|r| r.first()).map(|v| v.as_i64()).unwrap_or(0).max(0) as usize;
    let dismissed = rows.first().and_then(|r| r.get(1)).map(|v| v.as_i64()).unwrap_or(0).max(0) as usize;
    (active, dismissed)
}

pub fn dismiss_failed(app: &App, receipt_id: &str) -> Result<Value, String> {
    let Some(receipt) = by_id(app, receipt_id) else {
        return Err(format!("receipt {receipt_id} not found"));
    };
    if receipt.get("status").and_then(Value::as_str) != Some("failed") {
        return Err(format!("receipt {receipt_id} is not failed"));
    }
    let now = now_secs();
    app.db.execute(
        "UPDATE receipts SET dismissed_at=?, updated_at=? WHERE receipt_id=? AND status='failed'",
        &[SqlVal::Int(now_ms() as i64), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
    ).map_err(|e| e.to_string())?;
    let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
        SqlVal::Int(now), SqlVal::Text("console".into()), SqlVal::Text("receipt.dismissed".into()),
        SqlVal::Text(format!("receipt_id={receipt_id}")),
    ]);
    Ok(by_id(app, receipt_id).unwrap_or(receipt))
}

pub fn dismiss_all_failed(app: &App) -> Result<usize, String> {
    let (active, _) = failed_counts(app);
    if active == 0 {
        return Ok(0);
    }
    let now = now_secs();
    app.db.execute(
        "UPDATE receipts SET dismissed_at=?, updated_at=? WHERE status='failed' AND COALESCE(dismissed_at, 0) = 0",
        &[SqlVal::Int(now_ms() as i64), SqlVal::Int(now)],
    ).map_err(|e| e.to_string())?;
    let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
        SqlVal::Int(now), SqlVal::Text("console".into()), SqlVal::Text("receipt.dismissed_all".into()),
        SqlVal::Text(format!("count={active}")),
    ]);
    Ok(active)
}

pub fn unresolved(app: &App, limit: usize) -> Vec<Value> {
    let sql = format!("SELECT {RECEIPT_COLS} FROM receipts WHERE status IN ('unknown', 'pending') ORDER BY created_at ASC LIMIT ?");
    let rows = app.db.query(&sql, &[SqlVal::Int(limit as i64)]).unwrap_or_default();
    rows.iter().filter_map(|r| row_to_json(r)).collect()
}

pub struct Target {
    /// 线网会话 ID：QQ/默认 Satori 私聊为 private:<uin>，微信私聊为裸 talker（wxid_/gh_），群为群号或 @chatroom ID。
    pub channel: String,
    pub group_id: Option<String>,
    pub user_id: Option<String>,
    pub cross: bool,
}

pub fn is_wechat_platform(platform: &str, adapter: &str) -> bool {
    let p = platform.trim().to_ascii_lowercase();
    let a = adapter.trim().to_ascii_lowercase();
    p == "wechat" || p == "wx" || a == "satori-wx" || a.contains("wechat") || (a.contains("wx") && !a.contains("qq"))
}

pub fn strip_private_prefix(id: &str) -> &str {
    let mut s = id.trim();
    while let Some(rest) = s.strip_prefix("private:") { s = rest.trim(); }
    s
}

fn strip_group_prefix(id: &str) -> &str {
    let mut s = id.trim();
    while let Some(rest) = s.strip_prefix("group:") { s = rest.trim(); }
    s
}

fn looks_like_wechat_id(id: &str) -> bool {
    let bare = strip_private_prefix(id);
    bare.starts_with("wxid_") || bare.starts_with("gh_") || bare.ends_with("@chatroom")
}

/// 统一的会话身份键：kind 明确（group/private）+ 去前缀 peer，用于 cross 与 allowed_targets 比对。
pub fn conversation_identity(kind_group: bool, platform: &str, peer: &str) -> String {
    let plat_s = platform.trim().to_ascii_lowercase();
    let plat = if plat_s.is_empty() { "default" } else { plat_s.as_str() };
    if kind_group {
        format!("{plat}:group:{}", strip_group_prefix(peer))
    } else {
        format!("{plat}:private:{}", strip_private_prefix(peer))
    }
}

/// 解析 allowed_targets 中的条目为规范身份键（兼容 group:/user:/private:/平台:类型: 与裸 ID）。
pub fn allowed_identity(raw: &str, default_platform: &str, default_group: bool) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() { return None; }
    let parts: Vec<&str> = s.splitn(3, ':').collect();
    if let [p, k, ch] = parts.as_slice() {
        if matches!(k.to_ascii_lowercase().as_str(), "group" | "user" | "private") {
            let kg = k.eq_ignore_ascii_case("group");
            let peer = if kg { strip_group_prefix(ch) } else { strip_private_prefix(ch) };
            return Some(conversation_identity(kg, p, peer));
        }
    }
    if let [p, ch] = parts.as_slice() {
        if !matches!(*p, "group" | "user" | "private") {
            let is_chatroom = ch.ends_with("@chatroom");
            let is_priv = !is_chatroom && (ch.starts_with("private:") || default_group == false && !p.chars().all(|c| c.is_ascii_digit()));
            return Some(conversation_identity(!is_priv, p, if is_priv { strip_private_prefix(ch) } else { ch }));
        }
    }
    if let Some(r) = s.strip_prefix("group:") {
        return Some(conversation_identity(true, default_platform, r));
    }
    if let Some(r) = s.strip_prefix("user:") {
        return Some(conversation_identity(false, default_platform, r));
    }
    if s.starts_with("private:") {
        return Some(conversation_identity(false, default_platform, strip_private_prefix(s)));
    }
    if s.ends_with("@chatroom") {
        return Some(conversation_identity(true, default_platform, s));
    }
    if looks_like_wechat_id(s) {
        return Some(conversation_identity(false, default_platform, s));
    }
    Some(conversation_identity(default_group, default_platform, s))
}

fn target_allowed(grant: &Grant, target_kind_group: bool, bare_peer: &str, wire_channel: &str, platform: &str) -> bool {
    let want = conversation_identity(target_kind_group, platform, bare_peer);
    let peer_alt = if target_kind_group { format!("group:{bare_peer}") } else { format!("user:{bare_peer}") };
    grant.allowed_targets.iter().any(|t| {
        t == wire_channel || t == bare_peer || t == &peer_alt
            || allowed_identity(t, &grant.platform, target_kind_group).as_deref() == Some(want.as_str())
            || allowed_identity(t, platform, target_kind_group).as_deref() == Some(want.as_str())
    })
}

pub fn resolve_target(worker: &Arc<Worker>, grant: &Grant, params: &Value) -> Result<Target, ProtoError> {
    // 支持显式 target 字段（字符串或 {platform, kind/type, channel_id/group_id/user_id} 对象）展开
    let mut flat = params.clone();
    if let Some(tv) = params.get("target").filter(|v| !v.is_null()) {
        if let Some(map) = flat.as_object_mut() {
            if let Some(ts) = tv.as_str() {
                map.entry("channel_id".to_string()).or_insert_with(|| json!(ts));
            } else if let Some(tobj) = tv.as_object() {
                for (k, v) in tobj {
                    if v.is_null() { continue; }
                    let key = match k.as_str() {
                        "kind" => "target_type",
                        other => other,
                    };
                    map.entry(key.to_string()).or_insert_with(|| v.clone());
                }
                if let Some(k) = tobj.get("kind").and_then(Value::as_str) {
                    if !map.contains_key("target_type") { map.insert("target_type".into(), json!(k)); }
                }
            }
        }
    }
    let params = &flat;
    let req_channel = params.get("channel_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let req_group = params.get("group_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let req_user = params.get("user_id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let req_type = params.get("target_type").or_else(|| params.get("type"))
        .and_then(Value::as_str).filter(|s| !s.is_empty()).map(|s| s.trim().to_ascii_lowercase());
    if req_group.is_some() && req_user.is_some() {
        return Err(ProtoError::new("bad_params", "group_id and user_id cannot be combined"));
    }
    if let Some(kind) = req_type.as_deref() {
        match kind {
            "group" | "private" | "user" => {}
            other => return Err(ProtoError::new("bad_params", format!("unknown target_type {other}"))),
        }
        if kind == "group" && req_user.is_some() {
            return Err(ProtoError::new("bad_params", "target_type=group conflicts with user_id"));
        }
        if kind != "group" && req_group.is_some() {
            return Err(ProtoError::new("bad_params", "target_type=private conflicts with group_id"));
        }
        if kind == "group" && req_channel.as_deref().is_some_and(|c| c.starts_with("private:")) {
            return Err(ProtoError::new("bad_params", "target_type=group conflicts with private: channel_id"));
        }
    }

    // 决定目标类型与裸 peer
    let is_group: bool = if req_group.is_some() { true }
        else if req_user.is_some() { false }
        else if let Some(k) = req_type.as_deref() { k == "group" }
        else if let Some(ch) = req_channel.as_deref() {
            if ch.starts_with("private:") { false }
            else if ch.ends_with("@chatroom") { true }
            else if ch == grant.channel_id || grant.group_id.as_deref() == Some(ch) {
                // 与当前会话一致时沿用当前会话类型（private: 前缀已在上面处理）
                grant.group_id.as_deref().is_some_and(|g| !g.is_empty())
            } else {
                // 其余未显式标注 group_id/user_id 的 channel_id 默认按群会话处理（兼容旧 send_to）
                true
            }
        } else {
            grant.group_id.as_deref().is_some_and(|g| !g.is_empty())
        };

    let bare_peer = if is_group {
        let raw = req_group.clone().or_else(|| req_channel.clone()).unwrap_or_else(|| grant.group_id.clone().unwrap_or_default());
        strip_group_prefix(&raw).to_string()
    } else {
        let raw = req_user.clone()
            .or_else(|| req_channel.clone().filter(|c| !c.ends_with("@chatroom")))
            .or_else(|| if grant.channel_id.starts_with("private:") { Some(grant.channel_id.clone()) } else { None })
            .unwrap_or_default();
        strip_private_prefix(&raw).to_string()
    };
    if bare_peer.trim().is_empty() {
        return Err(ProtoError::new("bad_params", "target channel is empty"));
    }

    let wechat = is_wechat_platform(&grant.platform, &grant.adapter);
    if looks_like_wechat_id(&bare_peer) && !wechat {
        return Err(ProtoError::new("platform_mismatch", format!("会话 ID {bare_peer} 属于微信平台，不能用平台 {} 的连接发送；请指定 wechat:private:... 或微信 login_id", grant.platform)));
    }
    if !wechat && !is_group && bare_peer.is_empty() {
        return Err(ProtoError::new("bad_params", "私聊缺少接收方 ID"));
    }

    // 线网 channel_id：QQ/默认私聊带 private: 前缀，微信裸 talker，群裸群号
    let channel = if is_group {
        strip_group_prefix(&bare_peer).to_string()
    } else if wechat {
        strip_private_prefix(&bare_peer).to_string()
    } else {
        format!("private:{}", strip_private_prefix(&bare_peer))
    };
    let group_id = if is_group { Some(bare_peer.clone()) } else { None };
    let user_id = if !is_group { Some(bare_peer.clone()) } else { None };

    // cross 判定：同一登录下按规范身份比较，避免 private:123 与 123 被误判为跨频道
    let grant_peer_group = grant.group_id.as_deref().filter(|s| !s.is_empty()).map(strip_group_prefix);
    let grant_is_group = grant_peer_group.is_some()
        || (grant.channel_id.ends_with("@chatroom") && grant.topic != "init");
    let grant_peer = grant_peer_group
        .or_else(|| if !grant.channel_id.is_empty() && grant.topic != "init" { Some(strip_private_prefix(&grant.channel_id)) } else { None });
    let cross = match grant_peer {
        Some(gp) => !(grant_is_group == is_group && gp == bare_peer.as_str()
            || (channel == grant.channel_id && is_group == grant_is_group)),
        None => channel != grant.channel_id,
    };
    if cross {
        let allowed = target_allowed(grant, is_group, &bare_peer, &channel, &grant.platform)
            || worker.manifest.requires_permission("broadcast");
        if !allowed {
            return Err(ProtoError::new("cross_channel_denied", "target channel is outside this invocation grant"));
        }
    }
    Ok(Target { channel, group_id, user_id, cross })
}

pub fn check_broadcast_scope(app: &App, grant: &Grant, target: &Target) -> Result<(), ProtoError> {
    if target.cross {
        if let Some(group) = &target.group_id {
            if !app.config.read().unwrap().global_filter.allows(group) {
                return Err(ProtoError::new("scope_denied", "target group is blocked by global filter"));
            }
        }
        let _ = grant;
    }
    Ok(())
}

pub fn idem_key(worker: &Arc<Worker>, grant: &Grant, target: &Target, op_id: &str) -> String {
    if op_id.is_empty() {
        String::new()
    } else {
        format!("{}|{}|{}|{}", worker.package_id, grant.login_id, target.channel, op_id)
    }
}

pub fn begin_receipt(
    app: &App,
    worker: &Arc<Worker>,
    grant: &Grant,
    target: &Target,
    text: &str,
    reply_to: Option<&str>,
    op_id: &str,
    idem: &str,
) -> Result<(String, Option<Value>), ProtoError> {
    let mut retry_id: Option<String> = None;
    if !idem.is_empty() {
        if let Some(existing) = by_idem(app, idem) {
            let id = existing.get("receipt_id").and_then(Value::as_str).unwrap_or("").to_string();
            // 明确失败（send_failed / upload failed）的同幂等键可以重试：复用回执行重新置 pending
            // 再发一次；已发送或回执不明确的仍按原回执返回，不重复发消息。
            if existing.get("status").and_then(Value::as_str) == Some("failed") && !id.is_empty() {
                retry_id = Some(id);
            } else {
                return Ok((id, Some(existing)));
            }
        }
    }
    let retrying = retry_id.is_some();
    let receipt_id = retry_id.unwrap_or_else(|| format!("rc-{}", random_hex(10)));
    let now = now_secs();
    let now_ms_value = now_ms();
    let actor_json = serde_json::to_string(&grant.actor).unwrap_or_default();
    let chain_json = serde_json::to_string(&grant.actor.call_chain).unwrap_or_default();
    if retrying {
        app.db.execute(
            "UPDATE receipts SET status='pending', generation=?, channel_id=?, group_id=?, login_id=?, platform=?, self_id=?, actor=?, call_chain=?, message_ids='[]', detail='', text=?, reply_to=?, sent_after_ms=?, reconcile_attempts=0, next_reconcile=0, resolved_at=0, dismissed_at=0, created_at=?, updated_at=? WHERE receipt_id=?",
            &[
                SqlVal::Int(worker.generation as i64),
                SqlVal::Text(target.channel.clone()),
                SqlVal::Text(target.group_id.clone().unwrap_or_default()),
                SqlVal::Text(grant.login_id.clone()),
                SqlVal::Text(grant.platform.clone()),
                SqlVal::Text(grant.self_id.clone()),
                SqlVal::Text(actor_json),
                SqlVal::Text(chain_json),
                SqlVal::Text(text.to_string()),
                SqlVal::Text(reply_to.unwrap_or("").to_string()),
                SqlVal::Int(now_ms_value as i64),
                SqlVal::Int(now),
                SqlVal::Int(now),
                SqlVal::Text(receipt_id.clone()),
            ],
        ).map_err(|e| ProtoError::new("db", e))?;
        return Ok((receipt_id, None));
    }
    let changes = app.db.execute(
        "INSERT OR IGNORE INTO receipts(receipt_id, op_id, idem_key, plugin_id, feature, generation, channel_id, group_id, login_id, platform, self_id, actor, call_chain, status, message_ids, detail, text, reply_to, sent_after_ms, created_at, updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        &[
            SqlVal::Text(receipt_id.clone()),
            SqlVal::Text(op_id.to_string()),
            SqlVal::Text(idem.to_string()),
            SqlVal::Text(worker.package_id.clone()),
            SqlVal::Text(worker.feature.clone()),
            SqlVal::Int(worker.generation as i64),
            SqlVal::Text(target.channel.clone()),
            SqlVal::Text(target.group_id.clone().unwrap_or_default()),
            SqlVal::Text(grant.login_id.clone()),
            SqlVal::Text(grant.platform.clone()),
            SqlVal::Text(grant.self_id.clone()),
            SqlVal::Text(actor_json),
            SqlVal::Text(chain_json),
            SqlVal::Text("pending".into()),
            SqlVal::Text("[]".into()),
            SqlVal::Text(String::new()),
            SqlVal::Text(text.to_string()),
            SqlVal::Text(reply_to.unwrap_or("").to_string()),
            SqlVal::Int(now_ms_value as i64),
            SqlVal::Int(now),
            SqlVal::Int(now),
        ],
    ).map_err(|e| ProtoError::new("db", e))?;
    if changes == 0 && !idem.is_empty() {
        if let Some(existing) = by_idem(app, idem) {
            let id = existing.get("receipt_id").and_then(Value::as_str).unwrap_or("").to_string();
            return Ok((id, Some(existing)));
        }
    }
    Ok((receipt_id, None))
}

fn mark(app: &App, receipt_id: &str, status: &str, ids: &[String], detail: &str, resolved: bool, next_reconcile: i64) -> Result<Option<Value>, ProtoError> {
    let now = now_secs();
    let now_ms_value = now_ms() as i64;
    let ids_json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    if resolved {
        app.db.execute(
            "UPDATE receipts SET status=?, message_ids=?, detail=?, updated_at=?, resolved_at=? WHERE receipt_id=?",
            &[SqlVal::Text(status.into()), SqlVal::Text(ids_json), SqlVal::Text(detail.to_string()), SqlVal::Int(now), SqlVal::Int(now_ms_value), SqlVal::Text(receipt_id.to_string())],
        ).map_err(|e| ProtoError::new("db", e))?;
    } else {
        app.db.execute(
            "UPDATE receipts SET status=?, message_ids=?, detail=?, updated_at=?, next_reconcile=? WHERE receipt_id=?",
            &[SqlVal::Text(status.into()), SqlVal::Text(ids_json), SqlVal::Text(detail.to_string()), SqlVal::Int(now), SqlVal::Int(next_reconcile), SqlVal::Text(receipt_id.to_string())],
        ).map_err(|e| ProtoError::new("db", e))?;
    }
    Ok(by_id(app, receipt_id))
}

fn touch_attempt(app: &App, receipt_id: &str, detail: &str) -> Result<Option<Value>, ProtoError> {
    let now = now_secs();
    let now_ms_value = now_ms() as i64;
    let backoff = {
        let current = by_id(app, receipt_id).and_then(|v| v.get("reconcile_attempts").and_then(Value::as_i64)).unwrap_or(0);
        let attempts = current + 1;
        let secs = match attempts {
            0..=1 => 2,
            2 => 5,
            3 => 10,
            4 => 20,
            5 => 45,
            _ => 90,
        };
        let giveup = crate::util::env_var("ACUMEN_RECONCILE_GIVEUP_MS").ok().and_then(|v| v.parse::<i64>().ok()).unwrap_or(900_000);
        let created_ms = by_id(app, receipt_id).and_then(|v| v.get("created_at").and_then(Value::as_i64)).unwrap_or(now) * 1000;
        if now_ms_value.saturating_sub(created_ms) > giveup && attempts >= 3 {
            app.db.execute(
                "UPDATE receipts SET status='failed', detail=?, reconcile_attempts=?, updated_at=?, resolved_at=? WHERE receipt_id=?",
                &[SqlVal::Text(detail.to_string()), SqlVal::Int(attempts), SqlVal::Int(now), SqlVal::Int(now_ms_value), SqlVal::Text(receipt_id.to_string())],
            ).map_err(|e| ProtoError::new("db", e))?;
            let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
                SqlVal::Int(now), SqlVal::Text("host".into()), SqlVal::Text("receipt.failed".into()),
                SqlVal::Text(format!("receipt_id={receipt_id} attempts={attempts} detail={detail}")),
            ]);
            return Ok(by_id(app, receipt_id));
        }
        app.db.execute(
            "UPDATE receipts SET reconcile_attempts=?, next_reconcile=?, detail=?, updated_at=? WHERE receipt_id=?",
            &[SqlVal::Int(attempts), SqlVal::Int(now_ms_value + secs * 1000), SqlVal::Text(detail.to_string()), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
        ).map_err(|e| ProtoError::new("db", e))?;
        now_ms_value + secs * 1000
    };
    let _ = backoff;
    Ok(by_id(app, receipt_id))
}

pub async fn reconcile(app: &Arc<App>, receipt_id: &str) -> Result<Value, String> {
    let Some(receipt) = by_id(app, receipt_id) else {
        return Err(format!("receipt {receipt_id} not found"));
    };
    let status = receipt.get("status").and_then(Value::as_str).unwrap_or("");
    if status == "sent" || status == "failed" {
        return Ok(receipt);
    }
    let login_id = receipt.get("login_id").and_then(Value::as_str).unwrap_or("").to_string();
    let channel_id = receipt.get("channel_id").and_then(Value::as_str).unwrap_or("").to_string();
    let self_id = receipt.get("self_id").and_then(Value::as_str).unwrap_or("").to_string();
    let text = receipt.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    let sent_after = receipt.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0);
    let now_ms_value = now_ms() as i64;
    app.db.execute("UPDATE receipts SET next_reconcile=? WHERE receipt_id=?", &[SqlVal::Int(now_ms_value + 4000), SqlVal::Text(receipt_id.to_string())]).map_err(|e| e.to_string())?;
    let online = app.satori.connections.read().unwrap().contains_key(&login_id);
    if !online {
        let updated = touch_attempt(app, receipt_id, "connection offline; retry later").map_err(|e| e.to_string())?;
        return Ok(updated.unwrap_or(receipt));
    }
    match app.satori.list_messages(&login_id, &channel_id, 50).await {
        Ok(items) => {
            for msg in items {
                if message_matches(&msg, &receipt, &self_id, &text, sent_after) {
                    let id = msg.get("id").map(id_string).unwrap_or_default();
                    let updated = mark(app, receipt_id, "sent", &[id], "reconciled", true, 0).map_err(|e| e.to_string())?;
                    let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
                        SqlVal::Int(now_secs()),
                        SqlVal::Text("host".into()),
                        SqlVal::Text("receipt.reconciled".into()),
                        SqlVal::Text(format!("receipt_id={receipt_id}")),
                    ]);
                    return Ok(updated.unwrap_or(receipt));
                }
            }
            let updated = touch_attempt(app, receipt_id, "not observed yet; reconcile retry").map_err(|e| e.to_string())?;
            Ok(updated.unwrap_or(receipt))
        }
        Err(error) => {
            let updated = touch_attempt(app, receipt_id, &format!("reconcile failed: {}", error.message)).map_err(|e| e.to_string())?;
            Ok(updated.unwrap_or(receipt))
        }
    }
}

pub async fn retry_failed(app: &Arc<App>, receipt_id: &str) -> Result<Value, String> {
    let Some(receipt) = by_id(app, receipt_id) else { return Err(format!("receipt {receipt_id} not found")); };
    let status = receipt.get("status").and_then(Value::as_str).unwrap_or("");
    if status != "failed" {
        return reconcile(app, receipt_id).await;
    }
    let now = now_secs();
    app.db.execute(
        "UPDATE receipts SET status='unknown', reconcile_attempts=0, next_reconcile=?, resolved_at=0, dismissed_at=0, detail='manual retry requested', updated_at=? WHERE receipt_id=? AND status='failed'",
        &[SqlVal::Int(now_ms() as i64 + 10), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
    ).map_err(|e| e.to_string())?;
    let _ = app.db.execute("INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)", &[
        SqlVal::Int(now), SqlVal::Text("console".into()), SqlVal::Text("receipt.retry_requested".into()),
        SqlVal::Text(format!("receipt_id={receipt_id}")),
    ]);
    reconcile(app, receipt_id).await
}

fn id_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn strip_xml(content: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in content.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'")
}

fn msg_channel_id(msg: &Value) -> String {
    msg.pointer("/channel/id").map(id_string).filter(|s| !s.is_empty())
        .or_else(|| msg.get("channel_id").map(id_string).filter(|s| !s.is_empty()))
        .unwrap_or_default()
}

fn msg_channel_type(msg: &Value) -> Option<i64> {
    msg.pointer("/channel/type").and_then(Value::as_i64)
}

fn same_wire_channel(a: &str, b: &str, is_group: bool) -> bool {
    if a.is_empty() || b.is_empty() { return false; }
    if a == b { return true; }
    if is_group {
        strip_group_prefix(a) == strip_group_prefix(b)
    } else {
        strip_private_prefix(a) == strip_private_prefix(b) && (a.starts_with("private:")) == (b.starts_with("private:"))
    }
}

fn message_matches(msg: &Value, receipt: &Value, self_id: &str, text: &str, sent_after_ms: i64) -> bool {
    let id = msg.get("id").map(id_string).unwrap_or_default();
    if id.is_empty() {
        return false;
    }
    let channel_id = receipt.get("channel_id").and_then(Value::as_str).unwrap_or("");
    let group_id = receipt.get("group_id").and_then(Value::as_str).unwrap_or("");
    let is_group = !group_id.is_empty() || (channel_id.ends_with("@chatroom") && !channel_id.starts_with("private:"));

    // 1) 落点校验：channel.type 与 channel.id 必须和回执目标一致（严禁私聊对账匹配到群 type=0）
    if let Some(ct) = msg_channel_type(msg) {
        let want_type = if is_group { 0 } else { 1 };
        if ct != want_type {
            return false;
        }
    }
    let mc = msg_channel_id(msg);
    if !mc.is_empty() && !same_wire_channel(&mc, channel_id, is_group) {
        return false;
    }

    // 2) 发送者必须是机器人自己（self_id 已知时拒绝匿名或他人消息）
    let sender = [
        msg.pointer("/user/id").map(id_string),
        msg.get("self_id").map(id_string),
        msg.get("user_id").map(id_string),
    ].into_iter().flatten().find(|s| !s.is_empty()).unwrap_or_default();
    if !self_id.is_empty() && sender != self_id {
        return false;
    }

    // 3) 时间必须存在且不早于发送起点（QQ/微信返回 created_at 毫秒，部分实现返回 timestamp）
    let ts = msg.get("timestamp").and_then(Value::as_i64)
        .or_else(|| msg.get("created_at").and_then(Value::as_i64))
        .or_else(|| msg.get("time").and_then(Value::as_i64))
        .unwrap_or(0);
    if ts <= 0 {
        return false;
    }
    let ts_ms = if ts > 1_000_000_000_000 { ts } else { ts * 1000 };
    if sent_after_ms > 0 && ts_ms + 5000 < sent_after_ms {
        return false;
    }

    // 4) 文本精确匹配（不做宽泛子串包含，避免撞上相似或拼接文本）
    let content = msg.get("content").and_then(Value::as_str).unwrap_or("");
    if let Some(name) = text.strip_prefix("__file__:") {
        if (content.contains("<file") || content.contains("<img") || content.contains("<video") || content.contains("<audio"))
            && (name.is_empty() || content.contains(name)) {
            return true;
        }
        return false;
    }
    let plain = strip_xml(content);
    let trimmed_text = text.trim();
    !trimmed_text.is_empty() && (content.trim() == text || content.trim() == trimmed_text || plain.trim() == trimmed_text)
}


pub async fn reconcile_loop(app: Arc<App>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let now_ms_value = now_ms() as i64;
        let _ = app.db.execute(
            "UPDATE receipts SET status='unknown', next_reconcile=? WHERE status='pending' AND created_at * 1000 < ?",
            &[SqlVal::Int(now_ms_value), SqlVal::Int(now_ms_value - 30_000)],
        );
        let rows = app.db.query(
            &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE status IN ('unknown', 'pending') AND next_reconcile BETWEEN 1 AND ? ORDER BY next_reconcile ASC LIMIT 8"),
            &[SqlVal::Int(now_ms_value)],
        ).unwrap_or_default();
        for row in rows {
            if let Some(receipt) = row_to_json(&row) {
                if let Some(id) = receipt.get("receipt_id").and_then(Value::as_str) {
                    let app2 = app.clone();
                    let id = id.to_string();
                    tokio::spawn(async move {
                        if let Err(error) = reconcile(&app2, &id).await {
                            app2.log_line(&format!("receipt reconcile {id} failed: {error}"));
                        }
                    });
                }
            }
        }
    }
}

/// 解析发送账号：只接受显式绑定（login_id 或 platform+adapter），或沿用当前事件上下文的登录。
/// 后台授权没有上下文登录时必须显式给出平台/账号；解析不到或多账号歧义直接报错，绝不猜。
pub fn effective_grant(app: &App, worker: &Arc<Worker>, grant: &Grant, params: &Value) -> Result<Grant, ProtoError> {
    let req_login = params.get("login_id").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("");
    let req_platform = params.get("platform").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("");
    let req_adapter = params.get("adapter").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or("");
    if req_login.is_empty() && req_platform.is_empty() {
        if grant.login_id.is_empty() {
            return Err(ProtoError::new("target_platform_required", "background send requires explicit platform or login_id"));
        }
        return Ok(grant.clone());
    }
    if !req_login.is_empty() && req_login == grant.login_id && (req_platform.is_empty() || req_platform == grant.platform) {
        if !grant.login_id.is_empty() {
            return Ok(grant.clone());
        }
    }
    let conn = app.satori.resolve_connection(req_platform, req_adapter, req_login)
        .map_err(|(code, message)| ProtoError::new(code, message))?;
    if !grant.login_id.is_empty() && conn.login_id != grant.login_id
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new("permission_denied", "explicit target login requires broadcast permission"));
    }
    let mut next = grant.clone();
    next.login_id = conn.login_id.clone();
    next.platform = conn.platform.clone();
    next.adapter = conn.adapter.clone();
    next.self_id = conn.self_id.clone();
    Ok(next)
}

pub async fn send_message(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    crate::services::require_perm(worker, "send_message")?;
    let grant = crate::services::require_grant(app, worker, &params)?;
    let grant = effective_grant(app, worker, &grant, &params)?;
    let raw_text = params.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    let content = params.get("content").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).map(str::to_string);
    let text = if content.is_some() { content.clone().unwrap_or_default() } else { raw_text.clone() };
    if text.trim().is_empty() || text.chars().count() > 20_000 {
        return Err(ProtoError::new("bad_params", "text must be 1..=20000 chars"));
    }
    let target = resolve_target(worker, &grant, &params)?;
    check_broadcast_scope(app, &grant, &target)?;
    let reply_to = params.get("reply_to").and_then(Value::as_str).map(str::to_string);
    let op_id = params.get("op_id").and_then(Value::as_str).unwrap_or("").to_string();
    let idem = idem_key(worker, &grant, &target, &op_id);
    let (receipt_id_tmp, existing) = begin_receipt(app, worker, &grant, &target, &text, reply_to.as_deref(), &op_id, &idem)?;
    if let Some(existing) = existing {
        let status = existing.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "unknown" || status == "pending" {
            let _ = reconcile(app, &receipt_id_tmp).await;
            if let Some(updated) = by_id(app, &receipt_id_tmp) {
                return Ok(updated);
            }
        }
        return Ok(existing);
    }
    let receipt_id = receipt_id_tmp;
    let send_started = now_ms() as i64;
    app.db.execute("UPDATE receipts SET sent_after_ms=? WHERE receipt_id=?", &[SqlVal::Int(send_started), SqlVal::Text(receipt_id.clone())]).map_err(|e| ProtoError::new("db", e))?;
    let send_result = if content.is_some() {
        app.satori.send_content(&grant.login_id, &target.channel, target.group_id.as_deref(), target.user_id.as_deref(), &text, reply_to.as_deref()).await
    } else {
        app.satori.send(&grant, &target.channel, target.group_id.as_deref(), target.user_id.as_deref(), &text, reply_to.as_deref()).await
    };
    match send_result {
        Ok(ids) => {
            let value = mark(app, &receipt_id, "sent", &ids, "", true, 0)?.unwrap_or_else(|| json!({"receipt_id": receipt_id, "status": "sent"}));
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(), ts_ms: crate::util::now_ms(), channel_id: target.channel.clone(),
                group_id: target.group_id.clone(), kind: "text".into(), text: text.clone(), message_ids: ids.clone(), feature: worker.feature.clone(),
            });
            dispatch_sent(app, worker, &grant, &receipt_id, &ids, &text, &target, reply_to.as_deref());
            Ok(value)
        }
        Err(error) => {
            if error.ambiguous && !strict_http_failed(&params, &error.message) {
                let next = now_ms() as i64 + 1200;
                let _ = mark(app, &receipt_id, "unknown", &[], &error.message, false, next);
                Err(ProtoError::new("send_unknown", format!("{} (receipt {receipt_id})", error.message)))
            } else {
                let _ = mark(app, &receipt_id, "failed", &[], &error.message, true, 0);
                Err(ProtoError::new("send_failed", error.message))
            }
        }
    }
}

fn dispatch_sent(
    app: &Arc<App>, worker: &Arc<Worker>, grant: &Grant, receipt_id: &str, ids: &[String],
    text: &str, target: &Target, reply_to: Option<&str>,
) {
    if grant.trigger_message_id.is_empty() {
        return;
    }
    let index = app.index();
    let data = json!({
        "receipt_id": receipt_id, "message_ids": ids, "trigger_message_id": grant.trigger_message_id,
        "channel_id": target.channel, "group_id": target.group_id, "login_id": grant.login_id,
        "platform": grant.platform, "sender_feature": worker.feature, "text": text,
        "reply_to": reply_to, "target_user_id": target.user_id, "cross": target.cross,
    });
    let source = crate::event::InboundEvent {
        topic: "message.sent".into(), event_id: format!("sent:{receipt_id}"),
        platform: grant.platform.clone(), adapter: grant.adapter.clone(), login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(), channel_id: target.channel.clone(), group_id: target.group_id.clone(),
        user_id: grant.actor.user_id.clone(), message_id: grant.trigger_message_id.clone(),
        text: text.to_string(), reply_to: reply_to.map(str::to_string), segments: Value::Null, raw: data.clone(),
        timestamp: now_secs(), received_at: now_ms(), is_self: false, actor: Some(grant.actor.clone()), call_chain: Vec::new(), skip_features: Vec::new(),
    };
    let targets = index.hook_features("sent", "message.sent", &source);
    if targets.is_empty() {
        return;
    }
    for feature in targets {
        let app2 = app.clone();
        let source2 = source.clone();
        let data2 = data.clone();
        tokio::spawn(async move {
            app2.supervisor.notify_ensured(&app2, &feature, "message.sent", data2, &source2).await;
        });
    }
}

/// 明确拒收的 HTTP 状态（429/503）：插件显式声明 strict_http_failure 时按失败处理，
/// 可马上用同幂等键重试；未声明的调用仍按回执不明确处理，绝不冒重复发送风险。
fn strict_http_failed(params: &Value, message: &str) -> bool {
    params.get("strict_http_failure").and_then(Value::as_bool).unwrap_or(false)
        && (message.contains("HTTP 503") || message.contains("HTTP 429"))
}

fn xml_attr_escape(input: &str) -> String {
    input.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

pub async fn send_file(app: &Arc<App>, worker: &Arc<Worker>, params: Value) -> Result<Value, ProtoError> {
    crate::services::require_perm(worker, "send_file")?;
    let grant = crate::services::require_grant(app, worker, &params)?;
    let grant = effective_grant(app, worker, &grant, &params)?;
    let rel = params.get("path").and_then(Value::as_str).ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe file path"));
    }
    let base = app.instance.plugin_data_dir(&worker.feature);
    let candidate = base.join(rel);
    let canonical = candidate.canonicalize().map_err(|e| ProtoError::new("not_found", format!("file not found: {e}")))?;
    let base_canon = base.canonicalize().unwrap_or(base.clone());
    if !canonical.starts_with(&base_canon) {
        return Err(ProtoError::new("bad_params", "file path escapes plugin data directory"));
    }
    let max_bytes = crate::util::env_var("ACUMEN_SEND_FILE_MAX_MB").ok().and_then(|v| v.parse::<u64>().ok())
        .map(|mb| mb.clamp(64, 1024) as usize * 1024 * 1024)
        .unwrap_or(512 * 1024 * 1024);
    let meta_len = std::fs::metadata(&canonical).map(|m| m.len()).unwrap_or(0) as usize;
    if meta_len > max_bytes {
        return Err(ProtoError::new("too_large", format!("file exceeds {} MiB", max_bytes / (1024 * 1024))));
    }
    let bytes = std::fs::read(&canonical).map_err(|e| ProtoError::new("io", format!("read file: {e}")))?;
    if bytes.len() > max_bytes {
        return Err(ProtoError::new("too_large", format!("file exceeds {} MiB", max_bytes / (1024 * 1024))));
    }
    let name = params.get("name").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
        .or_else(|| canonical.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "file.bin".into());
    let mime = params.get("mime").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
        .unwrap_or_else(|| if name.ends_with(".pdf") { "application/pdf".into() } else { "application/octet-stream".into() });
    let target = resolve_target(worker, &grant, &params)?;
    check_broadcast_scope(app, &grant, &target)?;
    let reply_to = params.get("reply_to").and_then(Value::as_str).map(str::to_string);
    let op_id = params.get("op_id").and_then(Value::as_str).unwrap_or("").to_string();
    let idem = idem_key(worker, &grant, &target, &op_id);
    let as_image = params.get("image").and_then(Value::as_bool).unwrap_or(false);
    let as_sticker = as_image && params.get("sticker").and_then(Value::as_bool).unwrap_or(false);
    let as_video = params.get("video").and_then(Value::as_bool).unwrap_or(false);
    let as_audio = params.get("audio").and_then(Value::as_bool).unwrap_or(false);
    let marker = format!("__file__:{name}");
    let (receipt_id_tmp, existing) = begin_receipt(app, worker, &grant, &target, &marker, reply_to.as_deref(), &op_id, &idem)?;
    if let Some(existing) = existing {
        let status = existing.get("status").and_then(Value::as_str).unwrap_or("");
        if status == "unknown" || status == "pending" {
            let _ = reconcile(app, &receipt_id_tmp).await;
            if let Some(updated) = by_id(app, &receipt_id_tmp) {
                return Ok(updated);
            }
        }
        return Ok(existing);
    }
    let receipt_id = receipt_id_tmp;
    let uploaded = match app.satori.upload_file(&grant.login_id, &name, &mime, bytes).await {
        Ok(resource) => resource,
        Err(error) => {
            let _ = mark(app, &receipt_id, "failed", &[], &format!("upload failed: {}", error.message), true, 0);
            return Err(ProtoError::new("send_failed", format!("upload failed: {}", error.message)));
        }
    };
    let content = if as_sticker {
        // satori-qq 认 sub-type=1 为收藏/自定义表情：群里显示为一张小表情，而不是大图。
        format!("<img src=\"{}\" name=\"{}\" sub-type=\"1\"/>", xml_attr_escape(&uploaded), xml_attr_escape(&name))
    } else if as_image {
        format!("<img src=\"{}\" name=\"{}\"/>", xml_attr_escape(&uploaded), xml_attr_escape(&name))
    } else if as_video {
        format!("<video src=\"{}\" name=\"{}\"/>", xml_attr_escape(&uploaded), xml_attr_escape(&name))
    } else if as_audio {
        format!("<audio src=\"{}\" name=\"{}\"/>", xml_attr_escape(&uploaded), xml_attr_escape(&name))
    } else {
        format!("<file src=\"{}\" name=\"{}\"/>", xml_attr_escape(&uploaded), xml_attr_escape(&name))
    };
    let send_started = now_ms() as i64;
    app.db.execute("UPDATE receipts SET sent_after_ms=? WHERE receipt_id=?", &[SqlVal::Int(send_started), SqlVal::Text(receipt_id.clone())]).map_err(|e| ProtoError::new("db", e))?;
    match app.satori.send_content(&grant.login_id, &target.channel, target.group_id.as_deref(), target.user_id.as_deref(), &content, reply_to.as_deref()).await {
        Ok(ids) => {
            let value = mark(app, &receipt_id, "sent", &ids, "", true, 0)?.unwrap_or_else(|| json!({"receipt_id": receipt_id, "status": "sent"}));
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(), ts_ms: crate::util::now_ms(), channel_id: target.channel.clone(),
                group_id: target.group_id.clone(), kind: if as_sticker { "sticker".into() } else if as_image { "image".into() } else if as_video { "video".into() } else if as_audio { "audio".into() } else { "file".into() },
                text: marker.clone(), message_ids: ids.clone(), feature: worker.feature.clone(),
            });
            dispatch_sent(app, worker, &grant, &receipt_id, &ids, &marker, &target, reply_to.as_deref());
            Ok(value)
        }
        Err(error) => {
            if error.ambiguous && !strict_http_failed(&params, &error.message) {
                let next = now_ms() as i64 + 1200;
                let _ = mark(app, &receipt_id, "unknown", &[], &error.message, false, next);
                Err(ProtoError::new("send_unknown", format!("{} (receipt {receipt_id})", error.message)))
            } else {
                let _ = mark(app, &receipt_id, "failed", &[], &error.message, true, 0);
                Err(ProtoError::new("send_failed", error.message))
            }
        }
    }
}
