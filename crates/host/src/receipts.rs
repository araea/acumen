use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::runtime::Worker;
use crate::util::{now_ms, now_secs, random_hex};
use acumen_proto::ProtoError;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex as StdMutex, OnceLock, Weak};
use std::time::Duration;

pub const RECEIPT_COLS: &str = "receipt_id, op_id, status, channel_id, login_id, platform, message_ids, detail, text, reply_to, self_id, group_id, idem_key, created_at, updated_at, reconcile_attempts, resolved_at, dismissed_at, feature, media_kind, media_size, track_since_ms, retry_payload, retry_attempts, next_reconcile";

fn row_str<'a>(row: &'a [SqlVal], i: usize) -> &'a str {
    row.get(i).map(SqlVal::as_str).unwrap_or("")
}

fn row_int(row: &[SqlVal], i: usize) -> i64 {
    row.get(i).map(SqlVal::as_i64).unwrap_or(0)
}

pub fn row_to_json(row: &[SqlVal]) -> Option<Value> {
    if row.len() < 17 {
        return None;
    }
    let ids: Vec<String> = serde_json::from_str(row_str(row, 6)).unwrap_or_default();
    Some(json!({
        "receipt_id": row_str(row, 0),
        "op_id": row_str(row, 1),
        "status": row_str(row, 2),
        "channel_id": row_str(row, 3),
        "login_id": row_str(row, 4),
        "platform": row_str(row, 5),
        "message_ids": ids,
        "detail": row_str(row, 7),
        "text": row_str(row, 8),
        "reply_to": row_str(row, 9),
        "self_id": row_str(row, 10),
        "group_id": row_str(row, 11),
        "idem_key": row_str(row, 12),
        "created_at": row_int(row, 13),
        "updated_at": row_int(row, 14),
        "reconcile_attempts": row_int(row, 15),
        "resolved_at": row_int(row, 16),
        "dismissed_at": row_int(row, 17),
        "feature": row_str(row, 18),
        "media_kind": row_str(row, 19),
        "media_size": row_int(row, 20),
        "track_since_ms": row_int(row, 21),
        "retry_pending": !row_str(row, 22).is_empty(),
        "retry_attempts": row_int(row, 23),
        "next_reconcile": row_int(row, 24),
    }))
}

pub fn by_id(app: &App, receipt_id: &str) -> Option<Value> {
    let sql = format!("SELECT {RECEIPT_COLS} FROM receipts WHERE receipt_id = ? LIMIT 1");
    let rows = app
        .db
        .query(&sql, &[SqlVal::Text(receipt_id.to_string())])
        .ok()?;
    rows.first().and_then(|r| row_to_json(r))
}

pub fn by_idem(app: &App, idem_key: &str) -> Option<Value> {
    if idem_key.is_empty() {
        return None;
    }
    let sql = format!(
        "SELECT {RECEIPT_COLS} FROM receipts WHERE idem_key = ? ORDER BY created_at DESC, rowid DESC LIMIT 1"
    );
    let rows = app
        .db
        .query(&sql, &[SqlVal::Text(idem_key.to_string())])
        .ok()?;
    rows.first().and_then(|r| row_to_json(r))
}

pub fn by_op_scoped(app: &App, feature: &str, op_id: &str) -> Option<Value> {
    let sql = format!(
        "SELECT {RECEIPT_COLS} FROM receipts WHERE feature = ? AND op_id = ? ORDER BY created_at DESC LIMIT 1"
    );
    let rows = app
        .db
        .query(
            &sql,
            &[
                SqlVal::Text(feature.to_string()),
                SqlVal::Text(op_id.to_string()),
            ],
        )
        .ok()?;
    rows.first().and_then(|r| row_to_json(r))
}

fn query_receipts(app: &App, sql: &str, params: &[SqlVal]) -> Vec<Value> {
    app.db
        .query(sql, params)
        .unwrap_or_default()
        .iter()
        .filter_map(|r| row_to_json(r))
        .collect()
}

pub fn list_filtered(
    app: &App,
    status: Option<&str>,
    limit: usize,
    include_dismissed: bool,
) -> Vec<Value> {
    let limit = limit.clamp(1, 500) as i64;
    match status {
        Some("failed") if !include_dismissed => query_receipts(
            app,
            &format!(
                "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0 ORDER BY created_at DESC LIMIT ?"
            ),
            &[SqlVal::Int(limit)],
        ),
        Some("failed") => {
            // 活跃失败永远排前面、单独给足额度，绝不因已忽略历史增多而把活跃记录挤出 LIMIT。
            let mut rows = query_receipts(
                app,
                &format!(
                    "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0 ORDER BY created_at DESC LIMIT ?"
                ),
                &[SqlVal::Int(limit)],
            );
            rows.extend(query_receipts(app,
                &format!("SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_dismissed_failed WHERE status = 'failed' AND dismissed_at > 0 ORDER BY dismissed_at DESC LIMIT 30"),
                &[]));
            rows
        }
        Some("pending" | "unresolved") => query_receipts(
            app,
            &format!(
                "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 ORDER BY created_at ASC LIMIT ?"
            ),
            &[SqlVal::Int(limit)],
        ),
        Some("unverified") if !include_dismissed => query_receipts(
            app,
            &format!(
                "SELECT {RECEIPT_COLS} FROM receipts WHERE status = 'unverified' AND dismissed_at = 0 ORDER BY created_at DESC LIMIT ?"
            ),
            &[SqlVal::Int(limit)],
        ),
        Some(status) if !status.is_empty() && status != "all" => query_receipts(
            app,
            &format!(
                "SELECT {RECEIPT_COLS} FROM receipts WHERE status = ? ORDER BY created_at DESC LIMIT ?"
            ),
            &[SqlVal::Text(status.to_string()), SqlVal::Int(limit)],
        ),
        _ => query_receipts(
            app,
            &format!("SELECT {RECEIPT_COLS} FROM receipts ORDER BY created_at DESC LIMIT ?"),
            &[SqlVal::Int(limit)],
        ),
    }
}

pub fn failed_counts(app: &App) -> (usize, usize) {
    let active = app.db.query(
        "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0",
        &[],
    ).ok().and_then(|r| r.first().and_then(|r0| r0.first()).map(SqlVal::as_i64)).unwrap_or(0);
    let dismissed = app.db.query(
        "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_dismissed_failed WHERE status = 'failed' AND dismissed_at > 0",
        &[],
    ).ok().and_then(|r| r.first().and_then(|r0| r0.first()).map(SqlVal::as_i64)).unwrap_or(0);
    (active.max(0) as usize, dismissed.max(0) as usize)
}

pub fn unresolved_count(app: &App) -> usize {
    app.db.query(
        "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0",
        &[],
    ).ok().and_then(|r| r.first().and_then(|r0| r0.first()).map(SqlVal::as_i64)).unwrap_or(0).max(0) as usize
}

pub fn dismiss_receipt(app: &App, receipt_id: &str) -> Result<Value, String> {
    let Some(receipt) = by_id(app, receipt_id) else {
        return Err(format!("receipt {receipt_id} not found"));
    };
    let status = receipt.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(status, "failed" | "unknown" | "pending" | "unverified") {
        return Err(format!("receipt {receipt_id} is already {status}"));
    }
    let now_ms_value = now_ms() as i64;
    let now = now_secs();
    app.db.execute(
        "UPDATE receipts SET dismissed_at=?, next_reconcile=0, retry_payload='', updated_at=? WHERE receipt_id=? AND status IN ('failed', 'unknown', 'pending', 'unverified')",
        &[SqlVal::Int(now_ms_value), SqlVal::Int(now), SqlVal::Text(receipt_id.to_string())],
    ).map_err(|e| e.to_string())?;
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            SqlVal::Int(now),
            SqlVal::Text("console".into()),
            SqlVal::Text("receipt.dismissed".into()),
            SqlVal::Text(format!("receipt_id={receipt_id} status={status}")),
        ],
    );
    Ok(by_id(app, receipt_id).unwrap_or(receipt))
}

pub fn dismiss_all_failed(app: &App) -> Result<usize, String> {
    dismiss_all_scope(app, "failed")
}

pub fn dismiss_all_scope(app: &App, scope: &str) -> Result<usize, String> {
    let predicate = match scope {
        "failed" => "status = 'failed' AND dismissed_at = 0",
        "pending" | "unresolved" => "status IN ('pending', 'unknown') AND dismissed_at = 0",
        _ => "status IN ('failed', 'pending', 'unknown', 'unverified') AND dismissed_at = 0",
    };
    let now_ms_value = now_ms() as i64;
    let now = now_secs();
    let changes = app.db.execute(
        &format!("UPDATE receipts SET dismissed_at=?, next_reconcile=0, retry_payload='', updated_at=? WHERE {predicate}"),
        &[SqlVal::Int(now_ms_value), SqlVal::Int(now)],
    ).map_err(|e| e.to_string())?;
    if changes > 0 {
        let _ = app.db.execute(
            "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
            &[
                SqlVal::Int(now),
                SqlVal::Text("console".into()),
                SqlVal::Text("receipt.dismissed_all".into()),
                SqlVal::Text(format!("scope={scope} count={changes}")),
            ],
        );
    }
    Ok(changes as usize)
}

pub fn unresolved(app: &App, limit: usize) -> Vec<Value> {
    let limit = limit.clamp(1, 500) as i64;
    query_receipts(
        app,
        &format!(
            "SELECT {RECEIPT_COLS} FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 ORDER BY created_at ASC LIMIT ?"
        ),
        &[SqlVal::Int(limit)],
    )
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
    p == "wechat"
        || p == "wx"
        || a == "satori-wx"
        || a.contains("wechat")
        || (a.contains("wx") && !a.contains("qq"))
}

pub fn strip_private_prefix(id: &str) -> &str {
    let mut s = id.trim();
    while let Some(rest) = s.strip_prefix("private:") {
        s = rest.trim();
    }
    s
}

fn strip_group_prefix(id: &str) -> &str {
    let mut s = id.trim();
    while let Some(rest) = s.strip_prefix("group:") {
        s = rest.trim();
    }
    s
}

fn looks_like_wechat_id(id: &str) -> bool {
    let bare = strip_private_prefix(id);
    bare.starts_with("wxid_") || bare.starts_with("gh_") || bare.ends_with("@chatroom")
}

/// 统一的会话身份键：kind 明确（group/private）+ 去前缀 peer，用于 cross 与 allowed_targets 比对。
pub fn conversation_identity(kind_group: bool, platform: &str, peer: &str) -> String {
    let plat_s = platform.trim().to_ascii_lowercase();
    let plat = if plat_s.is_empty() {
        "default"
    } else {
        plat_s.as_str()
    };
    if kind_group {
        format!("{plat}:group:{}", strip_group_prefix(peer))
    } else {
        format!("{plat}:private:{}", strip_private_prefix(peer))
    }
}

/// 解析 allowed_targets 中的条目为规范身份键（兼容 group:/user:/private:/平台:类型: 与裸 ID）。
pub fn allowed_identity(raw: &str, default_platform: &str, default_group: bool) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let parts: Vec<&str> = s.splitn(3, ':').collect();
    if let [p, k, ch] = parts.as_slice() {
        if matches!(
            k.to_ascii_lowercase().as_str(),
            "group" | "user" | "private"
        ) {
            let kg = k.eq_ignore_ascii_case("group");
            let peer = if kg {
                strip_group_prefix(ch)
            } else {
                strip_private_prefix(ch)
            };
            return Some(conversation_identity(kg, p, peer));
        }
    }
    if let [p, ch] = parts.as_slice() {
        if !matches!(*p, "group" | "user" | "private") {
            let is_chatroom = ch.ends_with("@chatroom");
            let is_priv = !is_chatroom
                && (ch.starts_with("private:")
                    || default_group == false && !p.chars().all(|c| c.is_ascii_digit()));
            return Some(conversation_identity(
                !is_priv,
                p,
                if is_priv {
                    strip_private_prefix(ch)
                } else {
                    ch
                },
            ));
        }
    }
    if let Some(r) = s.strip_prefix("group:") {
        return Some(conversation_identity(true, default_platform, r));
    }
    if let Some(r) = s.strip_prefix("user:") {
        return Some(conversation_identity(false, default_platform, r));
    }
    if s.starts_with("private:") {
        return Some(conversation_identity(
            false,
            default_platform,
            strip_private_prefix(s),
        ));
    }
    if s.ends_with("@chatroom") {
        return Some(conversation_identity(true, default_platform, s));
    }
    if looks_like_wechat_id(s) {
        return Some(conversation_identity(false, default_platform, s));
    }
    Some(conversation_identity(default_group, default_platform, s))
}

fn target_allowed(
    grant: &Grant,
    target_kind_group: bool,
    bare_peer: &str,
    wire_channel: &str,
    platform: &str,
) -> bool {
    let want = conversation_identity(target_kind_group, platform, bare_peer);
    let peer_alt = if target_kind_group {
        format!("group:{bare_peer}")
    } else {
        format!("user:{bare_peer}")
    };
    grant.allowed_targets.iter().any(|t| {
        t == wire_channel
            || t == bare_peer
            || t == &peer_alt
            || allowed_identity(t, &grant.platform, target_kind_group).as_deref()
                == Some(want.as_str())
            || allowed_identity(t, platform, target_kind_group).as_deref() == Some(want.as_str())
    })
}

pub fn resolve_target(
    worker: &Arc<Worker>,
    grant: &Grant,
    params: &Value,
) -> Result<Target, ProtoError> {
    // 支持显式 target 字段（字符串或 {platform, kind/type, channel_id/group_id/user_id} 对象）展开
    let mut flat = params.clone();
    if let Some(tv) = params.get("target").filter(|v| !v.is_null()) {
        if let Some(map) = flat.as_object_mut() {
            if let Some(ts) = tv.as_str() {
                map.entry("channel_id".to_string())
                    .or_insert_with(|| json!(ts));
            } else if let Some(tobj) = tv.as_object() {
                for (k, v) in tobj {
                    if v.is_null() {
                        continue;
                    }
                    let key = match k.as_str() {
                        "kind" => "target_type",
                        other => other,
                    };
                    map.entry(key.to_string()).or_insert_with(|| v.clone());
                }
                if let Some(k) = tobj.get("kind").and_then(Value::as_str) {
                    if !map.contains_key("target_type") {
                        map.insert("target_type".into(), json!(k));
                    }
                }
            }
        }
    }
    let params = &flat;
    let req_channel = params
        .get("channel_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_group = params
        .get("group_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_user = params
        .get("user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let req_type = params
        .get("target_type")
        .or_else(|| params.get("type"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim().to_ascii_lowercase());
    if req_group.is_some() && req_user.is_some() {
        return Err(ProtoError::new(
            "bad_params",
            "group_id and user_id cannot be combined",
        ));
    }
    if let Some(kind) = req_type.as_deref() {
        match kind {
            "group" | "private" | "user" => {}
            other => {
                return Err(ProtoError::new(
                    "bad_params",
                    format!("unknown target_type {other}"),
                ));
            }
        }
        if kind == "group" && req_user.is_some() {
            return Err(ProtoError::new(
                "bad_params",
                "target_type=group conflicts with user_id",
            ));
        }
        if kind != "group" && req_group.is_some() {
            return Err(ProtoError::new(
                "bad_params",
                "target_type=private conflicts with group_id",
            ));
        }
        if kind == "group"
            && req_channel
                .as_deref()
                .is_some_and(|c| c.starts_with("private:"))
        {
            return Err(ProtoError::new(
                "bad_params",
                "target_type=group conflicts with private: channel_id",
            ));
        }
    }

    // 决定目标类型与裸 peer
    let is_group: bool = if req_group.is_some() {
        true
    } else if req_user.is_some() {
        false
    } else if let Some(k) = req_type.as_deref() {
        k == "group"
    } else if let Some(ch) = req_channel.as_deref() {
        if ch.starts_with("private:") {
            false
        } else if ch.ends_with("@chatroom") {
            true
        } else if ch == grant.channel_id || grant.group_id.as_deref() == Some(ch) {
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
        let raw = req_group
            .clone()
            .or_else(|| req_channel.clone())
            .unwrap_or_else(|| grant.group_id.clone().unwrap_or_default());
        strip_group_prefix(&raw).to_string()
    } else {
        let raw = req_user
            .clone()
            .or_else(|| req_channel.clone().filter(|c| !c.ends_with("@chatroom")))
            .or_else(|| {
                if grant.channel_id.starts_with("private:") {
                    Some(grant.channel_id.clone())
                } else {
                    None
                }
            })
            .unwrap_or_default();
        strip_private_prefix(&raw).to_string()
    };
    if bare_peer.trim().is_empty() {
        return Err(ProtoError::new("bad_params", "target channel is empty"));
    }

    let wechat = is_wechat_platform(&grant.platform, &grant.adapter);
    if looks_like_wechat_id(&bare_peer) && !wechat {
        return Err(ProtoError::new(
            "platform_mismatch",
            format!(
                "会话 ID {bare_peer} 属于微信平台，不能用平台 {} 的连接发送；请指定 wechat:private:... 或微信 login_id",
                grant.platform
            ),
        ));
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
    let group_id = if is_group {
        Some(bare_peer.clone())
    } else {
        None
    };
    let user_id = if !is_group {
        Some(bare_peer.clone())
    } else {
        None
    };

    // cross 判定：同一登录下按规范身份比较，避免 private:123 与 123 被误判为跨频道
    let grant_peer_group = grant
        .group_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(strip_group_prefix);
    let grant_is_group = grant_peer_group.is_some()
        || (grant.channel_id.ends_with("@chatroom") && grant.topic != "init");
    let grant_peer = grant_peer_group.or_else(|| {
        if !grant.channel_id.is_empty() && grant.topic != "init" {
            Some(strip_private_prefix(&grant.channel_id))
        } else {
            None
        }
    });
    let cross = match grant_peer {
        Some(gp) => {
            !(grant_is_group == is_group && gp == bare_peer.as_str()
                || (channel == grant.channel_id && is_group == grant_is_group))
        }
        None => channel != grant.channel_id,
    };
    if cross {
        let allowed = target_allowed(grant, is_group, &bare_peer, &channel, &grant.platform)
            || worker.manifest.requires_permission("broadcast");
        if !allowed {
            return Err(ProtoError::new(
                "cross_channel_denied",
                "target channel is outside this invocation grant",
            ));
        }
    }
    Ok(Target {
        channel,
        group_id,
        user_id,
        cross,
    })
}

pub fn check_broadcast_scope(app: &App, grant: &Grant, target: &Target) -> Result<(), ProtoError> {
    if target.cross {
        if let Some(group) = &target.group_id {
            if !app
                .config
                .read()
                .unwrap()
                .global_filter
                .allows_target(&grant.platform, group)
            {
                return Err(ProtoError::new(
                    "scope_denied",
                    "target group is blocked by global filter",
                ));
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
        format!(
            "{}|{}|{}|{}",
            worker.package_id, grant.login_id, target.channel, op_id
        )
    }
}

const IN_FLIGHT_RECONCILE_GRACE_MS: i64 = 300_000;

pub fn begin_receipt(
    app: &App,
    worker: &Arc<Worker>,
    grant: &Grant,
    target: &Target,
    text: &str,
    reply_to: Option<&str>,
    op_id: &str,
    idem: &str,
    media_kind: &str,
    media_size: i64,
) -> Result<(String, Option<Value>), ProtoError> {
    let mut retry_id: Option<String> = None;
    if !idem.is_empty() {
        if let Some(existing) = by_idem(app, idem) {
            let id = existing
                .get("receipt_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            // 只有明确失败的同幂等键允许重发；已送达或仍待核实的记录一律复用原回执，绝不重复发消息。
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
    let now_ms_value = now_ms() as i64;
    // 发送任务进行中时绝不提前对账；只有显式转 unknown 或宿主崩溃超过宽限期后才进入核对。
    let next_ms = now_ms_value + IN_FLIGHT_RECONCILE_GRACE_MS;
    let actor_json = serde_json::to_string(&grant.actor).unwrap_or_default();
    let chain_json = serde_json::to_string(&grant.actor.call_chain).unwrap_or_default();
    if retrying {
        app.db.execute(
            "UPDATE receipts SET status=?, generation=?, channel_id=?, group_id=?, login_id=?, platform=?, self_id=?, actor=?, call_chain=?, message_ids=?, detail=?, text=?, reply_to=?, sent_after_ms=?, reconcile_attempts=?, next_reconcile=?, resolved_at=?, dismissed_at=?, media_kind=?, media_size=?, track_since_ms=?, retry_payload='', retry_attempts=0, created_at=?, updated_at=? WHERE receipt_id=?",
            &[
                SqlVal::Text("pending".into()), SqlVal::Int(worker.generation as i64), SqlVal::Text(target.channel.clone()), SqlVal::Text(target.group_id.clone().unwrap_or_default()), SqlVal::Text(grant.login_id.clone()), SqlVal::Text(grant.platform.clone()), SqlVal::Text(grant.self_id.clone()), SqlVal::Text(actor_json), SqlVal::Text(chain_json), SqlVal::Text("[]".into()), SqlVal::Text(String::new()), SqlVal::Text(text.to_string()),
                SqlVal::Text(reply_to.unwrap_or("").to_string()), SqlVal::Int(now_ms_value as i64), SqlVal::Int(0), SqlVal::Int(next_ms), SqlVal::Int(0), SqlVal::Int(0), SqlVal::Text(media_kind.to_string()), SqlVal::Int(media_size), SqlVal::Int(now_ms_value as i64), SqlVal::Int(now), SqlVal::Int(now), SqlVal::Text(receipt_id.clone())
            ],
        ).map_err(|e| ProtoError::new("db", e))?;
        return Ok((receipt_id, None));
    }
    let changes = app.db.execute(
        "INSERT OR IGNORE INTO receipts(receipt_id, op_id, idem_key, plugin_id, feature, generation, channel_id, group_id, login_id, platform, self_id, actor, call_chain, status, message_ids, detail, text, reply_to, sent_after_ms, reconcile_attempts, next_reconcile, resolved_at, dismissed_at, media_kind, media_size, track_since_ms, created_at, updated_at) VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[
            SqlVal::Text(receipt_id.clone()), SqlVal::Text(op_id.to_string()), SqlVal::Text(idem.to_string()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(worker.feature.clone()), SqlVal::Int(worker.generation as i64), SqlVal::Text(target.channel.clone()), SqlVal::Text(target.group_id.clone().unwrap_or_default()), SqlVal::Text(grant.login_id.clone()), SqlVal::Text(grant.platform.clone()), SqlVal::Text(grant.self_id.clone()), SqlVal::Text(actor_json), SqlVal::Text(chain_json), SqlVal::Text("pending".into()),
            SqlVal::Text("[]".into()), SqlVal::Text(String::new()), SqlVal::Text(text.to_string()), SqlVal::Text(reply_to.unwrap_or("").to_string()), SqlVal::Int(now_ms_value as i64), SqlVal::Int(0), SqlVal::Int(next_ms), SqlVal::Int(0), SqlVal::Int(0), SqlVal::Text(media_kind.to_string()), SqlVal::Int(media_size), SqlVal::Int(now_ms_value as i64), SqlVal::Int(now), SqlVal::Int(now)
        ],
    ).map_err(|e| ProtoError::new("db", e))?;
    if changes == 0 && !idem.is_empty() {
        if let Some(existing) = by_idem(app, idem) {
            let id = existing
                .get("receipt_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return Ok((id, Some(existing)));
        }
    }
    Ok((receipt_id, None))
}

fn mark(
    app: &App,
    receipt_id: &str,
    status: &str,
    ids: &[String],
    detail: &str,
    resolved: bool,
    next_reconcile: i64,
) -> Result<Option<Value>, ProtoError> {
    let now = now_secs();
    let now_ms_value = now_ms() as i64;
    let ids_json = serde_json::to_string(ids).unwrap_or_else(|_| "[]".into());
    if resolved {
        app.db.execute(
            "UPDATE receipts SET status=?, message_ids=?, detail=?, updated_at=?, resolved_at=?, next_reconcile=0, retry_payload='', reconcile_attempts=CASE WHEN ?='unknown' THEN 0 ELSE reconcile_attempts END WHERE receipt_id=?",
            &[SqlVal::Text(status.into()), SqlVal::Text(ids_json), SqlVal::Text(detail.to_string()), SqlVal::Int(now), SqlVal::Int(now_ms_value), SqlVal::Text(status.into()), SqlVal::Text(receipt_id.to_string())],
        ).map_err(|e| ProtoError::new("db", e))?;
    } else {
        app.db.execute(
            "UPDATE receipts SET status=?, message_ids=?, detail=?, updated_at=?, next_reconcile=?, retry_payload='', reconcile_attempts=CASE WHEN ?='unknown' THEN 0 ELSE reconcile_attempts END WHERE receipt_id=?",
            &[SqlVal::Text(status.into()), SqlVal::Text(ids_json), SqlVal::Text(detail.to_string()), SqlVal::Int(now), SqlVal::Int(next_reconcile), SqlVal::Text(status.into()), SqlVal::Text(receipt_id.to_string())],
        ).map_err(|e| ProtoError::new("db", e))?;
    }
    Ok(by_id(app, receipt_id))
}

fn reconcile_locks() -> &'static StdMutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>> {
    static L: OnceLock<StdMutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    L.get_or_init(|| StdMutex::new(HashMap::new()))
}

pub async fn reconcile(app: &Arc<App>, receipt_id: &str) -> Result<Value, String> {
    let Some(existing) = by_id(app, receipt_id) else {
        return Err(format!("receipt {receipt_id} not found"));
    };
    if existing.get("status").and_then(Value::as_str) == Some("sent") {
        return Ok(existing);
    }
    let rows = reconcile_many(app, &[receipt_id.to_string()], true).await?;
    rows.into_iter()
        .find(|r| r.get("receipt_id").and_then(Value::as_str) == Some(receipt_id))
        .or_else(|| by_id(app, receipt_id))
        .ok_or_else(|| format!("receipt {receipt_id} not found"))
}

pub async fn retry_failed(app: &Arc<App>, receipt_id: &str) -> Result<Value, String> {
    // 与手动核对一致：只查询、绝不重发；找不到保持原状态，不再把 failed 来回改成 unknown 造成闪烁与假失败循环。
    reconcile(app, receipt_id).await
}

struct Patch {
    receipt_id: String,
    status: String,
    ids_json: String,
    detail: String,
    attempts: i64,
    next_reconcile: i64,
    resolved_at: i64,
    dismissed_at: i64,
}

fn apply_patch_to_json(v: &mut Value, p: &Patch) {
    v["status"] = json!(p.status);
    v["message_ids"] = serde_json::from_str::<Value>(&p.ids_json).unwrap_or_else(|_| json!([]));
    v["detail"] = json!(p.detail);
    v["reconcile_attempts"] = json!(p.attempts);
    v["next_reconcile"] = json!(p.next_reconcile);
    v["resolved_at"] = json!(p.resolved_at);
    v["dismissed_at"] = json!(p.dismissed_at);
}

pub async fn reconcile_many(
    app: &Arc<App>,
    ids: &[String],
    manual: bool,
) -> Result<Vec<Value>, String> {
    let mut sorted_ids: Vec<String> = ids.iter().filter(|s| !s.is_empty()).cloned().collect();
    sorted_ids.sort();
    sorted_ids.dedup();
    if sorted_ids.is_empty() {
        return Ok(Vec::new());
    }

    // 每条回执单飞锁（按 ID 排序获取避免死锁），防止后台 tick、发送内联核对与手动点击并发打爆平台接口。
    let mut lock_arcs = Vec::with_capacity(sorted_ids.len());
    {
        let mut map = reconcile_locks().lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, w| w.strong_count() > 0);
        for id in &sorted_ids {
            let arc = map.get(id).and_then(Weak::upgrade).unwrap_or_else(|| {
                let a = Arc::new(tokio::sync::Mutex::new(()));
                map.insert(id.clone(), Arc::downgrade(&a));
                a
            });
            lock_arcs.push(arc);
        }
    }
    let mut guards = Vec::with_capacity(lock_arcs.len());
    for l in &lock_arcs {
        guards.push(l.lock().await);
    }

    let result = reconcile_many_locked(app, &sorted_ids, manual).await;
    drop(guards);
    result
}

async fn reconcile_many_locked(
    app: &Arc<App>,
    sorted_ids: &[String],
    manual: bool,
) -> Result<Vec<Value>, String> {
    let placeholders = sorted_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let params: Vec<SqlVal> = sorted_ids.iter().map(|s| SqlVal::Text(s.clone())).collect();
    let raw = app
        .db
        .query(
            &format!("SELECT {RECEIPT_COLS} FROM receipts WHERE receipt_id IN ({placeholders})"),
            &params,
        )
        .map_err(|e| e.to_string())?;
    let mut all_by_id: HashMap<String, Value> = HashMap::with_capacity(raw.len());
    for row in &raw {
        if let Some(v) = row_to_json(row) {
            if let Some(id) = v.get("receipt_id").and_then(Value::as_str) {
                all_by_id.insert(id.to_string(), v);
            }
        }
    }

    let mut targets: Vec<Value> = Vec::new();
    for id in sorted_ids {
        let Some(v) = all_by_id.get(id) else { continue };
        let status = v.get("status").and_then(Value::as_str).unwrap_or("");
        let dismissed = v.get("dismissed_at").and_then(Value::as_i64).unwrap_or(0) > 0;
        if status == "sent" {
            continue;
        }
        // 宿主后台重投队列拥有的 pending 记录绝不能由对账改写状态或当成 unknown 核对。
        if v.get("retry_pending")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            continue;
        }
        if !manual && (dismissed || !matches!(status, "pending" | "unknown")) {
            continue;
        }
        if !manual && status == "pending" {
            let due = v.get("next_reconcile").and_then(Value::as_i64).unwrap_or(0);
            if due > now_ms() as i64 {
                continue;
            }
        }
        targets.push(v.clone());
    }

    let mut resolved: HashMap<String, String> = HashMap::new();

    // 1) 已有 message_id 线索（如 satori-qq 超时错误里带出的内核 msgId）：优先 O(1) message.get 精确点查。
    let mut hint_tasks: Vec<(String, String, String, String)> = Vec::new();
    for t in &targets {
        let rid = t
            .get("receipt_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let lid = t
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cid = t
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if lid.is_empty() || cid.is_empty() {
            continue;
        }
        if let Some(ids) = t.get("message_ids").and_then(Value::as_array) {
            for mid in ids
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .take(4)
            {
                hint_tasks.push((rid.clone(), lid.clone(), cid.clone(), mid.to_string()));
            }
        }
    }
    if !hint_tasks.is_empty() {
        let hint_results =
            futures_util::stream::iter(hint_tasks.into_iter().map(|(rid, lid, cid, mid)| {
                let app = app.clone();
                async move {
                    let found = app
                        .satori
                        .get_message(&lid, &cid, &mid)
                        .await
                        .ok()
                        .flatten();
                    (rid, mid, found)
                }
            }))
            .buffer_unordered(6)
            .collect::<Vec<_>>()
            .await;
        for (rid, _mid, found) in hint_results {
            if resolved.contains_key(&rid) {
                continue;
            }
            let Some(msg) = found else { continue };
            let Some(cand) = Candidate::from_value(&msg) else {
                continue;
            };
            let Some(t) = targets
                .iter()
                .find(|t| t.get("receipt_id").and_then(Value::as_str) == Some(rid.as_str()))
            else {
                continue;
            };
            if candidate_matches(&cand, t, true) {
                resolved.insert(rid, cand.id);
            }
        }
    }

    // 2) 其余按 (login_id, channel_id) 分组：每个群/私聊只拉一次窗口（必要时翻页），不再 N 条回执打 N 次 HTTP。
    let mut groups: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for t in &targets {
        let rid = t.get("receipt_id").and_then(Value::as_str).unwrap_or("");
        if resolved.contains_key(rid) {
            continue;
        }
        let lid = t
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cid = t
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        groups.entry((lid, cid)).or_default().push(t.clone());
    }

    let group_results =
        futures_util::stream::iter(groups.into_iter().map(|((lid, cid), mut rows)| {
            let app = app.clone();
            async move {
                rows.sort_by_key(|r| {
                    (
                        r.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0),
                        r.get("created_at").and_then(Value::as_i64).unwrap_or(0),
                    )
                });
                let (items, online, fetch_err) =
                    fetch_channel_window(&app, &lid, &cid, &rows).await;
                (lid, cid, rows, items, online, fetch_err)
            }
        }))
        .buffer_unordered(6)
        .collect::<Vec<_>>()
        .await;

    let mut group_meta: HashMap<(String, String), (bool, Option<String>)> = HashMap::new();
    let mut group_candidates: Vec<(
        String,
        String,
        Vec<Value>,
        Vec<Candidate>,
        bool,
        Option<String>,
    )> = Vec::new();
    for (lid, cid, rows, items, online, fetch_err) in group_results {
        let mut cands: Vec<Candidate> = items.iter().filter_map(Candidate::from_value).collect();
        cands.sort_by(|a, b| (a.ts_ms, &a.id).cmp(&(b.ts_ms, &b.id)));
        group_meta.insert((lid.clone(), cid.clone()), (online, fetch_err.clone()));
        group_candidates.push((lid, cid, rows, cands, online, fetch_err));
    }
    group_candidates.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));

    // 已确认归属其它已送达回执的消息不可重复认领。
    let mut claimed: HashSet<String> = HashSet::new();
    if let Ok(rows) = app.db.query(
        "SELECT message_ids FROM receipts WHERE status = 'sent' AND updated_at >= ? LIMIT 4000",
        &[SqlVal::Int(now_secs() - 86400)],
    ) {
        for r in rows {
            if let Ok(arr) =
                serde_json::from_str::<Vec<String>>(r.first().map(SqlVal::as_str).unwrap_or("[]"))
            {
                for id in arr {
                    if !id.is_empty() {
                        claimed.insert(id);
                    }
                }
            }
        }
    }
    for mid in resolved.values() {
        claimed.insert(mid.clone());
    }

    for (_lid, _cid, rows, cands, online, _fetch_err) in &group_candidates {
        if !online {
            continue;
        }
        let mut used = vec![false; cands.len()];
        for receipt in rows {
            let rid = receipt
                .get("receipt_id")
                .and_then(Value::as_str)
                .unwrap_or("");
            if resolved.contains_key(rid) {
                continue;
            }
            let own_ids: HashSet<&str> = receipt
                .get("message_ids")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let found = cands.iter().enumerate().position(|(i, c)| {
                !used[i]
                    && (!claimed.contains(&c.id) || own_ids.contains(c.id.as_str()))
                    && candidate_matches(c, receipt, false)
            });
            if let Some(idx) = found {
                used[idx] = true;
                claimed.insert(cands[idx].id.clone());
                resolved.insert(rid.to_string(), cands[idx].id.clone());
            }
        }
    }

    let now = now_secs();
    let now_ms_value = now_ms() as i64;
    let giveup = crate::util::env_var("ACUMEN_RECONCILE_GIVEUP_MS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(180_000);
    let mut patches: Vec<Patch> = Vec::new();
    let mut audits: Vec<Vec<SqlVal>> = Vec::new();

    for t in &targets {
        let rid = t
            .get("receipt_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if rid.is_empty() {
            continue;
        }
        let status = t
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let dismissed = t.get("dismissed_at").and_then(Value::as_i64).unwrap_or(0);
        let prev_attempts = t
            .get("reconcile_attempts")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if let Some(mid) = resolved.get(&rid) {
            let ids_json =
                serde_json::to_string(&vec![mid.clone()]).unwrap_or_else(|_| "[]".into());
            patches.push(Patch {
                receipt_id: rid.clone(),
                status: "sent".into(),
                ids_json,
                detail: "reconciled".into(),
                attempts: prev_attempts,
                next_reconcile: 0,
                resolved_at: now_ms_value,
                dismissed_at: 0,
            });
            audits.push(vec![
                SqlVal::Int(now),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.reconciled".into()),
                SqlVal::Text(format!("receipt_id={rid}")),
            ]);
            continue;
        }

        let lid = t.get("login_id").and_then(Value::as_str).unwrap_or("");
        let cid = t.get("channel_id").and_then(Value::as_str).unwrap_or("");
        let touch_detail = match group_meta.get(&(lid.to_string(), cid.to_string())) {
            Some((false, _)) => "connection offline; retry later".to_string(),
            Some((true, Some(err))) => err.clone(),
            _ => "not observed yet; reconcile retry".to_string(),
        };
        let attempts = prev_attempts + 1;
        let orig_detail = t
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();

        if manual && (status == "failed" || status == "unverified") {
            // 手动核对未找到：保持原终态与忽略标记，绝不制造状态抖动或红角标。
            patches.push(Patch {
                receipt_id: rid,
                status: status.clone(),
                ids_json: "[]".into(),
                detail: t
                    .get("detail")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                attempts,
                next_reconcile: 0,
                resolved_at: t.get("resolved_at").and_then(Value::as_i64).unwrap_or(0),
                dismissed_at: dismissed,
            });
            continue;
        }

        let track_since = t.get("track_since_ms").and_then(Value::as_i64).unwrap_or(0);
        let sent_after = t.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0);
        let created_ms = t.get("created_at").and_then(Value::as_i64).unwrap_or(now) * 1000;
        let base_ms = if track_since > 0 {
            track_since
        } else if sent_after > 0 {
            sent_after
        } else {
            created_ms
        };

        if giveup == 0 {
            // 显式测试开关（ACUMEN_RECONCILE_GIVEUP_MS=0）：保留旧版立即判失败契约，默认生产不启用。
            patches.push(Patch {
                receipt_id: rid.clone(),
                status: "failed".into(),
                ids_json: "[]".into(),
                detail: touch_detail.clone(),
                attempts,
                next_reconcile: 0,
                resolved_at: now_ms_value,
                dismissed_at: dismissed,
            });
            audits.push(vec![
                SqlVal::Int(now),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.failed".into()),
                SqlVal::Text(format!(
                    "receipt_id={rid} attempts={attempts} detail={touch_detail}"
                )),
            ]);
        } else if now_ms_value.saturating_sub(base_ms) > giveup && attempts >= 3 {
            // 默认超期：进入安静的 unverified 终态，绝不把「不确定」伪装成「发送失败」，也永不计入红提示。
            let unverified_detail = if orig_detail.is_empty() {
                format!("reconcile unconfirmed; auto check stopped after {attempts} attempts")
            } else {
                format!("{orig_detail} | reconcile unconfirmed after {attempts} attempts")
            };
            patches.push(Patch {
                receipt_id: rid.clone(),
                status: "unverified".into(),
                ids_json: "[]".into(),
                detail: unverified_detail,
                attempts,
                next_reconcile: 0,
                resolved_at: now_ms_value,
                dismissed_at: dismissed,
            });
            audits.push(vec![
                SqlVal::Int(now),
                SqlVal::Text("host".into()),
                SqlVal::Text("receipt.unverified".into()),
                SqlVal::Text(format!("receipt_id={rid} attempts={attempts}")),
            ]);
        } else {
            let backoff_secs: i64 = match attempts {
                i64::MIN..=1 => 2,
                2 => 4,
                3 => 8,
                4 => 15,
                5 => 30,
                _ => 60,
            };
            let kept_detail = if orig_detail.is_empty() {
                touch_detail
            } else {
                orig_detail.clone()
            };
            patches.push(Patch {
                receipt_id: rid,
                status: "unknown".into(),
                ids_json: "[]".into(),
                detail: kept_detail,
                attempts,
                next_reconcile: now_ms_value + backoff_secs * 1000,
                resolved_at: 0,
                dismissed_at: dismissed,
            });
        }
    }

    if !patches.is_empty() || !audits.is_empty() {
        app.db.exec("BEGIN IMMEDIATE").map_err(|e| e.to_string())?;
        let write_res = (|| -> Result<(), String> {
            if !patches.is_empty() {
                let rows: Vec<Vec<SqlVal>> = patches
                    .iter()
                    .map(|p| {
                        vec![
                            SqlVal::Text(p.status.clone()),
                            SqlVal::Text(p.ids_json.clone()),
                            SqlVal::Text(p.detail.clone()),
                            SqlVal::Int(p.attempts),
                            SqlVal::Int(p.next_reconcile),
                            SqlVal::Int(p.resolved_at),
                            SqlVal::Int(p.dismissed_at),
                            SqlVal::Int(now),
                            SqlVal::Text(p.receipt_id.clone()),
                        ]
                    })
                    .collect();
                app.db.execute_batch(
                    "UPDATE receipts SET status=?, message_ids=?, detail=?, reconcile_attempts=?, next_reconcile=?, resolved_at=?, dismissed_at=?, updated_at=? WHERE receipt_id=?",
                    &rows,
                )?;
            }
            if !audits.is_empty() {
                app.db.execute_batch(
                    "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                    &audits,
                )?;
            }
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = app.db.exec("ROLLBACK");
            return Err(e);
        }
        app.db.exec("COMMIT").map_err(|e| e.to_string())?;
        for p in &patches {
            if let Some(v) = all_by_id.get_mut(&p.receipt_id) {
                apply_patch_to_json(v, p);
            }
        }
    }

    let mut out = Vec::new();
    let mut seen_out = HashSet::new();
    for id in sorted_ids {
        if seen_out.insert(id) {
            if let Some(v) = all_by_id.get(id) {
                out.push(v.clone());
            }
        }
    }
    Ok(out)
}

async fn fetch_channel_window(
    app: &Arc<App>,
    login_id: &str,
    channel_id: &str,
    rows: &[Value],
) -> (Vec<Value>, bool, Option<String>) {
    if channel_id.trim().is_empty() {
        return (
            Vec::new(),
            true,
            Some("reconcile failed: empty channel_id".into()),
        );
    }
    let online = app
        .satori
        .connections
        .read()
        .unwrap()
        .contains_key(login_id);
    if !online {
        return (Vec::new(), false, None);
    }
    let oldest_ms = rows
        .iter()
        .map(|r| {
            let s = r.get("sent_after_ms").and_then(Value::as_i64).unwrap_or(0);
            if s > 0 {
                s
            } else {
                r.get("created_at").and_then(Value::as_i64).unwrap_or(0) * 1000
            }
        })
        .min()
        .unwrap_or(0);
    let max_pages = crate::util::env_var("ACUMEN_RECONCILE_MAX_PAGES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(6)
        .clamp(1, 12);
    let mut items: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut cursor: Option<String> = None;
    for _page in 0..max_pages {
        match app
            .satori
            .list_messages_page(login_id, channel_id, 100, cursor.as_deref(), 10)
            .await
        {
            Ok((page_items, next)) => {
                let page_len = page_items.len();
                if page_len == 0 {
                    break;
                }
                let mut min_ts = i64::MAX;
                let before_len = items.len();
                for m in page_items {
                    let ts = value_ts_ms(&m);
                    if ts > 0 {
                        min_ts = min_ts.min(ts);
                    }
                    let mid = m.get("id").map(id_string).unwrap_or_default();
                    if mid.is_empty() || seen.insert(mid) {
                        items.push(m);
                    }
                }
                if items.len() == before_len || page_len < 100 {
                    break;
                }
                let cur = next.unwrap_or_default();
                if cur.is_empty() || cursor.as_deref() == Some(cur.as_str()) {
                    break;
                }
                cursor = Some(cur);
                if oldest_ms > 0 && min_ts != i64::MAX && min_ts <= oldest_ms - 5000 {
                    break;
                }
            }
            Err(e) => {
                if items.is_empty() {
                    return (
                        Vec::new(),
                        true,
                        Some(format!("reconcile failed: {}", e.message)),
                    );
                }
                break;
            }
        }
    }
    (items, true, None)
}

fn id_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// 单遍 XML 实体解码（&amp; 不会二次解码成标签，&quot; 正确还原为双引号）。
fn xml_unescape(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            let tail = &bytes[i..];
            let entity: Option<(&[u8], char)> = if tail.starts_with(b"&amp;") {
                Some((b"&amp;", '&'))
            } else if tail.starts_with(b"&lt;") {
                Some((b"&lt;", '<'))
            } else if tail.starts_with(b"&gt;") {
                Some((b"&gt;", '>'))
            } else if tail.starts_with(b"&quot;") {
                Some((b"&quot;", '"'))
            } else if tail.starts_with(b"&#39;") {
                Some((b"&#39;", '\''))
            } else if tail.starts_with(b"&apos;") {
                Some((b"&apos;", '\''))
            } else {
                None
            };
            if let Some((pat, ch)) = entity {
                out.push_str(&input[last..i]);
                out.push(ch);
                i += pat.len();
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&input[last..]);
    out
}

fn strip_xml(content: &str) -> String {
    let bytes = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut last = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'<' {
            if let Some(end) = content[i..].find('>') {
                out.push_str(&content[last..i]);
                i += end + 1;
                last = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&content[last..]);
    xml_unescape(&out)
}

fn value_ts_ms(msg: &Value) -> i64 {
    for key in ["timestamp", "created_at", "time"] {
        if let Some(v) = msg.get(key) {
            let n = v
                .as_i64()
                .or_else(|| v.as_f64().map(|f| f as i64))
                .unwrap_or(0);
            if n > 0 {
                return if n > 1_000_000_000_000 { n } else { n * 1000 };
            }
        }
    }
    0
}

#[derive(Debug, Clone)]
struct MediaEl {
    kind: String,
    file_size: i64,
    name: String,
}

#[derive(Debug, Clone)]
struct Candidate {
    id: String,
    ts_ms: i64,
    channel_id: String,
    channel_type: Option<i64>,
    sender: String,
    raw_trim: String,
    plain: String,
    media: Vec<MediaEl>,
}

fn parse_media_elements(content: &str) -> Vec<MediaEl> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(rel_end) = content[i..].find('>') else {
            break;
        };
        let inner = content[i + 1..i + rel_end].trim();
        i += rel_end + 1;
        if inner.starts_with('/') || inner.starts_with('!') || inner.starts_with('?') {
            continue;
        }
        let name_end = inner
            .bytes()
            .position(|b| !(b.is_ascii_alphanumeric()))
            .unwrap_or(inner.len());
        let tag = &inner[..name_end];
        let kind = match tag {
            "video" => "video",
            "img" | "image" => "img",
            "file" => "file",
            "audio" | "record" => "audio",
            _ => continue,
        };
        let mut file_size = 0i64;
        let mut name = String::new();
        let rest = &inner[name_end..];
        let rb = rest.as_bytes();
        let mut j = 0usize;
        while j < rb.len() {
            while j < rb.len() && (rb[j].is_ascii_whitespace() || rb[j] == b'/') {
                j += 1;
            }
            let ks = j;
            while j < rb.len() && (rb[j].is_ascii_alphanumeric() || rb[j] == b'-' || rb[j] == b'_')
            {
                j += 1;
            }
            if j == ks {
                j += 1;
                continue;
            }
            let key = &rest[ks..j];
            while j < rb.len() && rb[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= rb.len() || rb[j] != b'=' {
                continue;
            }
            j += 1;
            while j < rb.len() && rb[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= rb.len() || (rb[j] != b'"' && rb[j] != b'\'') {
                continue;
            }
            let quote = rb[j];
            j += 1;
            let vs = j;
            while j < rb.len() && rb[j] != quote {
                j += 1;
            }
            if j > rb.len() {
                break;
            }
            let val = xml_unescape(&rest[vs..j]);
            if j < rb.len() {
                j += 1;
            }
            match key {
                "file-size" | "file_size" => {
                    file_size = val.parse::<i64>().unwrap_or(0);
                }
                "name" => {
                    name = val;
                }
                _ => {}
            }
        }
        out.push(MediaEl {
            kind: kind.to_string(),
            file_size,
            name,
        });
    }
    out
}

impl Candidate {
    fn from_value(msg: &Value) -> Option<Self> {
        if msg.get("local_only").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let id = msg.get("id").map(id_string).unwrap_or_default();
        if id.is_empty() {
            return None;
        }
        let content = msg.get("content").and_then(Value::as_str).unwrap_or("");
        let sender = [
            msg.pointer("/user/id").map(id_string),
            msg.get("self_id").map(id_string),
            msg.get("user_id").map(id_string),
        ]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .unwrap_or_default();
        let channel_type = msg.pointer("/channel/type").and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        });
        Some(Self {
            id,
            ts_ms: value_ts_ms(msg),
            channel_id: msg_channel_id(msg),
            channel_type,
            sender,
            raw_trim: content.trim().to_string(),
            plain: strip_xml(content).trim().to_string(),
            media: parse_media_elements(content),
        })
    }
}

fn msg_channel_id(msg: &Value) -> String {
    msg.pointer("/channel/id")
        .map(id_string)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            msg.get("channel_id")
                .map(id_string)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
}

fn same_wire_channel(a: &str, b: &str, is_group: bool) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    if is_group {
        strip_group_prefix(a) == strip_group_prefix(b)
    } else {
        strip_private_prefix(a) == strip_private_prefix(b)
            && (a.starts_with("private:")) == (b.starts_with("private:"))
    }
}

fn media_kind_compatible(want: &str, actual: &str) -> bool {
    want == actual || (want == "video" && actual == "file") || (want == "file" && actual == "video")
}

fn expected_media_kind(receipt: &Value, text: &str) -> String {
    let mk = receipt
        .get("media_kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if !mk.is_empty() {
        return mk.to_string();
    }
    if !text.starts_with("__file__:") {
        return String::new();
    }
    let lower = text.to_ascii_lowercase();
    if lower.ends_with(".mp4")
        || lower.ends_with(".mov")
        || lower.ends_with(".webm")
        || lower.ends_with(".mkv")
    {
        "video".into()
    } else if lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
    {
        "img".into()
    } else if lower.ends_with(".mp3")
        || lower.ends_with(".wav")
        || lower.ends_with(".m4a")
        || lower.ends_with(".ogg")
        || lower.ends_with(".flac")
    {
        "audio".into()
    } else {
        "file".into()
    }
}

fn candidate_matches(c: &Candidate, receipt: &Value, hint_trusted: bool) -> bool {
    let channel_id = receipt
        .get("channel_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let group_id = receipt
        .get("group_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let self_id = receipt.get("self_id").and_then(Value::as_str).unwrap_or("");
    let text = receipt.get("text").and_then(Value::as_str).unwrap_or("");
    let sent_after_ms = receipt
        .get("sent_after_ms")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let is_group = !group_id.is_empty()
        || (channel_id.ends_with("@chatroom") && !channel_id.starts_with("private:"));

    // 1) 落点严格校验：channel.type 与 channel.id 必须与目标会话一致。
    if let Some(ct) = c.channel_type {
        let want_type = if is_group { 0 } else { 1 };
        if ct != want_type {
            return false;
        }
    }
    if !same_wire_channel(&c.channel_id, channel_id, is_group) {
        return false;
    }

    // 2) 发送者必须是机器人自己。
    if !self_id.is_empty() && c.sender != self_id {
        return false;
    }

    // 3) 时间戳必须存在且不早于发送起点（容许 5s 时钟/秒截断误差）。
    if c.ts_ms <= 0 {
        return false;
    }
    if sent_after_ms > 0 && c.ts_ms + 5000 < sent_after_ms {
        return false;
    }
    if hint_trusted {
        return true;
    }

    // 4) 内容/媒体精确匹配。
    let expected_kind = expected_media_kind(receipt, text);
    if text.starts_with("__file__:") || !expected_kind.is_empty() {
        if c.media.is_empty() {
            return false;
        }
        let expected_size = receipt
            .get("media_size")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let expected_name = text.strip_prefix("__file__:").unwrap_or("").trim();
        return c.media.iter().any(|el| {
            if !media_kind_compatible(&expected_kind, &el.kind) {
                return false;
            }
            if expected_size > 0 && el.file_size > 0 {
                return el.file_size == expected_size;
            }
            if !el.name.is_empty() && !expected_name.is_empty() {
                return el.name == expected_name;
            }
            if !expected_name.is_empty() && c.raw_trim.contains(expected_name) {
                return true;
            }
            hint_trusted
        });
    }
    let trimmed_text = text.trim();
    if !trimmed_text.is_empty()
        && (c.raw_trim == text || c.raw_trim == trimmed_text || c.plain == trimmed_text)
    {
        return true;
    }
    if text.contains('<') {
        let receipt_plain = strip_xml(text).trim().to_string();
        if !receipt_plain.is_empty() && c.plain == receipt_plain {
            return true;
        }
        if let (Some(a), Some(b)) = (
            xml_tag_attr(&c.raw_trim, "emoji_id"),
            xml_tag_attr(text, "emoji_id"),
        ) {
            if !a.is_empty() && a == b {
                return true;
            }
        }
    }
    false
}

fn xml_tag_attr(content: &str, want: &str) -> Option<String> {
    for alias in [want, &want.replace('_', "-")] {
        let needle = format!("{alias}=");
        let mut rest = content;
        while let Some(pos) = rest.find(&needle) {
            let after = &rest[pos + needle.len()..];
            let after = after.trim_start();
            let Some(q) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                rest = &rest[pos + needle.len()..];
                continue;
            };
            let body = &after[q.len_utf8()..];
            if let Some(end) = body.find(q) {
                let val = xml_unescape(&body[..end]);
                if !val.is_empty() {
                    return Some(val);
                }
            }
            rest = &rest[pos + needle.len()..];
        }
    }
    None
}

/// 从平台返回的错误文本里提取 message_id 线索（satori-qq 超时时会写 message_id=<内核 msgId>）。
pub fn extract_message_id_hints(message: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bytes = message.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(rel) = message[pos..].find("message_id") else {
            break;
        };
        let mut j = pos + rel + "message_id".len();
        while j < bytes.len()
            && (bytes[j].is_ascii_whitespace() || matches!(bytes[j], b':' | b'=' | b'"' | b'\''))
        {
            j += 1;
        }
        let start = j;
        while j < bytes.len()
            && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_')
        {
            j += 1;
        }
        if j > start {
            let token = &message[start..j];
            if token.len() >= 2 && !token.starts_with("message") && !out.iter().any(|s| s == token)
            {
                out.push(token.to_string());
                if out.len() >= 4 {
                    break;
                }
            }
        }
        pos = j.max(pos + rel + 10);
    }
    out
}

async fn finish_retry_failure(
    app: &Arc<App>,
    receipt_id: &str,
    attempts_after: i64,
    sent_after: i64,
    created_at: i64,
    error: &crate::satori::SatoriError,
) {
    let now_ms_value = now_ms() as i64;
    if let Some(delay) = error.retry_unsent_ms {
        let base_ms = if sent_after > 0 {
            sent_after
        } else {
            created_at * 1000
        };
        let elapsed = now_ms_value - base_ms;
        if attempts_after < RETRY_MAX_ATTEMPTS && elapsed < RETRY_WINDOW_MS {
            let remaining = RETRY_WINDOW_MS - elapsed;
            let wait = (delay as i64).clamp(500, 60_000).min(remaining.max(500));
            let _ = app.db.execute(
                "UPDATE receipts SET retry_attempts=?, detail=?, next_reconcile=?, updated_at=? WHERE receipt_id=? AND status='pending' AND dismissed_at=0",
                &[SqlVal::Int(attempts_after), SqlVal::Text(error.message.clone()), SqlVal::Int(now_ms_value + wait), SqlVal::Int(now_secs()), SqlVal::Text(receipt_id.to_string())],
            );
            return;
        }
        let detail = format!(
            "自动重试 {} 次后仍未发出：{}",
            attempts_after, error.message
        );
        let _ = mark(app, receipt_id, "failed", &[], &detail, true, 0);
        return;
    }
    if error.ambiguous {
        let hint_ids = extract_message_id_hints(&error.message);
        let _ = mark(
            app,
            receipt_id,
            "unknown",
            &hint_ids,
            &error.message,
            false,
            now_ms_value + 1200,
        );
    } else {
        let _ = mark(app, receipt_id, "failed", &[], &error.message, true, 0);
    }
}

async fn process_retry_batch(
    app: &Arc<App>,
    rid: String,
    payload_json: String,
    attempts: i64,
    sent_after: i64,
    created_at: i64,
) {
    let Some(current) = by_id(app, &rid) else {
        return;
    };
    if current.get("status").and_then(Value::as_str) != Some("pending") {
        return;
    }
    if current
        .get("dismissed_at")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        > 0
    {
        return;
    }
    if current.get("retry_pending").and_then(Value::as_bool) != Some(true) {
        return;
    }
    let payload: RetryPayload = match serde_json::from_str(&payload_json) {
        Ok(p) => p,
        Err(e) => {
            let _ = mark(
                app,
                &rid,
                "failed",
                &[],
                &format!("自动重试载荷损坏：{e}"),
                true,
                0,
            );
            return;
        }
    };
    let grant = payload.grant.clone();
    let target = Target {
        channel: payload.target.channel.clone(),
        group_id: payload.target.group_id.clone(),
        user_id: payload.target.user_id.clone(),
        cross: payload.target.cross,
    };
    let attempts_after = attempts + 1;
    let send_result: Result<(Vec<String>, String), crate::satori::SatoriError> =
        match payload.kind.as_str() {
            "file" => {
                let Some(file) = payload.file.as_ref() else {
                    let _ = mark(app, &rid, "failed", &[], "自动重试缺少文件信息", true, 0);
                    return;
                };
                let base = app.instance.plugin_data_dir(&payload.feature);
                let canonical = match base.join(&file.rel).canonicalize() {
                    Ok(path) => path,
                    Err(e) => {
                        let _ = mark(
                            app,
                            &rid,
                            "failed",
                            &[],
                            &format!("自动重试时文件已不存在：{e}"),
                            true,
                            0,
                        );
                        return;
                    }
                };
                let base_canon = base.canonicalize().unwrap_or(base);
                if !canonical.starts_with(&base_canon) {
                    let _ = mark(app, &rid, "failed", &[], "自动重试文件路径越界", true, 0);
                    return;
                }
                let bytes = match std::fs::read(&canonical) {
                    Ok(b) => b,
                    Err(e) => {
                        let _ = mark(
                            app,
                            &rid,
                            "failed",
                            &[],
                            &format!("自动重试读取文件失败：{e}"),
                            true,
                            0,
                        );
                        return;
                    }
                };
                match app
                    .satori
                    .upload_file(&grant.login_id, &file.name, &file.mime, bytes)
                    .await
                {
                    Ok(uploaded) => {
                        let content = build_file_content(
                            &uploaded,
                            &file.name,
                            file.as_image,
                            file.as_sticker,
                            file.as_video,
                            file.as_audio,
                        );
                        match app
                            .satori
                            .send_content(
                                &grant.login_id,
                                &target.channel,
                                target.group_id.as_deref(),
                                target.user_id.as_deref(),
                                &content,
                                payload.reply_to.as_deref(),
                            )
                            .await
                        {
                            Ok(ids) => Ok((ids, file.marker.clone())),
                            Err(error) => Err(error),
                        }
                    }
                    Err(error) => Err(error),
                }
            }
            "content" => match app
                .satori
                .send_content(
                    &grant.login_id,
                    &target.channel,
                    target.group_id.as_deref(),
                    target.user_id.as_deref(),
                    &payload.text,
                    payload.reply_to.as_deref(),
                )
                .await
            {
                Ok(ids) => Ok((ids, payload.text.clone())),
                Err(error) => Err(error),
            },
            _ => match app
                .satori
                .send(
                    &grant,
                    &target.channel,
                    target.group_id.as_deref(),
                    target.user_id.as_deref(),
                    &payload.text,
                    payload.reply_to.as_deref(),
                )
                .await
            {
                Ok(ids) => Ok((ids, payload.text.clone())),
                Err(error) => Err(error),
            },
        };
    match send_result {
        Ok((ids, log_text)) => {
            let _ = mark(app, &rid, "sent", &ids, "", true, 0);
            let _ = app.db.execute(
                "UPDATE receipts SET retry_attempts=? WHERE receipt_id=?",
                &[SqlVal::Int(attempts_after), SqlVal::Text(rid.clone())],
            );
            let is_file = payload.kind == "file";
            let out_kind = payload
                .file
                .as_ref()
                .map(|f| f.outbound_kind.as_str())
                .unwrap_or("text");
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(),
                ts_ms: crate::util::now_ms(),
                channel_id: target.channel.clone(),
                group_id: target.group_id.clone(),
                kind: out_kind.to_string(),
                text: log_text.clone(),
                message_ids: ids.clone(),
                feature: payload.feature.clone(),
            });
            crate::eventlog::outbound(
                app,
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &log_text,
                &payload.feature,
                out_kind,
                &ids,
                payload.reply_to.as_deref(),
            );
            dispatch_sent(
                app,
                &payload.feature,
                &grant,
                &rid,
                &ids,
                &log_text,
                &target,
                payload.reply_to.as_deref(),
            );
            let _ = is_file;
        }
        Err(error) => {
            finish_retry_failure(app, &rid, attempts_after, sent_after, created_at, &error).await
        }
    }
}

pub async fn retry_loop(app: Arc<App>) {
    tokio::time::sleep(Duration::from_millis(900)).await;
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let now_ms_value = now_ms() as i64;
        let due = app.db.query(
            "SELECT receipt_id, retry_payload, retry_attempts, sent_after_ms, created_at FROM receipts WHERE status='pending' AND dismissed_at=0 AND next_reconcile <= ? AND COALESCE(retry_payload, '') != '' ORDER BY next_reconcile ASC LIMIT 16",
            &[SqlVal::Int(now_ms_value)],
        ).unwrap_or_default();
        if due.is_empty() {
            continue;
        }
        let jobs: Vec<_> = due
            .into_iter()
            .map(|row| {
                let rid = row_str(&row, 0).to_string();
                let payload = row_str(&row, 1).to_string();
                let attempts = row_int(&row, 2);
                let sent_after = row_int(&row, 3);
                let created_at = row_int(&row, 4);
                let app = app.clone();
                async move {
                    process_retry_batch(&app, rid, payload, attempts, sent_after, created_at).await
                }
            })
            .collect();
        futures_util::stream::iter(jobs)
            .buffer_unordered(4)
            .collect::<Vec<_>>()
            .await;
    }
}

pub async fn reconcile_loop(app: Arc<App>) {
    // 启动后先给发送链路 1s 稳定窗口；interval Skip 保证慢批次不堆积、不并发重入。
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        ticker.tick().await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let now_ms_value = now_ms() as i64;
        let due = app.db.query(
            "SELECT receipt_id FROM receipts INDEXED BY idx_receipts_due_reconcile WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 AND next_reconcile <= ? AND COALESCE(retry_payload, '') = '' ORDER BY next_reconcile ASC LIMIT 32",
            &[SqlVal::Int(now_ms_value)],
        ).unwrap_or_default();
        if due.is_empty() {
            continue;
        }
        let ids: Vec<String> = due
            .iter()
            .map(|r| r.first().map(SqlVal::as_str).unwrap_or("").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if ids.is_empty() {
            continue;
        }
        if let Err(error) = reconcile_many(&app, &ids, false).await {
            app.log_line(&format!("receipt reconcile batch failed: {error}"));
        }
    }
}

/// 解析发送账号：只接受显式绑定（login_id 或 platform+adapter），或沿用当前事件上下文的登录。
/// 后台授权没有上下文登录时必须显式给出平台/账号；解析不到或多账号歧义直接报错，绝不猜。
pub fn effective_grant(
    app: &App,
    worker: &Arc<Worker>,
    grant: &Grant,
    params: &Value,
) -> Result<Grant, ProtoError> {
    let req_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let req_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let req_adapter = params
        .get("adapter")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    if req_login.is_empty() && req_platform.is_empty() {
        if grant.login_id.is_empty() {
            return Err(ProtoError::new(
                "target_platform_required",
                "background send requires explicit platform or login_id",
            ));
        }
        return Ok(grant.clone());
    }
    if !req_login.is_empty()
        && req_login == grant.login_id
        && (req_platform.is_empty() || req_platform == grant.platform)
    {
        if !grant.login_id.is_empty() {
            return Ok(grant.clone());
        }
    }
    let conn = app
        .satori
        .resolve_connection(req_platform, req_adapter, req_login)
        .map_err(|(code, message)| ProtoError::new(code, message))?;
    if !grant.login_id.is_empty()
        && conn.login_id != grant.login_id
        && !worker.manifest.requires_permission("broadcast")
    {
        return Err(ProtoError::new(
            "permission_denied",
            "explicit target login requires broadcast permission",
        ));
    }
    let mut next = grant.clone();
    next.login_id = conn.login_id.clone();
    next.platform = conn.platform.clone();
    next.adapter = conn.adapter.clone();
    next.self_id = conn.self_id.clone();
    Ok(next)
}

const RETRY_MAX_ATTEMPTS: i64 = 5;
const RETRY_WINDOW_MS: i64 = 300_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RetryTarget {
    channel: String,
    group_id: Option<String>,
    user_id: Option<String>,
    cross: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RetryFile {
    rel: String,
    name: String,
    mime: String,
    as_image: bool,
    as_sticker: bool,
    as_video: bool,
    as_audio: bool,
    marker: String,
    media_kind: String,
    outbound_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RetryPayload {
    kind: String,
    grant: Grant,
    target: RetryTarget,
    text: String,
    reply_to: Option<String>,
    feature: String,
    file: Option<RetryFile>,
}

fn build_file_content(
    uploaded: &str,
    name: &str,
    as_image: bool,
    as_sticker: bool,
    as_video: bool,
    as_audio: bool,
) -> String {
    if as_sticker {
        // satori-qq 认 sub-type=1 为收藏/自定义表情：群里显示为一张小表情，而不是大图。
        format!(
            "<img src=\"{}\" name=\"{}\" sub-type=\"1\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else if as_image {
        format!(
            "<img src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else if as_video {
        format!(
            "<video src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else if as_audio {
        format!(
            "<audio src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    } else {
        format!(
            "<file src=\"{}\" name=\"{}\"/>",
            xml_attr_escape(uploaded),
            xml_attr_escape(name)
        )
    }
}

fn schedule_retry(
    app: &Arc<App>,
    receipt_id: &str,
    payload: &RetryPayload,
    delay_ms: u64,
    detail: &str,
) -> Result<Option<Value>, ProtoError> {
    let now_ms_value = now_ms() as i64;
    let delay = delay_ms.clamp(500, 60_000) as i64;
    let payload_json =
        serde_json::to_string(payload).map_err(|e| ProtoError::new("internal", e.to_string()))?;
    app.db.execute(
        "UPDATE receipts SET status='pending', message_ids='[]', detail=?, next_reconcile=?, retry_payload=?, updated_at=? WHERE receipt_id=?",
        &[SqlVal::Text(detail.to_string()), SqlVal::Int(now_ms_value + delay), SqlVal::Text(payload_json), SqlVal::Int(now_secs()), SqlVal::Text(receipt_id.to_string())],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(by_id(app, receipt_id))
}

fn settle_send_error(
    app: &Arc<App>,
    params: &Value,
    receipt_id: &str,
    error: &crate::satori::SatoriError,
    payload: Option<RetryPayload>,
) -> Result<Value, ProtoError> {
    if let Some(delay) = error.retry_unsent_ms {
        if let Some(payload) = payload.as_ref() {
            if let Some(value) = schedule_retry(app, receipt_id, payload, delay, &error.message)? {
                return Ok(value);
            }
        }
    }
    if error.ambiguous && !strict_http_failed(params, &error.message) {
        let next = now_ms() as i64 + 1200;
        let hint_ids = extract_message_id_hints(&error.message);
        let _ = mark(
            app,
            receipt_id,
            "unknown",
            &hint_ids,
            &error.message,
            false,
            next,
        );
        Err(ProtoError::new(
            "send_unknown",
            format!("{} (receipt {receipt_id})", error.message),
        ))
    } else {
        let _ = mark(app, receipt_id, "failed", &[], &error.message, true, 0);
        Err(ProtoError::new("send_failed", error.message.clone()))
    }
}

pub async fn send_message(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    crate::services::require_perm(worker, "send_message")?;
    let grant = crate::services::require_grant(app, worker, &params)?;
    let grant = effective_grant(app, worker, &grant, &params)?;
    let raw_text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let content = params
        .get("content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string);
    let text = if content.is_some() {
        content.clone().unwrap_or_default()
    } else {
        raw_text.clone()
    };
    if text.trim().is_empty() || text.chars().count() > 20_000 {
        return Err(ProtoError::new(
            "bad_params",
            "text must be 1..=20000 chars",
        ));
    }
    let target = resolve_target(worker, &grant, &params)?;
    check_broadcast_scope(app, &grant, &target)?;
    let reply_to = params
        .get("reply_to")
        .and_then(Value::as_str)
        .map(str::to_string);
    let op_id = params
        .get("op_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let idem = idem_key(worker, &grant, &target, &op_id);
    let (receipt_id_tmp, existing) = begin_receipt(
        app,
        worker,
        &grant,
        &target,
        &text,
        reply_to.as_deref(),
        &op_id,
        &idem,
        "",
        0,
    )?;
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
    app.db
        .execute(
            "UPDATE receipts SET sent_after_ms=?, track_since_ms=? WHERE receipt_id=?",
            &[
                SqlVal::Int(send_started),
                SqlVal::Int(send_started),
                SqlVal::Text(receipt_id.clone()),
            ],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    let retry_payload = RetryPayload {
        kind: if content.is_some() {
            "content".into()
        } else {
            "text".into()
        },
        grant: grant.clone(),
        target: RetryTarget {
            channel: target.channel.clone(),
            group_id: target.group_id.clone(),
            user_id: target.user_id.clone(),
            cross: target.cross,
        },
        text: text.clone(),
        reply_to: reply_to.clone(),
        feature: worker.feature.clone(),
        file: None,
    };
    let send_result = if content.is_some() {
        app.satori
            .send_content(
                &grant.login_id,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &text,
                reply_to.as_deref(),
            )
            .await
    } else {
        app.satori
            .send(
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &text,
                reply_to.as_deref(),
            )
            .await
    };
    match send_result {
        Ok(ids) => {
            let value = mark(app, &receipt_id, "sent", &ids, "", true, 0)?
                .unwrap_or_else(|| json!({"receipt_id": receipt_id, "status": "sent"}));
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(),
                ts_ms: crate::util::now_ms(),
                channel_id: target.channel.clone(),
                group_id: target.group_id.clone(),
                kind: "text".into(),
                text: text.clone(),
                message_ids: ids.clone(),
                feature: worker.feature.clone(),
            });
            crate::eventlog::outbound(
                app,
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &text,
                &worker.feature,
                "text",
                &ids,
                reply_to.as_deref(),
            );
            dispatch_sent(
                app,
                &worker.feature,
                &grant,
                &receipt_id,
                &ids,
                &text,
                &target,
                reply_to.as_deref(),
            );
            Ok(value)
        }
        Err(error) => settle_send_error(app, &params, &receipt_id, &error, Some(retry_payload)),
    }
}

fn dispatch_sent(
    app: &Arc<App>,
    feature: &str,
    grant: &Grant,
    receipt_id: &str,
    ids: &[String],
    text: &str,
    target: &Target,
    reply_to: Option<&str>,
) {
    if grant.trigger_message_id.is_empty() {
        return;
    }
    let index = app.index();
    let data = json!({
        "receipt_id": receipt_id, "message_ids": ids, "trigger_message_id": grant.trigger_message_id,
        "channel_id": target.channel, "group_id": target.group_id, "login_id": grant.login_id,
        "platform": grant.platform, "sender_feature": feature, "text": text,
        "reply_to": reply_to, "target_user_id": target.user_id, "cross": target.cross,
    });
    let source = crate::event::InboundEvent {
        topic: "message.sent".into(),
        event_id: format!("sent:{receipt_id}"),
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(),
        channel_id: target.channel.clone(),
        group_id: target.group_id.clone(),
        user_id: grant.actor.user_id.clone(),
        message_id: grant.trigger_message_id.clone(),
        text: text.to_string(),
        reply_to: reply_to.map(str::to_string),
        segments: Value::Null,
        raw: data.clone(),
        timestamp: now_secs(),
        received_at: now_ms(),
        is_self: false,
        actor: Some(grant.actor.clone()),
        call_chain: Vec::new(),
        skip_features: Vec::new(),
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
            app2.supervisor
                .notify_ensured(&app2, &feature, "message.sent", data2, &source2)
                .await;
        });
    }
}

/// 明确拒收的 HTTP 状态（429/503）：插件显式声明 strict_http_failure 时按失败处理，
/// 可马上用同幂等键重试；未声明的调用仍按回执不明确处理，绝不冒重复发送风险。
fn strict_http_failed(params: &Value, message: &str) -> bool {
    params
        .get("strict_http_failure")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        && (message.contains("HTTP 503") || message.contains("HTTP 429"))
}

fn xml_attr_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub async fn send_file(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    crate::services::require_perm(worker, "send_file")?;
    let grant = crate::services::require_grant(app, worker, &params)?;
    let grant = effective_grant(app, worker, &grant, &params)?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "path required"))?;
    if !acumen_proto::safe_relative_path(rel) {
        return Err(ProtoError::new("bad_params", "unsafe file path"));
    }
    let base = app.instance.plugin_data_dir(&worker.feature);
    let candidate = base.join(rel);
    let canonical = candidate
        .canonicalize()
        .map_err(|e| ProtoError::new("not_found", format!("file not found: {e}")))?;
    let base_canon = base.canonicalize().unwrap_or(base.clone());
    if !canonical.starts_with(&base_canon) {
        return Err(ProtoError::new(
            "bad_params",
            "file path escapes plugin data directory",
        ));
    }
    let max_bytes = crate::util::env_var("ACUMEN_SEND_FILE_MAX_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(|mb| mb.clamp(64, 1024) as usize * 1024 * 1024)
        .unwrap_or(512 * 1024 * 1024);
    let meta_len = std::fs::metadata(&canonical).map(|m| m.len()).unwrap_or(0) as usize;
    if meta_len > max_bytes {
        return Err(ProtoError::new(
            "too_large",
            format!("file exceeds {} MiB", max_bytes / (1024 * 1024)),
        ));
    }
    let bytes =
        std::fs::read(&canonical).map_err(|e| ProtoError::new("io", format!("read file: {e}")))?;
    if bytes.len() > max_bytes {
        return Err(ProtoError::new(
            "too_large",
            format!("file exceeds {} MiB", max_bytes / (1024 * 1024)),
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
        .unwrap_or_else(|| "file.bin".into());
    let mime = params
        .get("mime")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if name.ends_with(".pdf") {
                "application/pdf".into()
            } else {
                "application/octet-stream".into()
            }
        });
    let target = resolve_target(worker, &grant, &params)?;
    check_broadcast_scope(app, &grant, &target)?;
    let reply_to = params
        .get("reply_to")
        .and_then(Value::as_str)
        .map(str::to_string);
    let op_id = params
        .get("op_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let idem = idem_key(worker, &grant, &target, &op_id);
    let as_image = params
        .get("image")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let as_sticker = as_image
        && params
            .get("sticker")
            .and_then(Value::as_bool)
            .unwrap_or(false);
    let as_video = params
        .get("video")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let as_audio = params
        .get("audio")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let marker = format!("__file__:{name}");
    let media_kind = if as_video {
        "video"
    } else if as_image {
        "img"
    } else if as_audio {
        "audio"
    } else {
        "file"
    };
    let file_size = bytes.len() as i64;
    let (receipt_id_tmp, existing) = begin_receipt(
        app,
        worker,
        &grant,
        &target,
        &marker,
        reply_to.as_deref(),
        &op_id,
        &idem,
        media_kind,
        file_size,
    )?;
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
    let outbound_kind = if as_sticker {
        "sticker"
    } else if as_image {
        "image"
    } else if as_video {
        "video"
    } else if as_audio {
        "audio"
    } else {
        "file"
    };
    let retry_payload = RetryPayload {
        kind: "file".into(),
        grant: grant.clone(),
        target: RetryTarget {
            channel: target.channel.clone(),
            group_id: target.group_id.clone(),
            user_id: target.user_id.clone(),
            cross: target.cross,
        },
        text: marker.clone(),
        reply_to: reply_to.clone(),
        feature: worker.feature.clone(),
        file: Some(RetryFile {
            rel: rel.to_string(),
            name: name.clone(),
            mime: mime.clone(),
            as_image,
            as_sticker,
            as_video,
            as_audio,
            marker: marker.clone(),
            media_kind: media_kind.to_string(),
            outbound_kind: outbound_kind.to_string(),
        }),
    };
    let uploaded = match app
        .satori
        .upload_file(&grant.login_id, &name, &mime, bytes)
        .await
    {
        Ok(resource) => resource,
        Err(error) => {
            let wrapped = crate::satori::SatoriError {
                message: format!("upload failed: {}", error.message),
                ambiguous: false,
                retry_unsent_ms: error.retry_unsent_ms,
            };
            return settle_send_error(app, &params, &receipt_id, &wrapped, Some(retry_payload));
        }
    };
    let content = build_file_content(&uploaded, &name, as_image, as_sticker, as_video, as_audio);
    let send_started = now_ms() as i64;
    app.db
        .execute(
            "UPDATE receipts SET sent_after_ms=?, track_since_ms=? WHERE receipt_id=?",
            &[
                SqlVal::Int(send_started),
                SqlVal::Int(send_started),
                SqlVal::Text(receipt_id.clone()),
            ],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    match app
        .satori
        .send_content(
            &grant.login_id,
            &target.channel,
            target.group_id.as_deref(),
            target.user_id.as_deref(),
            &content,
            reply_to.as_deref(),
        )
        .await
    {
        Ok(ids) => {
            let value = mark(app, &receipt_id, "sent", &ids, "", true, 0)?
                .unwrap_or_else(|| json!({"receipt_id": receipt_id, "status": "sent"}));
            app.record_outbound(crate::app::OutboundRecord {
                event_id: grant.event_id.clone(),
                ts_ms: crate::util::now_ms(),
                channel_id: target.channel.clone(),
                group_id: target.group_id.clone(),
                kind: outbound_kind.to_string(),
                text: marker.clone(),
                message_ids: ids.clone(),
                feature: worker.feature.clone(),
            });
            let media = if as_sticker {
                "sticker"
            } else if as_image {
                "image"
            } else if as_video {
                "video"
            } else if as_audio {
                "audio"
            } else {
                "file"
            };
            crate::eventlog::outbound(
                app,
                &grant,
                &target.channel,
                target.group_id.as_deref(),
                target.user_id.as_deref(),
                &marker,
                &worker.feature,
                media,
                &ids,
                reply_to.as_deref(),
            );
            dispatch_sent(
                app,
                &worker.feature,
                &grant,
                &receipt_id,
                &ids,
                &marker,
                &target,
                reply_to.as_deref(),
            );
            Ok(value)
        }
        Err(error) => settle_send_error(app, &params, &receipt_id, &error, Some(retry_payload)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_receipt() -> Value {
        json!({
            "receipt_id": "rc-1", "status": "unknown",
            "channel_id": "282381753", "group_id": "282381753", "self_id": "3373167460",
            "text": "__file__:我从神经病院逃出来玩了两分钟绝地潜兵.mp4",
            "media_kind": "video", "media_size": 20337802, "sent_after_ms": 1798191269335i64
        })
    }

    #[test]
    fn xml_entities_decode_once_and_attrs_parse() {
        assert_eq!(xml_unescape("&quot;a&amp;b&quot;&amp;lt;"), "\"a&b\"&lt;");
        assert_eq!(strip_xml("你好&lt;世界&gt;<br/>尾"), "你好<世界>尾");
        let els = parse_media_elements(
            "<video src=\"internal:red/1/_tmp/opaque\" file-size=\"20337802\"/>好一个<img src=\"u\" name=\"a&amp;b.png\" file-size=\"123\"/>",
        );
        assert_eq!(els.len(), 2);
        assert_eq!(els[0].kind, "video");
        assert_eq!(els[0].file_size, 20337802);
        assert_eq!(els[0].name, "");
        assert_eq!(els[1].name, "a&b.png");
        assert_eq!(els[1].file_size, 123);
    }

    #[test]
    fn media_match_uses_file_size_without_filename() {
        let r = video_receipt();
        let mk_msg = |id: &str, size: i64, ct: i64, sender: &str, ts: i64| {
            json!({
                "id": id, "content": format!("<video src=\"internal:red/3373167460/_tmp/opaque{size}\" file-size=\"{size}\"/>"),
                "channel": {"id": "282381753", "type": ct}, "user": {"id": sender}, "created_at": ts
            })
        };
        // 真实 QQ 形态：content 不含文件名，只有 file-size
        let good = Candidate::from_value(&mk_msg(
            "m-good",
            20337802,
            0,
            "3373167460",
            1798191269335 + 30000,
        ))
        .unwrap();
        assert!(
            candidate_matches(&good, &r, false),
            "file-size exact match must succeed without name attr"
        );

        // 123 秒后才出现的其它大小视频不能张冠李戴
        let other = Candidate::from_value(&mk_msg(
            "m-other",
            29693877,
            0,
            "3373167460",
            1798191269335 + 122700,
        ))
        .unwrap();
        assert!(!candidate_matches(&other, &r, false));

        // 群 type 错误、他人发送、早于发送时间都必须拒绝
        assert!(!candidate_matches(
            &Candidate::from_value(&mk_msg(
                "x1",
                20337802,
                1,
                "3373167460",
                1798191269335 + 30000
            ))
            .unwrap(),
            &r,
            false
        ));
        assert!(!candidate_matches(
            &Candidate::from_value(&mk_msg("x2", 20337802, 0, "999", 1798191269335 + 30000))
                .unwrap(),
            &r,
            false
        ));
        assert!(!candidate_matches(
            &Candidate::from_value(&mk_msg(
                "x3",
                20337802,
                0,
                "3373167460",
                1798191269335 - 60000
            ))
            .unwrap(),
            &r,
            false
        ));

        // 私聊 private: 前缀与 type=1 匹配
        let rp = json!({"channel_id": "private:222333", "group_id": "", "self_id": "3373167460", "text": "私聊原文", "sent_after_ms": 1798191269335i64});
        let mp = Candidate::from_value(&json!({
            "id": "p1", "content": "私聊原文", "channel": {"id": "private:222333", "type": 1},
            "user": {"id": "3373167460"}, "created_at": 1798191269335i64
        }))
        .unwrap();
        assert!(candidate_matches(&mp, &rp, false));
    }

    #[test]
    fn xml_and_mface_receipts_match_platform_history() {
        let mk_receipt = |text: &str| {
            json!({
                "channel_id": "130892139", "group_id": "130892139", "self_id": "3373167460",
                "text": text, "sent_after_ms": 1798191269335i64
            })
        };
        let cand = Candidate::from_value(&json!({
            "id": "m-xml", "content": "<img src=\"https://x/a.png\"/>你好", "channel": {"id": "130892139", "type": 0},
            "user": {"id": "3373167460"}, "created_at": 1798191269335i64 + 1000
        })).unwrap();
        assert!(candidate_matches(
            &cand,
            &mk_receipt("<img src=\"https://x/a.png\"/>你好"),
            false
        ));
        let mface = Candidate::from_value(&json!({
            "id": "m-mf", "content": "<satori-qq:mface emoji-id=\"abc\" emoji-package-id=\"1\" summary=\"[跳舞]\"/>",
            "channel": {"id": "130892139", "type": 0}, "user": {"id": "3373167460"}, "created_at": 1798191269335i64 + 1000
        })).unwrap();
        assert!(candidate_matches(
            &mface,
            &mk_receipt("<mface emoji_id=\"abc\" summary=\"[跳舞]\"/>"),
            false
        ));
        // hint_trusted (内核给出的精确 message_id) 在落点/发送者/时间均正确时直接采信，不再被 XML 差异卡住。
        let hint_rec = json!({
            "channel_id": "130892139", "group_id": "130892139", "self_id": "3373167460",
            "text": "<mface emoji_id=\"other\" summary=\"[x]\"/>", "sent_after_ms": 1798191269335i64
        });
        assert!(candidate_matches(&mface, &hint_rec, true));
    }

    #[test]
    fn hint_extraction_from_qq_error() {
        let m = "send failed (code=-2): send outcome unknown; confirmation timeout; do not retry; message_id=7797389727592682009";
        assert_eq!(
            extract_message_id_hints(m),
            vec!["7797389727592682009".to_string()]
        );
        let m2 = "{\"code\":\"internal_error\",\"message\":\"send outcome unknown message_id= 12345678\"}";
        assert!(extract_message_id_hints(m2).contains(&"12345678".to_string()));
    }
}
