use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::body::Bytes;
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
    forwards: Mutex<HashMap<String, Vec<Value>>>,
    sn: AtomicU64,
    out_seq: AtomicU64,
    clients: AtomicU64,
    identified: AtomicU64,
    events: AtomicU64,
    tx: broadcast::Sender<Value>,
    outbox: Mutex<Vec<Value>>,
    messages: Mutex<Vec<Value>>,
    session_id: String,
}

async fn ws_handler(ws: WebSocketUpgrade, State(st): State<Arc<MockState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws(socket, st))
}

async fn handle_ws(socket: WebSocket, st: Arc<MockState>) {
    let (mut sink, mut stream) = socket.split();
    st.clients.fetch_add(1, Ordering::Relaxed);
    let identified = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            match stream.next().await {
                Some(Ok(Message::Text(text))) => {
                    let Ok(value) = serde_json::from_str::<Value>(&text) else { return false; };
                    if value.get("op").and_then(Value::as_i64) == Some(3) {
                        if !st.token.is_empty() {
                            let token = value.pointer("/body/token").and_then(Value::as_str).unwrap_or("");
                            if token != st.token { return false; }
                        }
                        return true;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return false,
                _ => {}
            }
        }
    }).await.unwrap_or(false);
    if !identified {
        st.clients.fetch_sub(1, Ordering::Relaxed);
        let _ = sink.close().await;
        return;
    }
    st.identified.fetch_add(1, Ordering::Relaxed);
    let ready = json!({
        "op": 4,
        "body": {
            "logins": [{
                "user": {"id": st.self_id, "name": "mock-bot"},
                "platform": st.platform, "adapter": st.adapter, "status": 1,
            }],
            "mock": {"session_id": st.session_id},
        }
    });
    if sink.send(Message::Text(ready.to_string().into())).await.is_err() {
        st.identified.fetch_sub(1, Ordering::Relaxed);
        st.clients.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    let mut rx = st.tx.subscribe();
    loop {
        tokio::select! {
            event = rx.recv() => {
                match event {
                    Ok(event) => {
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

async fn mock_event(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let group = body.get("group_id").and_then(Value::as_str).map(str::to_string);
    let channel_id = body.get("channel_id").and_then(Value::as_str).map(str::to_string)
        .or_else(|| group.clone()).unwrap_or_else(|| "group-1".into());
    let user_id = body.get("user_id").and_then(Value::as_str).unwrap_or("user-1").to_string();
    let text = body.get("text").and_then(Value::as_str).unwrap_or("").to_string();
    let event_type = body.get("type").and_then(Value::as_str).unwrap_or("message-created").to_string();
    let message_id = body.get("message_id").and_then(Value::as_str).map(str::to_string)
        .unwrap_or_else(|| format!("msg-{}", st.sn.load(Ordering::Relaxed) + 1));
    let sn = st.sn.fetch_add(1, Ordering::Relaxed) + 1;
    let timestamp = crate::now_ms();
    let mut event = json!({
        "sn": sn,
        "type": event_type,
        "timestamp": timestamp,
        "login": {
            "user": {"id": st.self_id, "name": "mock-bot"},
            "platform": st.platform, "adapter": st.adapter
        },
        "user": {"id": user_id, "name": "tester"},
        "channel": {"id": channel_id, "type": if group.is_some() { 0 } else { 1 }}
    });
    if let Some(group) = &group {
        event["guild"] = json!({"id": group, "name": "测试群"});
    }
    if event_type == "message-created" {
        let content = body.get("content").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| text.clone());
        event["message"] = json!({"id": message_id, "content": content});
        st.messages.lock().unwrap().push(json!({
            "id": message_id, "channel_id": channel_id, "user_id": user_id, "content": content, "timestamp": timestamp
        }));
    } else {
        event["member"] = json!({"user": {"id": user_id, "name": user_id}});
        if event_type == "message-deleted" {
            let content = body.get("content").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| text.clone());
            event["message"] = json!({"id": message_id, "content": content});
        }
    }
    let _ = st.tx.send(event.clone());
    st.events.fetch_add(1, Ordering::Relaxed);
    Json(json!({"ok": true, "sn": sn, "event": event}))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64).unwrap_or(0)
}

async fn v1_message_create(
    State(st): State<Arc<MockState>>,
    headers: axum::http::HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let id = format!("out-{}", st.out_seq.fetch_add(1, Ordering::Relaxed) + 1);
    let channel = body.get("channel_id").and_then(Value::as_str).map(str::to_string)
        .or_else(|| body.get("group_id").and_then(Value::as_str).map(str::to_string))
        .or_else(|| body.get("user_id").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let content = body.get("content").and_then(Value::as_str).map(str::to_string)
        .or_else(|| body.pointer("/message/0/data/text").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    let platform = headers.get("satori-platform").and_then(|v| v.to_str().ok()).unwrap_or(&st.platform).to_string();
    let self_id = headers.get("satori-user-id").and_then(|v| v.to_str().ok()).unwrap_or(&st.self_id).to_string();
    let record = json!({
        "id": id, "channel_id": channel, "group_id": body.get("group_id"),
        "user_id": body.get("user_id"), "content": content,
        "message_type": body.get("message_type"), "platform": platform,
        "self_id": self_id, "timestamp": now_ms(), "params": body,
    });
    let fault = {
        let mut f = st.fault.lock().unwrap();
        if f.remaining > 0 {
            f.remaining -= 1;
            f.mode.clone()
        } else {
            String::new()
        }
    };
    if fault == "bad_request" {
        return (StatusCode::BAD_REQUEST, Json(json!({"code": "invalid_request", "message": "invalid channel_id"}))).into_response();
    }
    if fault == "error_before_record" {
        return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"error": "injected failure before record"}))).into_response();
    }
    st.messages.lock().unwrap().push(record.clone());
    st.outbox.lock().unwrap().push(record);
    if fault == "error_after_record" {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": "injected failure after record"}))).into_response();
    }
    Json(json!([{"id": id, "channel_id": channel}])).into_response()
}

async fn v1_message_list(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let channel = body.get("channel_id").and_then(Value::as_str).unwrap_or("");
    let limit = body.get("limit").and_then(Value::as_u64).unwrap_or(50).clamp(1, 200) as usize;
    let mut items: Vec<Value> = st.messages.lock().unwrap().iter()
        .filter(|m| channel.is_empty() || m.get("channel_id").and_then(Value::as_str) == Some(channel))
        .cloned().collect();
    if items.len() > limit {
        items = items.split_off(items.len() - limit);
    }
    Json(Value::Array(items))
}

async fn v1_upload_create(State(st): State<Arc<MockState>>, body: Bytes) -> impl IntoResponse {
    let seq = st.upload_seq.fetch_add(1, Ordering::Relaxed) + 1;
    if let Ok(dir) = std::env::var("ACUMEN_MOCK_UPLOAD_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            let _ = std::fs::create_dir_all(dir);
            let _ = std::fs::write(std::path::Path::new(dir).join(format!("up-{seq}.bin")), &body);
        }
    }
    Json(json!({"file": format!("internal://mock/up-{seq}")}))
}

async fn v1_message_delete(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    if let Some(id) = body.get("message_id").and_then(Value::as_str) {
        st.deleted.lock().unwrap().push(id.to_string());
    }
    Json(Value::Array(Vec::new()))
}

async fn v1_guild_member_get(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let user_id = body.get("user_id").and_then(Value::as_str).unwrap_or("");
    let role = if user_id == st.self_id || user_id.starts_with("owner") || user_id == "u-owner" { "OWNER" }
        else if user_id.starts_with("admin") || user_id == "u-admin" { "ADMIN" }
        else { "MEMBER" };
    let guild_id = body.get("guild_id").and_then(Value::as_str).unwrap_or("");
    Json(json!({
        "user": {"id": user_id, "name": user_id},
        "nick": user_id,
        "roles": [{"id": role, "name": role}],
        "guild_id": guild_id,
        "self_id": st.self_id
    }))
}

async fn v1_message_get(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let id = body.get("message_id").and_then(Value::as_str).unwrap_or("");
    let found = st.messages.lock().unwrap().iter().rev().find(|m| {
        let mid = match m.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        mid == id
    }).cloned();
    match found {
        Some(m) => Json(m).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"error": "message not found"}))).into_response(),
    }
}

async fn v1_guild_member_list(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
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

async fn v1_guild_member_kick(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let guild = body.get("guild_id").and_then(Value::as_str).unwrap_or("").to_string();
    let user = body.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
    st.kicked.lock().unwrap().push(json!({"guild_id": guild.clone(), "user_id": user.clone(), "permanent": body.get("permanent")}));
    st.members.lock().unwrap().retain(|m| {
        let uid = m.pointer("/user/id").and_then(Value::as_str).unwrap_or("");
        uid != user
    });
    Json(json!([{"ok": true}]))
}

async fn v1_guild_member_mute(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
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

async fn mock_members(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    if let Some(items) = body.get("members").and_then(Value::as_array) {
        *st.members.lock().unwrap() = items.clone();
    }
    Json(json!({"ok": true, "count": st.members.lock().unwrap().len()}))
}

async fn mock_fault(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or("").to_string();
    let count = body.get("count").and_then(Value::as_u64).unwrap_or(0);
    *st.fault.lock().unwrap() = FaultState { mode: mode.clone(), remaining: count };
    Json(json!({"ok": true, "mode": mode, "remaining": count}))
}

async fn mock_outbox(State(st): State<Arc<MockState>>, Query(q): Query<HashMap<String, String>>) -> impl IntoResponse {
    let channel = q.get("channel_id").map(String::as_str).unwrap_or("");
    let offset = q.get("offset").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
    let guard = st.outbox.lock().unwrap();
    let matching: Vec<&Value> = guard.iter()
        .filter(|m| channel.is_empty() || m.get("channel_id").and_then(Value::as_str) == Some(channel))
        .collect();
    let total = matching.len();
    let items: Vec<Value> = matching.into_iter().skip(offset).cloned().collect();
    Json(json!({"outbox": items, "total": total}))
}

async fn mock_state(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    Json(json!({
        "platform": st.platform, "self_id": st.self_id,
        "clients": st.clients.load(Ordering::Relaxed),
        "identified": st.identified.load(Ordering::Relaxed),
        "events": st.events.load(Ordering::Relaxed),
        "sn": st.sn.load(Ordering::Relaxed),
        "outbox_count": st.outbox.lock().unwrap().len(),
        "deleted_count": st.deleted.lock().unwrap().len(),
        "deleted": st.deleted.lock().unwrap().clone(),
        "kicked": st.kicked.lock().unwrap().clone(),
        "fault": st.fault.lock().unwrap().mode,
    }))
}


async fn mock_directory(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    if let Some(items) = body.get("contacts").and_then(Value::as_array) {
        *st.contacts.lock().unwrap() = items.clone();
    }
    if let Some(items) = body.get("conversations").and_then(Value::as_array) {
        *st.conversations.lock().unwrap() = items.clone();
    }
    Json(json!({"ok": true}))
}

async fn v1_contact_search(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let query = body.get("query").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let items: Vec<Value> = st.contacts.lock().unwrap().iter().filter(|item| {
        if query.is_empty() { return true; }
        let user = item.get("user").unwrap_or(item);
        let id = user.get("id").and_then(Value::as_str).unwrap_or("");
        let name = user.get("name").and_then(Value::as_str).unwrap_or("");
        let nick = user.get("nick").and_then(Value::as_str).unwrap_or("");
        format!("{id} {name} {nick}").to_lowercase().contains(&query)
    }).cloned().collect();
    Json(json!({"data": items}))
}

async fn v1_conversation_list(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    Json(json!({"data": st.conversations.lock().unwrap().clone()}))
}

async fn mock_forwards(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let mut map = st.forwards.lock().unwrap();
    if body.get("clear").and_then(Value::as_bool) == Some(true) {
        map.clear();
    }
    let id = body.get("id").and_then(Value::as_str).or_else(|| body.get("message_id").and_then(Value::as_str)).unwrap_or("");
    if !id.is_empty() {
        let nodes = body.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
        map.insert(id.to_string(), nodes);
    }
    Json(json!({"ok": true}))
}

async fn v1_get_forward(State(st): State<Arc<MockState>>, Json(body): Json<Value>) -> impl IntoResponse {
    let id = body.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let nodes = st.forwards.lock().unwrap().get(&id).cloned();
    match nodes {
        Some(data) => (StatusCode::OK, Json(json!({"data": data}))).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"message": format!("forward not found: {id}")}))).into_response(),
    }
}

async fn mock_reset(State(st): State<Arc<MockState>>) -> impl IntoResponse {
    st.outbox.lock().unwrap().clear();
    st.messages.lock().unwrap().clear();
    st.deleted.lock().unwrap().clear();
    st.kicked.lock().unwrap().clear();
    st.forwards.lock().unwrap().clear();
    *st.fault.lock().unwrap() = FaultState::default();
    Json(json!({"ok": true}))
}

async fn health() -> impl IntoResponse {
    Json(json!({"ok": true}))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |name: &str, default: &str| -> String {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| default.to_string())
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
        conversations: Mutex::new(vec![
            json!({"id": "51821155070@chatroom", "name": "排序单通知", "type": 0, "updated_at": 1797000000000i64}),
            json!({"id": "wxid_boss", "name": "王师傅", "type": 1, "updated_at": 1797100000000i64}),
        ]),
        sn: AtomicU64::new(0),
        out_seq: AtomicU64::new(0),
        clients: AtomicU64::new(0),
        identified: AtomicU64::new(0),
        events: AtomicU64::new(0),
        forwards: Mutex::new(HashMap::new()),
        tx,
        outbox: Mutex::new(Vec::new()),
        messages: Mutex::new(Vec::new()),
        session_id: format!("mock-{}-{}", std::process::id(), now_ms()),
    });
    let app = Router::new()
        .route("/v1/events", get(ws_handler))
        .route("/v1/message.create", post(v1_message_create))
        .route("/v1/message.list", post(v1_message_list))
        .route("/v1/message.delete", post(v1_message_delete))
        .route("/v1/message.get", post(v1_message_get))
        .route("/v1/upload.create", post(v1_upload_create))
        .route("/v1/guild.member.list", post(v1_guild_member_list))
        .route("/v1/internal/contact.search", post(v1_contact_search))
        .route("/v1/internal/conversation.list", post(v1_conversation_list))
        .route("/v1/internal/get_forward", post(v1_get_forward))
        .route("/mock/forwards", post(mock_forwards))
        .route("/mock/directory", post(mock_directory))
        .route("/v1/guild.member.kick", post(v1_guild_member_kick))
        .route("/v1/guild.member.mute", post(v1_guild_member_mute))
        .route("/mock/actions", get(mock_actions))
        .route("/mock/members", post(mock_members))
        .route("/v1/guild.member.get", post(v1_guild_member_get))
        .route("/mock/event", post(mock_event))
        .route("/mock/fault", post(mock_fault))
        .route("/mock/outbox", get(mock_outbox))
        .route("/mock/state", get(mock_state))
        .route("/mock/reset", post(mock_reset))
        .route("/health", get(health))
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024 * 1024))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    println!("mock-satori listening on {listen}");
    axum::serve(listener, app).await?;
    Ok(())
}
