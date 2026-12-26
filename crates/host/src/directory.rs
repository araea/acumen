//! 控制台背后的目录/目标校验领域服务（不依赖 HTTP）。

use crate::app::App;
use crate::db::SqlVal;
use acumen_contract::{ConversationKind, PlatformCatalog};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) fn dir_item_from_raw(
    conn_platform: &str,
    login_id: &str,
    kind_hint: &str,
    raw: &Value,
) -> Option<Value> {
    let plat = conn_platform;
    let obj = raw.get("user").unwrap_or(raw);
    let id = obj
        .get("id")
        .or_else(|| raw.get("id"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default();
    if id.is_empty() {
        return None;
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            raw.get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            obj.get("nick")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(&id)
        .to_string();
    let nick = raw
        .get("nick")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("nick")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .to_string();
    let kind = if kind_hint == "group" {
        "group"
    } else if kind_hint == "private" {
        "private"
    } else if raw.get("type").and_then(Value::as_i64) == Some(0) {
        "group"
    } else {
        "private"
    };
    let target = format!("{plat}:{kind}:{id}");
    Some(json!({
        "id": id, "name": name, "nick": nick, "platform": plat, "kind": kind,
        "channel_id": id, "login_id": login_id, "target": target,
        "avatar": obj.get("avatar").or_else(|| raw.get("avatar")).cloned().unwrap_or(Value::Null),
        "member_count": raw.get("member_count").cloned().unwrap_or(Value::Null),
    }))
}

pub(crate) async fn fetch_platform_directory(
    app: &Arc<App>,
    login_id: &str,
    action: &str,
) -> (Vec<Value>, Option<String>) {
    let catalog = app.platform_catalog();
    let plat = app
        .satori
        .lookup_connection(login_id)
        .map(|c| c.platform)
        .map(|p| catalog.canonical_or_lower(&p))
        .unwrap_or_default();
    let mut method = match action {
        "groups" => "guild.list",
        "friends" => "friend.list",
        "recent" => "internal/conversation.list",
        _ => "friend.list",
    };
    let kind_hint = match action {
        "groups" => "group",
        "friends" => "private",
        _ => "",
    };
    let mut collected: Vec<Value> = Vec::new();
    let mut next = String::new();
    let mut last_err: Option<String> = None;
    for _page in 0..5 {
        let mut body = json!({"limit": 100});
        if !next.is_empty() {
            body["next"] = json!(next);
        }
        let mut call = app.satori.call_api(login_id, method, body.clone()).await;
        if call.is_err() && action == "recent" && method == "internal/conversation.list" {
            method = "friend.list";
            call = app.satori.call_api(login_id, method, body.clone()).await;
        }
        match call {
            Ok(v) => {
                let arr = v
                    .get("data")
                    .and_then(Value::as_array)
                    .cloned()
                    .or_else(|| v.as_array().cloned())
                    .unwrap_or_default();
                for item in &arr {
                    if let Some(n) = dir_item_from_raw(&plat, login_id, kind_hint, item) {
                        if !collected.iter().any(|x| x.get("target") == n.get("target")) {
                            collected.push(n);
                        }
                    }
                }
                next = v
                    .get("next")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if next.is_empty() || arr.is_empty() {
                    break;
                }
            }
            Err(e) => {
                last_err = Some(e.message);
                break;
            }
        }
    }
    if collected.is_empty() {
        // 回退：本机消息库最近出现过的会话，保证断流/接口不支持时也能挑到最近群/会话
        let rows = app.db.query(
            "SELECT channel_id, group_id, MAX(timestamp) AS last FROM messages WHERE login_id = ? AND channel_id != '' GROUP BY channel_id ORDER BY last DESC LIMIT 300",
            &[crate::db::SqlVal::Text(login_id.to_string())],
        ).unwrap_or_default();
        for r in rows {
            let ch = r[0].as_str();
            let g = r[1].as_str();
            if action == "groups" && g.is_empty() {
                continue;
            }
            if action != "groups" && !g.is_empty() {
                continue;
            }
            let kind = if !g.is_empty() { "group" } else { "private" };
            let target = format!("{plat}:{kind}:{ch}");
            if !collected
                .iter()
                .any(|x| x.get("target") == Some(&json!(target)))
            {
                collected.push(json!({
                    "id": ch, "name": ch, "nick": "", "platform": plat, "kind": kind,
                    "channel_id": ch, "login_id": login_id, "target": target, "source": "history",
                }));
            }
        }
    }
    (collected, last_err)
}

pub(crate) fn target_str_of(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return Some(s.trim().to_string());
    }
    v.get("target").and_then(Value::as_str).map(str::to_string)
}

pub(crate) async fn validate_one_target(app: &Arc<App>, input: &Value) -> Value {
    let raw_label = target_str_of(input).unwrap_or_else(|| input.to_string());
    let mut default_plat = input
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    if default_plat.is_empty() {
        // 未显式写平台的目标（如 user:123）：只有恰好一个在线平台且适配器资料接受该会话时才补齐平台。
        if let Some(s) = input.as_str() {
            let lower = s.trim().to_ascii_lowercase();
            if lower.starts_with("user:")
                || lower.starts_with("private:")
                || lower.starts_with("group:")
            {
                let mut platforms: Vec<String> = app
                    .satori
                    .connections()
                    .into_iter()
                    .filter(|c| c.available())
                    .map(|c| c.platform)
                    .collect();
                platforms.sort();
                platforms.dedup();
                if platforms.len() == 1 {
                    default_plat = platforms.remove(0);
                }
            }
        }
    }
    let parsed = if let Some(s) = input.as_str() {
        acumen_sdk::Target::parse(s.trim(), &default_plat, "group")
    } else {
        acumen_sdk::Target::from_value(input, &default_plat, "group")
    };
    let parsed = match parsed {
        Ok(t) => {
            let catalog = PlatformCatalog::with_defaults();
            let profile = catalog
                .profile(&t.platform)
                .or_else(|| app.platform_catalog().profile(&t.platform));
            if let Some(profile) = profile {
                if profile.rejects_peer(&t.channel_id) {
                    return json!({
                        "ok": false, "input": input, "code": "platform_mismatch",
                        "platform": t.platform, "kind": t.kind,
                        "target": format!("{}:{}:{}", t.platform, t.kind, t.channel_id),
                        "reachable": false,
                        "reason": format!("目标 {} 不属于平台 {}（适配器资料拒绝该 ID 形态）", t.channel_id, profile.platform),
                    });
                }
            }
            Ok(t)
        }
        Err(e) => Err(e),
    };
    let Ok(target) = parsed else {
        return json!({"input": raw_label, "ok": false, "reachable": false, "code": "bad_target", "reason": "目标格式不对：支持群号、private:QQ号、平台:group:群号 或 平台:private:ID"});
    };
    // 查找连接
    let conn = if !target.login_id.is_empty() {
        app.satori.lookup_connection(&target.login_id)
    } else {
        app.satori.resolve_connection(&target.platform, "", "").ok()
    };
    let Some(conn) = conn else {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "not_connected", "reason": format!("平台 {} 当前没有在线连接", target.platform)});
    };
    let catalog = app.platform_catalog();
    let is_wx = catalog
        .profile(&conn.platform)
        .is_some_and(|p| p.private_prefix.is_empty());
    let target_platform = catalog.canonical_or_lower(&target.platform);
    if conn.platform != target_platform {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "platform_mismatch", "reason": format!("目标平台 {} 与所选连接平台 {} 不一致", target_platform, conn.platform)});
    }
    let bare_peer = if target.kind == "group" {
        target.channel_id.clone()
    } else {
        crate::receipts::strip_private_prefix(&target.channel_id).to_string()
    };
    if !conn.online && !conn.events_live {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "not_connected", "reason": "该账号当前离线"});
    }

    if target.kind == "group" {
        let gid = bare_peer.trim_start_matches("group:").to_string();
        let g1 = app
            .satori
            .call_api(&conn.login_id, "guild.get", json!({"guild_id": gid}))
            .await;
        if let Ok(g) = g1 {
            if g.get("id").is_some() || g.pointer("/data/id").is_some() {
                let obj = if g.get("id").is_some() {
                    g
                } else {
                    g.get("data").cloned().unwrap_or(Value::Null)
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                return json!({"input": raw_label, "key": target.key(), "target": format!("{}:group:{}", conn.platform, gid), "ok": true, "reachable": true, "platform": conn.platform, "kind": "group", "channel_id": gid, "login_id": conn.login_id, "name": name, "label": if name.is_empty() { format!("群 {gid}") } else { format!("{name}（群 {gid}）") }});
            }
        }
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "group_not_found", "reason": format!("机器人不在群 {gid} 或该群不存在（未发送任何消息）")});
    }

    let peer = bare_peer
        .strip_prefix("user:")
        .unwrap_or(&bare_peer)
        .to_string();
    if peer.is_empty() {
        return json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "bad_target", "reason": "私聊缺少对方 ID"});
    }
    let ures = app
        .satori
        .call_api(&conn.login_id, "user.get", json!({"user_id": peer}))
        .await;
    if let Ok(u) = ures {
        let uo = if u.get("id").is_some() {
            u.clone()
        } else {
            u.get("data").cloned().unwrap_or(Value::Null)
        };
        if uo.get("id").is_some() {
            let name = uo
                .get("name")
                .and_then(Value::as_str)
                .or_else(|| uo.get("nick").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let is_self = peer == conn.self_id;
            let label = if is_self {
                if is_wx {
                    format!("{name}（你自己的微信）")
                } else {
                    format!("{name}（你自己的 QQ 会话 {peer}）")
                }
            } else if name.is_empty() {
                format!("私聊 {peer}")
            } else {
                format!("{name}（私聊 {peer}）")
            };
            return json!({"input": raw_label, "key": target.key(), "target": format!("{}:private:{}", conn.platform, peer), "ok": true, "reachable": true, "platform": conn.platform, "kind": "private", "channel_id": peer, "login_id": conn.login_id, "name": name, "is_self": is_self, "label": label});
        }
    }
    // QQ 私聊兜底只读 channel.get private:<uin>
    if !is_wx {
        if let Ok(ch) = app
            .satori
            .call_api(
                &conn.login_id,
                "channel.get",
                json!({"channel_id": format!("private:{peer}")}),
            )
            .await
        {
            let ch = ch
                .get("data")
                .cloned()
                .filter(|v| v.is_object())
                .unwrap_or(ch);
            if ch.get("type").and_then(Value::as_i64) == Some(1) {
                let is_self = peer == conn.self_id;
                return json!({"input": raw_label, "key": target.key(), "target": format!("{}:private:{}", conn.platform, peer), "ok": true, "reachable": true, "platform": conn.platform, "kind": "private", "channel_id": peer, "login_id": conn.login_id, "is_self": is_self, "label": format!("QQ 私聊 {peer}")});
            }
        }
    }
    json!({"input": raw_label, "key": target.key(), "ok": false, "reachable": false, "code": "user_not_found", "reason": format!("未找到可达私聊对象 {peer}（请确认是好友/会话存在；未发送任何消息）")})
}
