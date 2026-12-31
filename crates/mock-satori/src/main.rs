use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

#[derive(Default, Clone)]
struct FaultState {
    mode: String,
    remaining: u64,
    delay_ms: u64,
}

struct MockState {
    platform: String,
    adapter: String,
    self_id: String,
    token: String,
    fault: Mutex<FaultState>,
    upload_seq: AtomicU64,
    deleted: Mutex<Vec<String>>,
    kicked: Mutex<Vec<Value>>,
    muted: Mutex<Vec<Value>>,
    members: Mutex<Vec<Value>>,
    contacts: Mutex<Vec<Value>>,
    conversations: Mutex<Vec<Value>>,
    groups: Mutex<std::collections::BTreeMap<String, String>>,
    uploads: Mutex<HashMap<String, Vec<u8>>>,
    forwards: Mutex<HashMap<String, Vec<Value>>>,
    sn: AtomicU64,
    seq_alloc: AtomicU64,
    out_seq: AtomicU64,
    list_calls: AtomicU64,
    get_calls: AtomicU64,
    clients: AtomicU64,
    identified: AtomicU64,
    events: AtomicU64,
    tx: broadcast::Sender<Value>,
    outbox: Mutex<Vec<Value>>,
    messages: Mutex<Vec<Value>>,
    special_titles: Mutex<Vec<Value>>,
    title_display: Mutex<HashMap<String, bool>>,
    approvals: Mutex<Vec<Value>>,
    reactions: Mutex<Vec<Value>>,
    requests: Mutex<Vec<Value>>,
    history: Mutex<Vec<Value>>,
    // Serializes sequence allocation + broadcast so concurrent HTTP handlers cannot deliver
    // events out of sequence order (which the host's session gate correctly treats as stale).
    event_order: Mutex<()>,
    session_id: String,
    session_epoch: u64,
    avatar: String,
    idempotent: Mutex<HashMap<String, (u16, Value)>>,
}

fn contract_capabilities(st: &MockState) -> Value {
    let mut methods = vec![
        "login.get",
        "message.get",
        "message.list",
        "message.create",
        "message.delete",
        "upload.create",
        "guild.member.list",
        "guild.member.get",
        "guild.get",
        "guild.list",
        "channel.get",
        "friend.list",
        "friend.approve",
        "user.get",
        "guild.approve",
        "guild.member.approve",
    ];
    if !(st.platform == "wechat" || st.adapter.contains("wx")) {
        methods.extend([
            "guild.member.kick",
            "guild.member.mute",
            "reaction.create",
            "reaction.delete",
            "reaction.list",
        ]);
    }
    let events = vec!["message-created", "message-deleted", "login-updated"];
    let elements = vec![
        "text", "at", "a", "br", "p", "sharp", "quote", "emoji", "img", "audio", "video", "file",
        "message",
    ];
    let actions = vec![
        "status",
        "version",
        "capabilities",
        "conversation.list",
        "contact.search",
        "get_forward",
        "request_list",
        "special_title",
        "title_display",
        "reaction_summary",
        "group_file_search",
        "group_file_list",
        "message_search",
        "group_essence_list",
        "group_bulletin_get",
        "group_honor",
        "essence",
        "card",
    ];
    json!({
        "methods": methods, "events": events, "elements": elements, "actions": actions,
        "unsupported": ["reaction.clear"],
        "limits": {
            "upload_bytes": if st.platform == "wechat" { 1073741824u64 } else { 52428800u64 },
            "inline_media_bytes": 12582912u64, "inline_image_bytes": 8388608u64,
            "message_elements": 8, "messages_per_request": 16, "images_per_message": 4,
            "send_timeout_ms": 30000
        }
    })
}

fn platform_profile(st: &MockState) -> Value {
    let wechat = st.platform == "wechat" || st.adapter.contains("wx");
    if wechat {
        json!({
            "platform": "wechat", "adapter": st.adapter,
            "aliases": ["wx", "wechat"], "private_prefix": "", "group_prefix": "",
            "avatar_template": Value::Null, "self_chat": "filehelper"
        })
    } else {
        json!({
            "platform": "red", "adapter": st.adapter,
            "aliases": ["qq", "red"], "private_prefix": "private:", "group_prefix": "",
            "avatar_template": std::env::var("ACUMEN_MOCK_AVATAR_TEMPLATE")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "https://q.qlogo.cn/headimg_dl?dst_uin={id}&spec=640".to_string()),
            "self_chat": "self_id",
            "peer_reject_prefixes": ["wxid_", "gh_"],
            "peer_reject_suffixes": ["@chatroom"]
        })
    }
}

fn contract_ready(st: &MockState) -> Value {
    let now = now_ms();
    json!({
        "contract": "satori-link/v1", "kind": "ready", "layer": "standard",
        "session": {"id": st.session_id, "epoch": st.session_epoch}, "sequence": 0, "timestamp_ms": now,
        "payload": {"ready": true, "logins": [{
            "login_id": format!("{}:{}", st.platform, st.self_id), "self_id": st.self_id,
            "platform": st.platform, "adapter": st.adapter, "status": "online", "session_epoch": st.session_epoch,
            "user": {"id": st.self_id, "name": "mock-bot"},
            "platform_profile": platform_profile(st)
        }], "capabilities": contract_capabilities(st)}
    })
}

fn contract_event(st: &MockState, event: &Value, sequence: u64) -> Value {
    let timestamp = event
        .get("timestamp")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_ms);
    let event_type = event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let login_id = format!("{}:{}", st.platform, st.self_id);
    let message_id = event
        .pointer("/message/id")
        .and_then(Value::as_str)
        .unwrap_or("");
    let payload_message = if message_id.is_empty() {
        Value::Null
    } else {
        json!({
            "message_id": message_id, "account_id": login_id, "sender_id": event.pointer("/user/id").and_then(Value::as_str).unwrap_or(""),
            "created_at_ms": timestamp, "sequence": sequence,
            "target": {"type": if event.get("guild").is_some() { "group" } else { "private" }, "id": event.pointer("/channel/id").and_then(Value::as_str).unwrap_or("unknown"), "account_id": login_id},
            "elements": [{"type": "text", "data": {"text": event.pointer("/message/content").and_then(Value::as_str).unwrap_or("")}}]
        })
    };
    let mut payload = json!({"type": event_type, "account_id": login_id});
    if !payload_message.is_null() {
        payload["message"] = payload_message;
    }
    json!({
        "contract": "satori-link/v1", "kind": "event", "layer": "standard",
        "session": {"id": st.session_id, "epoch": st.session_epoch}, "sequence": sequence,
        "timestamp_ms": timestamp, "event_id": format!("{}:{}:{}", login_id, sequence, event_type), "payload": payload
    })
}

async fn mock_contract_ready(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    Json(contract_ready(&st))
}

async fn mock_contract_event(
    State(st): State<Arc<MockState>>,
    Json(event): Json<Value>,
) -> impl IntoResponse {
    let sequence = st.sn.load(Ordering::Relaxed).saturating_add(1);
    Json(contract_event(&st, &event, sequence))
}

async fn ws_handler(ws: WebSocketUpgrade, State(st): State<Arc<MockState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, st))
}

async fn handle_ws(socket: WebSocket, st: Arc<MockState>) {
    let (mut sink, mut stream) = socket.split();
    st.clients.fetch_add(1, Ordering::Relaxed);
    let (identified, resume_after) =
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                match stream.next().await {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else {
                            return (false, 0);
                        };
                        if value.get("op").and_then(Value::as_i64) == Some(3) {
                            if !st.token.is_empty() {
                                let token = value
                                    .pointer("/body/token")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                if token != st.token {
                                    return (false, 0);
                                }
                            }
                            let body = value.get("body").cloned().unwrap_or(Value::Null);
                            let cursor = body
                                .get("resume_after")
                                .or_else(|| body.get("after_sequence"))
                                .or_else(|| body.get("sn"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            return (true, cursor);
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return (false, 0),
                    _ => {}
                }
            }
        })
        .await
        .unwrap_or((false, 0));
    if !identified {
        st.clients.fetch_sub(1, Ordering::Relaxed);
        let _ = sink.close().await;
        return;
    }
    let mut rx = st.tx.subscribe();
    let mut capabilities = contract_capabilities(&st);
    capabilities["platform_profile"] = platform_profile(&st);
    let mut ready_payload = json!({
        "ready": true,
        "logins": [{
            "login_id": format!("{}:{}", st.platform, st.self_id),
            "self_id": st.self_id,
            "platform": st.platform,
            "adapter": st.adapter,
            "status": "online",
            "session_epoch": st.session_epoch,
            "user": {"id": st.self_id, "name": "mock-bot", "avatar": st.avatar},
            "platform_profile": platform_profile(&st)
        }],
        "capabilities": capabilities,
    });
    if resume_after > 0 {
        ready_payload["resume"] = json!({"accepted": true, "after_sequence": resume_after});
    }
    let mut ready = json!({
        "op": 4,
        "body": {
            "contract": "satori-link/v1",
            "kind": "ready",
            "layer": "standard",
            "session": {"id": st.session_id, "epoch": st.session_epoch},
            "sequence": 0,
            "timestamp_ms": now_ms(),
            "payload": ready_payload,
            "mock": {"session_id": st.session_id, "session_epoch": st.session_epoch},
        }
    });
    ready["body"]["logins"] = ready_payload["logins"].clone();
    ready["body"]["capabilities"] = ready_payload["capabilities"].clone();
    if let Some(resume) = ready_payload.get("resume") {
        ready["body"]["resume"] = resume.clone();
    }
    let mut replay_through = 0u64;
    st.identified.fetch_add(1, Ordering::Relaxed);
    if sink
        .send(Message::Text(ready.to_string().into()))
        .await
        .is_err()
    {
        st.identified.fetch_sub(1, Ordering::Relaxed);
        st.clients.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    if resume_after > 0 {
        let replay = st
            .history
            .lock()
            .unwrap()
            .iter()
            .filter(|event| {
                event
                    .get("sequence")
                    .or_else(|| event.get("sn"))
                    .and_then(Value::as_u64)
                    .map(|sequence| sequence > resume_after)
                    .unwrap_or(false)
            })
            .cloned()
            .collect::<Vec<_>>();
        for event in replay {
            replay_through = event
                .get("sequence")
                .or_else(|| event.get("sn"))
                .and_then(Value::as_u64)
                .unwrap_or(replay_through);
            let frame = json!({"op": 0, "body": event});
            if sink
                .send(Message::Text(frame.to_string().into()))
                .await
                .is_err()
            {
                st.identified.fetch_sub(1, Ordering::Relaxed);
                st.clients.fetch_sub(1, Ordering::Relaxed);
                return;
            }
        }
    }
    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(event) => {
                        let sequence = event
                            .get("sequence")
                            .or_else(|| event.get("sn"))
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        if sequence <= replay_through {
                            continue;
                        }
                        replay_through = sequence;
                        let frame = json!({"op": 0, "body": event});
                        if sink.send(Message::Text(frame.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else { continue; };
                        let op = value.get("op").and_then(Value::as_i64);
                        if op == Some(1) {
                            let pong = json!({"op": 2, "body": {}});
                            let _ = sink.send(Message::Text(pong.to_string().into())).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                }
            }
        }
    }
    st.identified.fetch_sub(1, Ordering::Relaxed);
    st.clients.fetch_sub(1, Ordering::Relaxed);
    let _ = sink.close().await;
}

async fn mock_event(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let wechat = st.platform == "wechat" || st.adapter.contains("wx");
    let group = body
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let explicit_ch = body
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let user_id = body
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("user-1")
        .to_string();
    let channel_id = match (&group, &explicit_ch) {
        (Some(g), _) => g.clone(),
        (None, Some(c)) => c.clone(),
        (None, None) => {
            if wechat {
                user_id.clone()
            } else {
                format!("private:{user_id}")
            }
        }
    };
    if let Some(g) = &group {
        let mut gs = st.groups.lock().unwrap();
        gs.entry(g.clone()).or_insert_with(|| {
            body.get("group_name")
                .and_then(Value::as_str)
                .unwrap_or("测试群")
                .to_string()
        });
    }
    let text = body
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let event_type = body
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("message-created")
        .to_string();
    let _order = st.event_order.lock().unwrap();
    let message_id = body
        .get("message_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("msg-{}", st.sn.load(Ordering::Relaxed) + 1));
    let sn = st.sn.fetch_add(1, Ordering::Relaxed) + 1;
    let timestamp = body
        .get("timestamp")
        .and_then(Value::as_i64)
        .unwrap_or_else(crate::now_ms);
    let mut event = json!({
        "contract": "satori-link/v1",
        "session": {"id": st.session_id, "epoch": st.session_epoch},
        "sequence": sn,
        "timestamp_ms": timestamp,
        "sn": sn,
        "type": event_type,
        "timestamp": timestamp,
        "login": {
            "user": {"id": st.self_id, "name": "mock-bot"},
            "platform": st.platform, "adapter": st.adapter
        },
        "user": {"id": user_id, "name": body.get("user_name").and_then(Value::as_str).unwrap_or("tester")},
        "channel": {"id": channel_id, "type": if group.is_some() { 0 } else { 1 }}
    });
    if let Some(group) = &group {
        let gname = st
            .groups
            .lock()
            .unwrap()
            .get(group)
            .cloned()
            .unwrap_or_else(|| "测试群".into());
        event["guild"] = json!({"id": group, "name": gname});
        event["group_name"] = json!(gname);
    }
    if let Some(op) = body
        .get("operator_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        event["operator"] = json!({"id": op});
    }
    if body.get("manual_self").and_then(Value::as_bool) == Some(true) {
        event["user"] = json!({"id": format!("qq-client:{}", st.self_id), "name": "owner"});
        event["manual_self"] = json!(true);
        event["actual_user_id"] = json!(st.self_id);
    }
    if let Some(extra) = body.get("extra").and_then(Value::as_object) {
        for (k, v) in extra {
            event[k] = v.clone();
        }
    }
    if event_type == "guild-member-request"
        || event_type == "guild-request"
        || event_type == "friend-request"
    {
        let content = body
            .get("content")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_default();
        event["message"] = json!({"id": message_id, "content": content});
        let canonical = contract_event(&st, &event, sn);
        event["kind"] = json!("event");
        event["layer"] = json!("standard");
        event["event_id"] = canonical["event_id"].clone();
        event["payload"] = canonical["payload"].clone();
        st.history.lock().unwrap().push(event.clone());
        let _ = st.tx.send(event.clone());
        st.events.fetch_add(1, Ordering::Relaxed);
        return Json(json!({"ok": true, "sn": sn, "event": event}));
    }
    if event_type == "message-created" {
        let content = body
            .get("content")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| text.clone());
        event["message"] = json!({"id": message_id, "content": content});
        let ch_type = if group.is_some() { 0 } else { 1 };
        st.messages.lock().unwrap().push(json!({
            "id": message_id, "channel_id": channel_id, "channel": {"id": channel_id, "type": ch_type},
            "user": {"id": user_id}, "user_id": user_id, "content": content,
            "timestamp": timestamp, "created_at": timestamp
        }));
    } else {
        event["member"] = json!({"user": {"id": user_id, "name": user_id}});
        if event_type == "message-deleted" {
            let content = body
                .get("content")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| text.clone());
            event["message"] = json!({"id": message_id, "content": content});
        }
    }
    let canonical = contract_event(&st, &event, sn);
    event["kind"] = json!("event");
    event["layer"] = json!("standard");
    event["event_id"] = canonical["event_id"].clone();
    event["payload"] = canonical["payload"].clone();
    st.history.lock().unwrap().push(event.clone());
    let _ = st.tx.send(event.clone());
    st.events.fetch_add(1, Ordering::Relaxed);
    Json(json!({"ok": true, "sn": sn, "event": event}))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn local_tag_name(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

fn tag_end_index(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn media_src_values(content: &str) -> Vec<String> {
    let bytes = content.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        let Some(end) = tag_end_index(bytes, i + 1) else {
            break;
        };
        let mut start = i + 1;
        while start < end && bytes[start].is_ascii_whitespace() {
            start += 1;
        }
        if start >= end || matches!(bytes[start], b'/' | b'!' | b'?') {
            i = end;
            continue;
        }
        let mut name_end = start;
        while name_end < end
            && !bytes[name_end].is_ascii_whitespace()
            && !matches!(bytes[name_end], b'/' | b'>')
        {
            name_end += 1;
        }
        let tag = local_tag_name(&content[start..name_end]);
        let tag_start = i;
        let tag_body = &content[tag_start..end];
        i = end;
        if !matches!(
            tag.as_str(),
            "img" | "image" | "video" | "audio" | "file" | "record"
        ) {
            continue;
        }
        let mut j = name_end - tag_start;
        let body_bytes = tag_body.as_bytes();
        while j + 2 < body_bytes.len() {
            let rest = &tag_body[j..];
            let Some(rel) = rest.find("src") else { break };
            let pos = j + rel;
            let before_ok = pos == 0
                || !(body_bytes[pos - 1].is_ascii_alphanumeric()
                    || matches!(body_bytes[pos - 1], b'_' | b'-' | b':'));
            let mut k = pos + 3;
            while k < body_bytes.len() && body_bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            let after_src = k < body_bytes.len() && body_bytes[k] == b'=';
            if !before_ok || !after_src {
                j = pos + 3;
                continue;
            }
            k += 1;
            while k < body_bytes.len() && body_bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            if k >= body_bytes.len() {
                break;
            }
            let value = if body_bytes[k] == b'"' || body_bytes[k] == b'\'' {
                let quote = body_bytes[k];
                k += 1;
                let vstart = k;
                while k < body_bytes.len() && body_bytes[k] != quote {
                    k += 1;
                }
                &tag_body[vstart..k]
            } else {
                let vstart = k;
                while k < body_bytes.len()
                    && !body_bytes[k].is_ascii_whitespace()
                    && !matches!(body_bytes[k], b'/' | b'>')
                {
                    k += 1;
                }
                &tag_body[vstart..k]
            };
            let decoded = value
                .replace("&amp;", "&")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&apos;", "'");
            out.push(decoded);
            break;
        }
    }
    out
}

fn content_has_unresolved_media(content: &str) -> bool {
    media_src_values(content).into_iter().any(|src| {
        let lower = src.trim().to_ascii_lowercase();
        !lower.is_empty() && !lower.starts_with("internal:") && !lower.starts_with("data:")
    })
}

fn qq_media_style(content: &str, st: &MockState, seq: u64) -> String {
    if !(content.contains("<video")
        || content.contains("<file")
        || content.contains("<img")
        || content.contains("<audio"))
    {
        return content.to_string();
    }
    let mut out = String::new();
    let mut rest = content;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let tail = &rest[lt..];
        let Some(gt) = tail.find('>') else {
            out.push_str(tail);
            return out;
        };
        let tag = &tail[..=gt];
        let kind = if tag.starts_with("<video") {
            Some("video")
        } else if tag.starts_with("<file") {
            Some("file")
        } else if tag.starts_with("<audio") {
            Some("audio")
        } else if tag.starts_with("<img") {
            Some("img")
        } else {
            None
        };
        if let Some(kind) = kind {
            let mut file_size = 0u64;
            if let Some(src_pos) = tag.find("src=\"") {
                let after = &tag[src_pos + 5..];
                if let Some(end_q) = after.find('"') {
                    let src = &after[..end_q];
                    if let Some(up_key) = src.rsplit('/').next()
                        && let Some(bytes) = st.uploads.lock().unwrap().get(up_key)
                    {
                        file_size = bytes.len() as u64;
                    }
                }
            }
            if file_size == 0
                && let Some(fs_pos) = tag.find("file-size=\"")
            {
                let after = &tag[fs_pos + 11..];
                if let Some(end_q) = after.find('"') {
                    file_size = after[..end_q].parse().unwrap_or(0);
                }
            }
            // 与真实 QQ 一致：内部 opaque src + file-size，完全不带 name 属性
            out.push_str(&format!(
                "<{kind} src=\"internal:{}/{}_hist/q{seq}\" file-size=\"{file_size}\"/>",
                st.platform, st.self_id
            ));
        } else {
            out.push_str(tag);
        }
        rest = &tail[gt + 1..];
    }
    out.push_str(rest);
    out
}

fn mock_echo_event(
    st: &MockState,
    id: &str,
    content: &str,
    channel_id: &str,
    is_group: bool,
    ts: i64,
) -> Value {
    let _order = st.event_order.lock().unwrap();
    let sn = st.sn.fetch_add(1, Ordering::Relaxed) + 1;
    let mut event = json!({
        "contract": "satori-link/v1",
        "session": {"id": st.session_id, "epoch": st.session_epoch},
        "sequence": sn,
        "timestamp_ms": ts,
        "sn": sn,
        "type": "message-created",
        "timestamp": ts,
        "login": {
            "user": {"id": st.self_id, "name": "mock-bot"},
            "platform": st.platform,
            "adapter": st.adapter
        },
        "user": {"id": st.self_id, "name": "mock-bot"},
        "channel": {"id": channel_id, "type": if is_group { 0 } else { 1 }},
        "message": {"id": id, "content": content}
    });
    if is_group {
        event["guild"] = json!({"id": channel_id});
    }
    let _ = st.tx.send(event.clone());
    st.history.lock().unwrap().push(event.clone());
    st.events.fetch_add(1, Ordering::Relaxed);
    event
}

async fn v1_message_create(
    State(st): State<Arc<MockState>>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let idem_key = body
        .get("idempotency_key")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            headers
                .get("idempotency-key")
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_default();
    if !idem_key.is_empty()
        && let Some((status, value)) = st
            .idempotent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&idem_key)
            .cloned()
    {
        return (
            StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
            Json(value),
        )
            .into_response();
    }
    let id = format!("out-{}", st.out_seq.fetch_add(1, Ordering::Relaxed) + 1);
    let wechat = st.platform == "wechat" || st.adapter.contains("wx");
    let req_cid = body
        .get("channel_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            body.get("group_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let req_type = body
        .get("message_type")
        .and_then(Value::as_str)
        .or_else(|| body.get("target_type").and_then(Value::as_str))
        .unwrap_or("");

    if wechat {
        if req_cid.is_empty() || req_cid.starts_with("private:") {
            return (StatusCode::BAD_REQUEST, Json(json!({"contract":"satori-link/v1", "code": "invalid_channel_id", "category": "invalid_target", "retry_class": "never", "message": "WeChat channel_id must be bare talker id (wxid_/gh_/@chatroom), without private:"}))).into_response();
        }
    } else {
        if req_cid.is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"contract":"satori-link/v1", "code": "invalid_request", "category":"invalid_target", "retry_class":"never", "message": "invalid channel_id"})),
            )
                .into_response();
        }
        // 真实 QQ 只看 private: 前缀；mock 额外在边界拒绝“私聊意图落裸群号”的契约错误，让调用方立刻暴露 bug。
        if !req_cid.starts_with("private:") && req_type == "private" {
            return (StatusCode::BAD_REQUEST, Json(json!({"contract":"satori-link/v1", "code": "private_to_group_rejected", "category": "invalid_target", "retry_class": "never", "message": "QQ private message requires channel_id=private:<uin>; refused to deliver into group"}))).into_response();
        }
    }

    let content = body
        .get("content")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            body.pointer("/message/0/data/text")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    if wechat && content_has_unresolved_media(&content) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "contract":"satori-link/v1",
                "code":"media_unresolved",
                "message":"remote URLs cannot be fetched: upload the file with upload.create, or send it inline as a data: URI",
                "category":"invalid_target",
                "retry_class":"never"
            })),
        )
            .into_response();
    }
    let platform = headers
        .get("satori-platform")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(&st.platform)
        .to_string();
    let self_id = headers
        .get("satori-user-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or(&st.self_id)
        .to_string();

    // 计算服务端真实落点（QQ 只看 channel_id 是否以 private: 开头；微信看 @chatroom）
    let delivered_is_group = if wechat {
        req_cid.ends_with("@chatroom")
    } else {
        !req_cid.starts_with("private:")
    };
    let ch_type: i64 = if delivered_is_group { 0 } else { 1 };
    let delivered_cid = req_cid.to_string();
    let ts = now_ms();
    let seq = st.seq_alloc.fetch_add(1, Ordering::Relaxed) + 1;
    let mut record = json!({
        "id": id, "channel_id": delivered_cid, "channel": {"id": delivered_cid, "type": ch_type},
        "message_seq": seq,
        "guild": if delivered_is_group { json!({"id": delivered_cid}) } else { Value::Null },
        "user": {"id": self_id, "name": "mock-bot"},
        "group_id": if delivered_is_group { json!(delivered_cid) } else { Value::Null },
        "user_id": body.get("user_id"), "content": content,
        "message_type": if delivered_is_group { "group" } else { "private" }, "platform": platform,
        "self_id": self_id, "timestamp": ts, "created_at": ts, "params": body,
    });
    let (fault, delay_ms) = {
        let mut f = st.fault.lock().unwrap();
        if f.remaining > 0 {
            f.remaining -= 1;
            (f.mode.clone(), f.delay_ms)
        } else {
            (String::new(), 0)
        }
    };
    if fault == "partial" {
        let idem = body
            .get("idempotency_key")
            .and_then(Value::as_str)
            .unwrap_or("mock:partial");
        let session = json!({"id": st.session_id, "epoch": st.session_epoch});
        let payload = json!({
            "receipt_id": format!("rcpt-{seq}"),
            "idempotency_key": idem,
            "status": "partial",
            "requested_count": 3,
            "sent_count": 2,
            "message_ids": [format!("{id}-1"), format!("{id}-2")],
            "session": session,
            "sequence": seq,
            "retry_class": "never",
            "error": {
                "category": "platform_error",
                "code": "send_segment_failed",
                "message": "third segment rejected",
                "retry_class": "never",
                "diagnostic_ref": "diag://mock/send"
            }
        });
        return (
            StatusCode::OK,
            Json(json!({
                "contract": "satori-link/v1",
                "kind": "response",
                "layer": "standard",
                "session": session,
                "sequence": seq,
                "timestamp_ms": ts,
                "idempotency_key": idem,
                "payload": payload
            })),
        )
            .into_response();
    }
    if fault == "ambiguous_hint" {
        let qq_mid = format!("77973897{:011}", seq);
        record["id"] = json!(qq_mid);
        record["content"] = json!(qq_media_style(&content, &st, seq));
        record["timestamp"] = json!(ts);
        record["created_at"] = json!(ts);
        st.messages.lock().unwrap().push(record.clone());
        st.outbox.lock().unwrap().push(record);
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({
            "contract": "satori-link/v1", "code": "internal_error",
            "category": "outcome_unknown", "retry_class": "unknown_outcome", "diagnostic_ref": "diag://mock/send",
            "message": format!("send failed (code=-2): send outcome unknown; confirmation timeout; do not retry; message_id={qq_mid}")
        }))).into_response();
    }
    if fault == "bad_request" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"contract":"satori-link/v1", "code": "invalid_request", "category":"invalid_target", "retry_class":"never", "message": "invalid channel_id"})),
        )
            .into_response();
    }
    if fault == "code120" {
        return (StatusCode::BAD_REQUEST, Json(json!({
            "contract":"satori-link/v1", "code": "send_rejected", "category":"platform_error", "retry_class":"never", "diagnostic_ref":"diag://mock/send", "message": "send failed (code=120): platform rejected message (content, reply or policy limit)"
        }))).into_response();
    }
    if fault == "stabilizing" {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            [(axum::http::header::RETRY_AFTER, "1")],
            Json(json!({
                "contract":"satori-link/v1", "code": "session_stabilizing", "category":"temporarily_unavailable", "retry_class":"safe_after_delay", "retry_after_ms":1000, "message": "QQ session stabilizing; retry after 1s"
            })),
        )
            .into_response();
    }
    if fault == "throttled" {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [(axum::http::header::RETRY_AFTER, "1")],
            Json(json!({
                "contract":"satori-link/v1", "code": "rate_limit", "category":"rate_limited", "retry_class":"safe_after_delay", "retry_after_ms":1000, "message": "outbound rate limit"
            })),
        )
            .into_response();
    }
    if fault == "error_before_record" {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({"contract":"satori-link/v1", "code":"temporarily_unavailable", "category":"temporarily_unavailable", "retry_class":"safe_after_delay", "retry_after_ms":1000, "message":"injected failure before record"})),
        )
            .into_response();
    }
    if fault == "code110" || fault == "not_in_group" {
        // 复刻真实现场：QQ 服务器以 code=110 拒收，但本地库里留下了一条 type=0 的发送失败气泡（未送达群成员）。
        let mut bubble = record.clone();
        bubble["local_only"] = json!(true);
        st.messages.lock().unwrap().push(bubble);
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"contract":"satori-link/v1", "code": "internal_error", "category":"platform_error", "retry_class":"never", "diagnostic_ref":"diag://mock/send", "message": "send failed (code=110): 发送失败，你已被移出该群"}))).into_response();
    }
    if fault == "slow_record" {
        // Java satori-qq 线程池 handler 在客户端断开后仍继续完成内核发送/落库；用分离任务模拟该语义，避免 axum 因断连取消 handler。
        let st_bg = st.clone();
        let mut bg_rec = record.clone();
        bg_rec["content"] = json!(qq_media_style(&content, &st, seq));
        let (tx_done, rx_done) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let done_ts = now_ms();
            bg_rec["timestamp"] = json!(done_ts);
            bg_rec["created_at"] = json!(done_ts);
            st_bg.messages.lock().unwrap().push(bg_rec.clone());
            st_bg.outbox.lock().unwrap().push(bg_rec);
            let _ = tx_done.send(());
        });
        let _ = rx_done.await;
        return Json(json!([{"id": record.get("id").cloned().unwrap_or(json!("slow")), "channel_id": delivered_cid, "channel": {"id": delivered_cid, "type": ch_type}, "user": {"id": self_id}, "created_at": now_ms()}])).into_response();
    }
    st.messages.lock().unwrap().push(record.clone());
    st.outbox.lock().unwrap().push(record);
    let _ = mock_echo_event(&st, &id, &content, &delivered_cid, delivered_is_group, ts);
    if fault == "error_after_record" {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"contract":"satori-link/v1", "code":"outcome_unknown", "category":"outcome_unknown", "retry_class":"unknown_outcome", "diagnostic_ref":"diag://mock/send", "message":"injected failure after record"})),
        )
            .into_response();
    }
    let response = json!([{
        "id": id, "channel_id": delivered_cid, "channel": {"id": delivered_cid, "type": ch_type},
        "user": {"id": self_id}, "content": content, "created_at": ts
    }]);
    if !idem_key.is_empty() {
        st.idempotent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(idem_key.clone(), (200, response.clone()));
    }
    Json(response).into_response()
}

async fn v1_message_list(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.list_calls.fetch_add(1, Ordering::Relaxed);
    let channel = body.get("channel_id").and_then(Value::as_str).unwrap_or("");
    let limit = body
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 200) as usize;
    let next = body
        .get("next")
        .and_then(Value::as_str)
        .unwrap_or("")
        .parse::<u64>()
        .unwrap_or(0);
    let mut all: Vec<Value> = st
        .messages
        .lock()
        .unwrap()
        .iter()
        .filter(|m| {
            channel.is_empty() || m.get("channel_id").and_then(Value::as_str) == Some(channel)
        })
        .cloned()
        .collect();
    for m in &mut all {
        if m.get("message_seq").is_none() {
            m["message_seq"] = json!(
                m.get("id")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0)
            );
        }
    }
    all.sort_by_key(|m| m.get("message_seq").and_then(Value::as_u64).unwrap_or(0));
    let mut filtered: Vec<Value> = if next > 0 {
        all.into_iter()
            .filter(|m| m.get("message_seq").and_then(Value::as_u64).unwrap_or(0) < next)
            .collect()
    } else {
        all
    };
    if filtered.len() > limit {
        filtered = filtered.split_off(filtered.len() - limit);
    }
    let next_cursor = filtered
        .first()
        .and_then(|m| m.get("message_seq"))
        .map(|v| v.to_string())
        .unwrap_or_default();
    Json(json!({"data": filtered, "next": next_cursor}))
}

fn extract_multipart_file(body: &[u8]) -> Vec<u8> {
    // RFC 7578：boundary 前的 CRLF 属于分隔符不属于文件内容；按首行 --boundary 构造精确闭合分隔符。
    let Some(crlf) = body.windows(2).position(|w| w == b"\r\n") else {
        return body.to_vec();
    };
    let boundary_line = &body[..crlf];
    if !boundary_line.starts_with(b"--") {
        return body.to_vec();
    }
    let mut close_marker = b"\r\n".to_vec();
    close_marker.extend_from_slice(boundary_line);
    let header_sep = b"\r\n\r\n";
    if let Some(pos) = body.windows(header_sep.len()).position(|w| w == header_sep) {
        let start = pos + header_sep.len();
        if start >= body.len() {
            return Vec::new();
        }
        if let Some(end_rel) = body[start..]
            .windows(close_marker.len())
            .position(|w| w == close_marker.as_slice())
        {
            return body[start..start + end_rel].to_vec();
        }
        return body[start..].to_vec();
    }
    body.to_vec()
}

async fn v1_upload_create(State(st): State<Arc<MockState>>, body: Bytes) -> impl IntoResponse {
    let too_large = {
        let mut fault = st.fault.lock().unwrap();
        if fault.mode == "upload_too_large" && fault.remaining > 0 {
            fault.remaining -= 1;
            true
        } else {
            false
        }
    };
    if too_large {
        return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({
            "contract":"satori-link/v1", "code":"payload_too_large", "category":"invalid_target", "retry_class":"never", "message":"upload exceeds declared upload_bytes"
        }))).into_response();
    }
    let seq = st.upload_seq.fetch_add(1, Ordering::Relaxed) + 1;
    let bytes_vec = extract_multipart_file(&body);
    st.uploads
        .lock()
        .unwrap()
        .insert(format!("up-{seq}"), bytes_vec.clone());
    if let Ok(dir) = std::env::var("ACUMEN_MOCK_UPLOAD_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(
                std::path::Path::new(dir).join(format!("up-{seq}.bin")),
                &bytes_vec,
            );
        }
    }
    let url = format!("internal:{}/{}/_tmp/up-{}", st.platform, st.self_id, seq);
    Json(json!({"file": url})).into_response()
}

async fn internal_asset_get(
    State(st): State<Arc<MockState>>,
    axum::extract::Path((_plat, _sid, id)): axum::extract::Path<(String, String, String)>,
) -> impl IntoResponse {
    let clean = id.trim_start_matches("_tmp/").to_string();
    let map = st.uploads.lock().unwrap();
    match map.get(&clean) {
        Some(bytes) => axum::response::Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "application/octet-stream")
            .body(axum::body::Body::from(bytes.clone()))
            .unwrap(),
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

async fn mock_seed_message(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("seed-{}", st.sn.fetch_add(1, Ordering::Relaxed)));
    let mut msg = body.clone();
    msg["id"] = json!(id);
    if msg.get("timestamp").is_none() {
        msg["timestamp"] = json!(now_ms());
    }
    if msg.get("created_at").is_none() {
        msg["created_at"] = json!(now_ms());
    }
    if msg.get("message_seq").is_none() {
        msg["message_seq"] = json!(st.seq_alloc.fetch_add(1, Ordering::Relaxed) + 1);
    }
    st.messages.lock().unwrap().push(msg);
    Json(json!({"ok": true, "id": id}))
}

async fn v1_message_delete(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if let Some(id) = body.get("message_id").and_then(Value::as_str) {
        st.deleted.lock().unwrap().push(id.to_string());
        let ch = body.get("channel_id").and_then(Value::as_str).unwrap_or("");
        st.messages.lock().unwrap().retain(|m| {
            let mid = m
                .get("id")
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .unwrap_or_default();
            !(mid == id
                && (ch.is_empty() || m.get("channel_id").and_then(Value::as_str) == Some(ch)))
        });
    }
    Json(Value::Array(Vec::new()))
}

async fn v1_guild_get(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let gid = body.get("guild_id").and_then(Value::as_str).unwrap_or("");
    let found = st.groups.lock().unwrap().get(gid).cloned();
    match found {
        Some(name) => Json(json!({"id": gid, "name": name})).into_response(),
        None => {
            // 未预置在 groups 表但群里来过消息或默认存在 100xxx 测试群时：默认 mock 群只有在 groups 或默认 seed 中存在才认为已加入
            (
                StatusCode::NOT_FOUND,
                Json(json!({"contract":"satori-link/v1", "code": "not_found", "category": "invalid_target", "retry_class": "never", "message": "guild not found"})),
            )
                .into_response()
        }
    }
}

async fn v1_channel_get(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let cid = body.get("channel_id").and_then(Value::as_str).unwrap_or("");
    if cid.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"contract":"satori-link/v1", "code": "bad_params", "category": "invalid_target", "retry_class": "never", "message": "missing id"}))).into_response();
    }
    let wechat = st.platform == "wechat" || st.adapter.contains("wx");
    if wechat {
        if cid.starts_with("private:") {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({"code": "invalid_channel_id"})),
            )
                .into_response();
        }
        let t = if cid.ends_with("@chatroom") { 0 } else { 1 };
        return Json(json!({"id": cid, "type": t})).into_response();
    }
    if cid.starts_with("private:") {
        return Json(json!({"id": cid, "type": 1})).into_response();
    }
    Json(json!({"id": cid, "type": 0})).into_response()
}

async fn v1_guild_list(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let limit = body
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 100) as usize;
    let items: Vec<Value> = st
        .groups
        .lock()
        .unwrap()
        .iter()
        .take(limit)
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect();
    Json(json!({"data": items, "next": ""}))
}

async fn v1_friend_list(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let limit = body
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, 100) as usize;
    let items: Vec<Value> = st
        .contacts
        .lock()
        .unwrap()
        .iter()
        .take(limit)
        .cloned()
        .collect();
    Json(json!({"data": items, "next": ""}))
}

async fn v1_user_get(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let uid = body.get("user_id").and_then(Value::as_str).unwrap_or("");
    if uid.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"contract":"satori-link/v1", "code": "bad_params", "category": "invalid_target", "retry_class": "never", "message": "missing id"}))).into_response();
    }
    let found = st.contacts.lock().unwrap().iter().find_map(|item| {
        let u = item.get("user").unwrap_or(item);
        if u.get("id").and_then(Value::as_str) == Some(uid) {
            Some(u.clone())
        } else {
            None
        }
    });
    match found {
        Some(u) => Json(u).into_response(),
        None => Json(json!({"id": uid, "name": uid})).into_response(),
    }
}

async fn mock_groups(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if let Some(arr) = body.get("groups").and_then(Value::as_array) {
        let mut gs = st.groups.lock().unwrap();
        gs.clear();
        for g in arr {
            if let Some(id) = g.get("id").and_then(Value::as_str) {
                gs.insert(
                    id.to_string(),
                    g.get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_string(),
                );
            } else if let Some(id) = g.as_str() {
                gs.insert(id.to_string(), id.to_string());
            }
        }
    }
    Json(json!({"ok": true, "count": st.groups.lock().unwrap().len()}))
}

async fn v1_guild_member_get(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let user_id = body.get("user_id").and_then(Value::as_str).unwrap_or("");
    let role = if user_id == st.self_id || user_id.starts_with("owner") || user_id == "u-owner" {
        "OWNER"
    } else if user_id.starts_with("admin") || user_id == "u-admin" {
        "ADMIN"
    } else {
        "MEMBER"
    };
    let guild_id = body.get("guild_id").and_then(Value::as_str).unwrap_or("");
    Json(json!({
        "user": {"id": user_id, "name": user_id, "avatar": st.avatar},
        "nick": user_id,
        "roles": [{"id": role, "name": role}],
        "guild_id": guild_id,
        "self_id": st.self_id
    }))
}

async fn v1_message_get(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.get_calls.fetch_add(1, Ordering::Relaxed);
    {
        let mut fault = st.fault.lock().unwrap();
        if fault.mode == "message_get_error" && fault.remaining > 0 {
            fault.remaining -= 1;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "contract": "satori-link/v1",
                    "code": "internal_error",
                    "category": "platform_error",
                    "retry_class": "never",
                    "message": "injected message.get failure"
                })),
            )
                .into_response();
        }
    }
    let id = body.get("message_id").and_then(Value::as_str).unwrap_or("");
    let found = st
        .messages
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|m| {
            let mid = match m.get("id") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => String::new(),
            };
            mid == id
        })
        .cloned();
    match found {
        Some(m) => Json(m).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"contract":"satori-link/v1", "code": "not_found", "category": "invalid_target", "retry_class": "never", "message": "message not found"})),
        )
            .into_response(),
    }
}

async fn v1_guild_member_list(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let guild_id = body.get("guild_id").and_then(Value::as_str).unwrap_or("");
    let next = body.get("next").and_then(Value::as_str).unwrap_or("");
    let mut members = st.members.lock().unwrap().clone();
    if members.is_empty() {
        members.push(json!({
            "user": {"id": "u1", "name": "u1"}, "nick": "u1", "roles": [{"id": "member", "name": "MEMBER"}],
            "guild_id": guild_id, "joined_at": now_ms() - 90 * 86400 * 1000, "last_sent_at": now_ms() - 10 * 86400 * 1000, "level": 1
        }));
    }
    if next.is_empty() {
        Json(json!({"data": members, "next": ""}))
    } else {
        Json(json!({"data": [], "next": ""}))
    }
}

async fn v1_guild_member_kick(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let guild = body
        .get("guild_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let user = body
        .get("user_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    st.kicked.lock().unwrap().push(json!({"guild_id": guild.clone(), "user_id": user.clone(), "permanent": body.get("permanent")}));
    st.members.lock().unwrap().retain(|m| {
        let uid = m.pointer("/user/id").and_then(Value::as_str).unwrap_or("");
        uid != user
    });
    Json(json!([{"ok": true}]))
}

async fn v1_guild_member_mute(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.muted.lock().unwrap().push(body);
    Json(json!([{"ok": true}]))
}

async fn mock_actions(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    Json(json!({
        "deleted": st.deleted.lock().unwrap().clone(),
        "kicked": st.kicked.lock().unwrap().clone(),
        "muted": st.muted.lock().unwrap().clone(),
    }))
}

async fn mock_members(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if let Some(items) = body.get("members").and_then(Value::as_array) {
        *st.members.lock().unwrap() = items.clone();
    }
    Json(json!({"ok": true, "count": st.members.lock().unwrap().len()}))
}

async fn mock_fault(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let mode = body
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let count = body.get("count").and_then(Value::as_u64).unwrap_or(0);
    let delay_ms = body.get("delay_ms").and_then(Value::as_u64).unwrap_or(0);
    *st.fault.lock().unwrap() = FaultState {
        mode: mode.clone(),
        remaining: count,
        delay_ms,
    };
    Json(json!({"ok": true, "mode": mode, "remaining": count, "delay_ms": delay_ms}))
}

async fn mock_outbox(
    State(st): State<Arc<MockState>>,
    Query(q): Query<HashMap<String, String>>,
) -> impl IntoResponse {
    let channel = q.get("channel_id").map(String::as_str).unwrap_or("");
    let offset = q
        .get("offset")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    let guard = st.outbox.lock().unwrap();
    let matching: Vec<&Value> = guard
        .iter()
        .filter(|m| {
            channel.is_empty() || m.get("channel_id").and_then(Value::as_str) == Some(channel)
        })
        .collect();
    let total = matching.len();
    let items: Vec<Value> = matching.into_iter().skip(offset).cloned().collect();
    Json(json!({"outbox": items, "total": total}))
}

async fn v1_special_title(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.special_titles.lock().unwrap().push(body);
    Json(json!({"ok": true}))
}

async fn v1_title_display(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let gid = body
        .get("guild_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(show) = body.get("show").and_then(Value::as_bool) {
        st.title_display.lock().unwrap().insert(gid.clone(), show);
    }
    let open = st
        .title_display
        .lock()
        .unwrap()
        .get(&gid)
        .copied()
        .unwrap_or(false);
    Json(json!({"guild_id": gid, "title_open": open, "user_show_flag": open}))
}

async fn v1_approve(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    st.approvals.lock().unwrap().push(body);
    Json(json!({"ok": true}))
}

async fn v1_request_list(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if let Some(items) = body.get("items").and_then(Value::as_array) {
        *st.requests.lock().unwrap() = items.clone();
    }
    Json(json!({"data": st.requests.lock().unwrap().clone()}))
}

async fn v1_capabilities(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(json!({
        "adapter": "satori-qq", "version": "mock", "platform": "red",
        "catalog": [
            {"name": "message.list", "kind": "read", "params": "channel_id, limit", "note": "读消息"},
            {"name": "message.get", "kind": "read", "params": "channel_id, message_id", "note": "读单条"},
            {"name": "guild.member.mute", "kind": "manage", "params": "guild_id, user_id, duration", "note": "禁言"},
            {"name": "special_title", "kind": "manage", "params": "guild_id, user_id, title", "note": "群专属头衔"},
            {"name": "group_file_list", "kind": "read", "params": "guild_id", "note": "群文件"},
            {"name": "message_search", "kind": "read", "params": "keyword", "note": "搜索聊天记录"}
        ],
        "actions": ["special_title", "message_search", "group_file_list"],
        "read_actions": ["message_search", "group_file_list"],
        "write_actions": ["special_title"]
    }))
}

async fn v1_message_search(
    State(_st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let keyword = body
        .get("keyword")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Json(json!({
        "keyword": keyword,
        "data": [{
            "message_id": "qq-native-search-1",
            "content": "QQ原生全文搜索命中：历史消息甲",
            "sender": {"id": "u1", "name": "群友一"},
            "time": 1790000000
        }]
    }))
}

async fn v1_group_file_list(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(
        json!({"files": [{"name": "群规.pdf", "size": 12345, "busid": 102}], "folders": [{"folder_id": "f1", "name": "资料"}]}),
    )
}

async fn v1_group_essence_list(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(
        json!({"data": [{"message_id": "ess-1", "sender": {"id": "u1", "name": "群友一"}, "content": "这是群精华内容", "time": 1790000000}]}),
    )
}

async fn v1_group_bulletin_get(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(
        json!({"data": [{"content": "群公告：文明聊天", "publisher": "群主", "time": 1790000000}]}),
    )
}

async fn v1_reaction_summary(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(json!({"counts": [{"emoji_id": "76", "count": 2}], "self": ["76"]}))
}

async fn v1_group_honor_placeholder(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(json!({"honors": [{"name": "龙王", "user": {"id": "u1", "name": "群友一"}}]}))
}

async fn v1_generic_ok(
    State(_st): State<Arc<MockState>>,
    Json(_body): Json<Value>,
) -> impl IntoResponse {
    Json(json!({"ok": true}))
}

async fn mock_state(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    Json(json!({
        "platform": st.platform, "self_id": st.self_id,
        "clients": st.clients.load(Ordering::Relaxed),
        "identified": st.identified.load(Ordering::Relaxed),
        "events": st.events.load(Ordering::Relaxed),
        "sn": st.sn.load(Ordering::Relaxed),
        "outbox_count": st.outbox.lock().unwrap().len(),
        "upload_count": st.upload_seq.load(Ordering::Relaxed),
        "list_calls": st.list_calls.load(Ordering::Relaxed),
        "get_calls": st.get_calls.load(Ordering::Relaxed),
        "deleted_count": st.deleted.lock().unwrap().len(),
        "deleted": st.deleted.lock().unwrap().clone(),
        "kicked": st.kicked.lock().unwrap().clone(),
        "special_titles": st.special_titles.lock().unwrap().clone(),
        "title_display": st.title_display.lock().unwrap().clone(),
        "approvals": st.approvals.lock().unwrap().clone(),
        "reactions": st.reactions.lock().unwrap().clone(),
        "fault": st.fault.lock().unwrap().mode,
    }))
}

async fn mock_directory(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if let Some(items) = body.get("contacts").and_then(Value::as_array) {
        *st.contacts.lock().unwrap() = items.clone();
    }
    if let Some(items) = body.get("conversations").and_then(Value::as_array) {
        *st.conversations.lock().unwrap() = items.clone();
        let mut gs = st.groups.lock().unwrap();
        for c in items {
            if c.get("type").and_then(Value::as_i64) == Some(0)
                && let Some(id) = c.get("id").and_then(Value::as_str)
            {
                gs.insert(
                    id.to_string(),
                    c.get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_string(),
                );
            }
        }
    }
    if let Some(arr) = body.get("groups").and_then(Value::as_array) {
        let mut gs = st.groups.lock().unwrap();
        for g in arr {
            if let Some(id) = g.get("id").and_then(Value::as_str) {
                gs.insert(
                    id.to_string(),
                    g.get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_string(),
                );
            }
        }
    }
    Json(json!({"ok": true}))
}

async fn v1_contact_search(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let items: Vec<Value> = st
        .contacts
        .lock()
        .unwrap()
        .iter()
        .filter(|item| {
            if query.is_empty() {
                return true;
            }
            let user = item.get("user").unwrap_or(item);
            let id = user.get("id").and_then(Value::as_str).unwrap_or("");
            let name = user.get("name").and_then(Value::as_str).unwrap_or("");
            let nick = user.get("nick").and_then(Value::as_str).unwrap_or("");
            format!("{id} {name} {nick}")
                .to_lowercase()
                .contains(&query)
        })
        .cloned()
        .collect();
    Json(json!({"data": items}))
}

async fn v1_conversation_list(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    Json(json!({"data": st.conversations.lock().unwrap().clone()}))
}

async fn mock_forwards(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let mut map = st.forwards.lock().unwrap();
    if body.get("clear").and_then(Value::as_bool) == Some(true) {
        map.clear();
    }
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .or_else(|| body.get("message_id").and_then(Value::as_str))
        .unwrap_or("");
    if !id.is_empty() {
        let nodes = body
            .get("data")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        map.insert(id.to_string(), nodes);
    }
    Json(json!({"ok": true}))
}

async fn v1_get_forward(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let id = body
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let nodes = st.forwards.lock().unwrap().get(&id).cloned();
    match nodes {
        Some(data) => (StatusCode::OK, Json(json!({"data": data}))).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({"message": format!("forward not found: {id}")})),
        )
            .into_response(),
    }
}

fn reaction_body(st: &Arc<MockState>, body: &Value, action: &str) -> axum::response::Response {
    let channel_id = body
        .get("channel_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let message_id = body
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let emoji_id = body
        .get("emoji_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if channel_id.is_empty() || message_id.is_empty() || emoji_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "contract":"satori-link/v1", "code":"bad_params", "category":"invalid_target",
                "retry_class":"never", "message":"reaction needs channel_id, message_id, emoji_id"
            })),
        )
            .into_response();
    }
    st.reactions.lock().unwrap().push(json!({
        "action": action,
        "channel_id": channel_id,
        "message_id": message_id,
        "emoji_id": emoji_id,
        "user_id": st.self_id,
        "at": now_ms(),
    }));
    Json(json!([])).into_response()
}

async fn v1_reaction_create(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    reaction_body(&st, &body, "create")
}

async fn v1_reaction_delete(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    reaction_body(&st, &body, "delete")
}

async fn v1_reaction_list(
    State(st): State<Arc<MockState>>,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let emoji = body.get("emoji_id").and_then(Value::as_str).unwrap_or("");
    let message_id = body.get("message_id").and_then(Value::as_str).unwrap_or("");
    let mut active: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for item in st.reactions.lock().unwrap().iter() {
        if item.get("message_id").and_then(Value::as_str) != Some(message_id) {
            continue;
        }
        let id = item.get("emoji_id").and_then(Value::as_str).unwrap_or("");
        if !emoji.is_empty() && id != emoji {
            continue;
        }
        if item.get("action").and_then(Value::as_str) == Some("create") {
            active.insert(id.to_string());
        } else {
            active.remove(id);
        }
    }
    let data: Vec<Value> = active
        .into_iter()
        .map(|emoji_id| {
            json!({"emoji_id": emoji_id, "user": {"id": st.self_id, "name": "mock-bot"}})
        })
        .collect();
    Json(json!({"data": data}))
}

async fn mock_reset(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    st.outbox.lock().unwrap().clear();
    st.messages.lock().unwrap().clear();
    st.deleted.lock().unwrap().clear();
    st.kicked.lock().unwrap().clear();
    st.forwards.lock().unwrap().clear();
    st.reactions.lock().unwrap().clear();
    st.history.lock().unwrap().clear();
    st.list_calls.store(0, Ordering::Relaxed);
    st.get_calls.store(0, Ordering::Relaxed);
    *st.fault.lock().unwrap() = FaultState::default();
    Json(json!({"ok": true}))
}

async fn health() -> impl IntoResponse {
    Json(json!({"ok": true}))
}

async fn unsupported_route() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({
            "contract":"satori-link/v1", "code":"unsupported_method", "category":"unsupported", "retry_class":"never", "message":"unsupported method"
        })),
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str, default: &str| -> String {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| default.to_string())
    };
    let listen = flag("--listen", "127.0.0.1:5700");
    let (tx, _) = broadcast::channel::<Value>(1024);
    let state = Arc::new(MockState {
        platform: flag("--platform", "red"),
        adapter: flag("--adapter", "satori-qq"),
        self_id: flag("--self-id", "bot-1"),
        token: flag("--token", ""),
        fault: Mutex::new(FaultState::default()),
        upload_seq: AtomicU64::new(0),
        deleted: Mutex::new(Vec::new()),
        kicked: Mutex::new(Vec::new()),
        muted: Mutex::new(Vec::new()),
        members: Mutex::new(Vec::new()),
        contacts: Mutex::new(vec![
            json!({"user": {"id": "wxid_boss", "name": "王师傅", "nick": "王宇波"}}),
            json!({"user": {"id": "wxid_clerk", "name": "陈晓红师傅", "nick": "陈晓红"}}),
        ]),
        uploads: Mutex::new(HashMap::new()),
        groups: Mutex::new(std::collections::BTreeMap::from([
            ("group-1".to_string(), "测试群".to_string()),
            ("123456".to_string(), "示例群".to_string()),
        ])),
        conversations: Mutex::new(vec![
            json!({"id": "51821155070@chatroom", "name": "排序单通知", "type": 0, "updated_at": 1797000000000i64}),
            json!({"id": "wxid_boss", "name": "王师傅", "type": 1, "updated_at": 1797100000000i64}),
        ]),
        sn: AtomicU64::new(0),
        seq_alloc: AtomicU64::new(1000000),
        out_seq: AtomicU64::new(0),
        list_calls: AtomicU64::new(0),
        get_calls: AtomicU64::new(0),
        clients: AtomicU64::new(0),
        identified: AtomicU64::new(0),
        events: AtomicU64::new(0),
        forwards: Mutex::new(HashMap::new()),
        tx,
        outbox: Mutex::new(Vec::new()),
        messages: Mutex::new(Vec::new()),
        special_titles: Mutex::new(Vec::new()),
        title_display: Mutex::new(HashMap::new()),
        approvals: Mutex::new(Vec::new()),
        reactions: Mutex::new(Vec::new()),
        requests: Mutex::new(Vec::new()),
        history: Mutex::new(Vec::new()),
        event_order: Mutex::new(()),
        session_id: format!("mock-{}-{}", std::process::id(), now_ms()),
        session_epoch: flag("--session-epoch", "1").parse().unwrap_or(1).max(1),
        avatar: std::env::var("ACUMEN_MOCK_AVATAR").unwrap_or_default(),
        idempotent: Mutex::new(HashMap::new()),
    });
    let app = Router::new()
        .route("/v1/events", get(ws_handler))
        .route("/v1/message.create", post(v1_message_create))
        .route("/v1/message.list", post(v1_message_list))
        .route("/v1/message.delete", post(v1_message_delete))
        .route("/v1/message.get", post(v1_message_get))
        .route("/v1/upload.create", post(v1_upload_create))
        .route("/v1/reaction.create", post(v1_reaction_create))
        .route("/v1/reaction.delete", post(v1_reaction_delete))
        .route("/v1/reaction.list", post(v1_reaction_list))
        .route("/v1/guild.member.list", post(v1_guild_member_list))
        .route("/v1/internal/contact.search", post(v1_contact_search))
        .route("/v1/internal/conversation.list", post(v1_conversation_list))
        .route("/v1/internal/get_forward", post(v1_get_forward))
        .route("/v1/internal/{plat}/{sid}/{*id}", get(internal_asset_get))
        .route("/mock/seed_message", post(mock_seed_message))
        .route("/mock/forwards", post(mock_forwards))
        .route("/mock/directory", post(mock_directory))
        .route("/v1/guild.member.kick", post(v1_guild_member_kick))
        .route("/v1/guild.member.mute", post(v1_guild_member_mute))
        .route("/mock/actions", get(mock_actions))
        .route("/mock/members", post(mock_members))
        .route("/v1/guild.member.get", post(v1_guild_member_get))
        .route("/v1/guild.member.approve", post(v1_approve))
        .route("/v1/guild.approve", post(v1_approve))
        .route("/v1/internal/special_title", post(v1_special_title))
        .route("/v1/internal/title_display", post(v1_title_display))
        .route("/v1/internal/request_list", post(v1_request_list))
        .route("/v1/internal/capabilities", post(v1_capabilities))
        .route("/v1/internal/reaction_summary", post(v1_reaction_summary))
        .route("/v1/internal/group_file_list", post(v1_group_file_list))
        .route("/v1/internal/message_search", post(v1_message_search))
        .route("/v1/internal/group_file_search", post(v1_group_file_list))
        .route(
            "/v1/internal/group_essence_list",
            post(v1_group_essence_list),
        )
        .route(
            "/v1/internal/group_bulletin_get",
            post(v1_group_bulletin_get),
        )
        .route("/v1/internal/group_honor", post(v1_group_honor_placeholder))
        .route("/v1/internal/card", post(v1_generic_ok))
        .route("/v1/internal/essence", post(v1_generic_ok))
        .route("/v1/guild.update", post(v1_generic_ok))
        .route("/v1/guild.list", post(v1_guild_list))
        .route("/v1/guild.get", post(v1_guild_get))
        .route("/v1/channel.get", post(v1_channel_get))
        .route("/v1/friend.list", post(v1_friend_list))
        .route("/v1/user.get", post(v1_user_get))
        .route("/mock/groups", post(mock_groups))
        .route("/mock/event", post(mock_event))
        .route("/mock/contract/ready", get(mock_contract_ready))
        .route("/mock/contract/event", post(mock_contract_event))
        .route("/mock/fault", post(mock_fault))
        .route("/mock/outbox", get(mock_outbox))
        .route("/mock/state", get(mock_state))
        .route("/mock/reset", post(mock_reset))
        .route("/health", get(health))
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024 * 1024))
        .fallback(unsupported_route)
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    println!("mock-satori listening on {listen}");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wechat_media_guard_rejects_remote_but_allows_uploaded_and_data_uri() {
        assert!(content_has_unresolved_media(
            "<img src=\"http://wxapp.tc.qq.com/262/x?a=1&amp;b=2\"/>"
        ));
        assert!(content_has_unresolved_media(
            "<message forward=\"true\"><message><img src='https://x/a.png'/></message></message>"
        ));
        assert!(!content_has_unresolved_media(
            "<img src=\"internal:wechat/wxid_bot/_tmp/up-1\" name=\"a.png\"/>"
        ));
        assert!(!content_has_unresolved_media(
            "<img src=\"data:image/png;base64,AAAA\"/>"
        ));
        assert!(!content_has_unresolved_media(
            "<a src=\"https://example.com\"/>纯文字"
        ));
    }
}
