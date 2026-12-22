use crate::app::{App, Grant};
use crate::event::InboundEvent;
use crate::util::{now_ms, now_secs};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

const OP_EVENT: i64 = 0;
const OP_PING: i64 = 1;
const OP_PONG: i64 = 2;
const OP_IDENTIFY: i64 = 3;
const OP_READY: i64 = 4;

#[derive(Debug, Clone)]
pub struct SatoriError {
    pub message: String,
    pub ambiguous: bool,
}

pub struct Connection {
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub endpoint: String,
    pub token: String,
    pub online: AtomicBool,
    pub events_live: AtomicBool,
    pub connected_at: AtomicU64,
    pub last_pong: AtomicU64,
    pub epoch: AtomicU64,
    pub tx: Mutex<Option<mpsc::Sender<String>>>,
}

pub struct SatoriManager {
    pub connections: RwLock<HashMap<String, Arc<Connection>>>,
    pub channel_routes: RwLock<HashMap<String, String>>,
    pub http: reqwest::Client,
    pub total_connects: AtomicU64,
    pub total_events: AtomicU64,
    pub last_event_at: AtomicU64,
    started: AtomicBool,
}

impl SatoriManager {
    pub fn new() -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(45)).build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            connections: RwLock::new(HashMap::new()),
            channel_routes: RwLock::new(HashMap::new()),
            http,
            total_connects: AtomicU64::new(0),
            total_events: AtomicU64::new(0),
            last_event_at: AtomicU64::new(0),
            started: AtomicBool::new(false),
        }
    }

    pub fn start(self: &Arc<Self>, app: &Arc<App>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = rustls::crypto::ring::default_provider().install_default();
        let bots = app.config.read().unwrap().bots.clone();
        for bot in bots {
            if !bot.enabled || bot.protocol != "satori" || bot.url.trim().is_empty() {
                if bot.enabled {
                    app.log_line(&format!("bot {} skipped: protocol={} url={}", bot.id, bot.protocol, bot.url));
                }
                continue;
            }
            let manager = self.clone();
            let app2 = app.clone();
            tokio::spawn(async move { run_bot(app2, manager, bot).await; });
        }
    }

    pub fn snapshot(&self) -> Value {
        let connections: Vec<Value> = self.connections.read().unwrap().values().map(|c| json!({
            "login_id": c.login_id, "platform": c.platform, "adapter": c.adapter, "self_id": c.self_id,
            "online": c.online.load(Ordering::Relaxed), "events_live": c.events_live.load(Ordering::Relaxed),
            "connected_at": c.connected_at.load(Ordering::Relaxed), "last_pong": c.last_pong.load(Ordering::Relaxed),
            "epoch": c.epoch.load(Ordering::Relaxed), "endpoint": c.endpoint,
        })).collect();
        json!({
            "connections": connections,
            "channel_routes": self.channel_routes.read().unwrap().clone(),
            "total_connects": self.total_connects.load(Ordering::Relaxed),
            "total_events": self.total_events.load(Ordering::Relaxed),
            "last_event_at": self.last_event_at.load(Ordering::Relaxed),
        })
    }
}

impl SatoriManager {
    fn post_request(&self, conn: &Connection, method: &str) -> reqwest::RequestBuilder {
        let url = format!("{}/v1/{}", conn.endpoint.trim_end_matches('/'), method);
        let mut req = self.http.post(url)
            .header("Satori-Platform", &conn.platform)
            .header("Satori-User-ID", &conn.self_id);
        if !conn.token.is_empty() {
            req = req.bearer_auth(&conn.token);
        }
        req
    }

    pub async fn send(&self, grant: &Grant, channel_id: &str, group_id: Option<&str>, user_id: Option<&str>, text: &str, reply_to: Option<&str>) -> Result<Vec<String>, SatoriError> {
        let conn = self.connections.read().unwrap().get(&grant.login_id).cloned().ok_or_else(|| SatoriError {
            message: format!("no live connection for login {}", grant.login_id), ambiguous: false,
        })?;
        let message_type = if group_id.is_some() { "group" } else { "private" };
        let body = json!({
            "channel_id": channel_id,
            "content": text,
            "message_type": message_type,
            "group_id": group_id,
            "user_id": user_id,
            "reply_to": reply_to,
            "message": [{"type": "text", "data": {"text": text}}],
        });
        let response = tokio::time::timeout(Duration::from_secs(30), self.post_request(&conn, "message.create").json(&body).send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let ambiguous = !e.is_connect();
                return Err(SatoriError { message: format!("message.create failed: {e}"), ambiguous });
            }
            Err(_) => return Err(SatoriError { message: "message.create timeout".into(), ambiguous: true }),
        };
        let status = response.status();
        let text_body = match tokio::time::timeout(Duration::from_secs(20), response.text()).await {
            Ok(Ok(t)) => t,
            _ => return Err(SatoriError { message: "message.create response lost".into(), ambiguous: true }),
        };
        if !status.is_success() {
            return Err(SatoriError { message: format!("message.create HTTP {}: {}", status.as_u16(), text_body.chars().take(200).collect::<String>()), ambiguous: status.is_server_error() });
        }
        let value: Value = if text_body.trim().is_empty() { Value::Null } else { serde_json::from_str(&text_body).unwrap_or(Value::Null) };
        let items = if let Some(array) = value.as_array() { array.clone() }
            else if let Some(array) = value.get("data").and_then(Value::as_array) { array.clone() }
            else if value.is_object() && value.get("id").is_some() { vec![value] } else { vec![] };
        let ids: Vec<String> = items.iter().filter_map(|item| item.get("id").and_then(Value::as_str).map(str::to_string)).collect();
        Ok(ids)
    }

    pub async fn call_api(&self, login_id: &str, method: &str, params: Value) -> Result<Value, SatoriError> {
        let conn = self.connections.read().unwrap().get(login_id).cloned().ok_or_else(|| SatoriError {
            message: format!("no live connection for login {login_id}"), ambiguous: false,
        })?;
        let response = tokio::time::timeout(Duration::from_secs(20), self.post_request(&conn, method).json(&params).send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Err(SatoriError { message: format!("{method} failed: {e}"), ambiguous: !e.is_connect() }),
            Err(_) => return Err(SatoriError { message: format!("{method} timeout"), ambiguous: true }),
        };
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(SatoriError { message: format!("{method} HTTP {}: {}", status.as_u16(), body.chars().take(200).collect::<String>()), ambiguous: status.is_server_error() });
        }
        if body.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }
}

fn id_val(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn events_url(endpoint: &str) -> String {
    let base = endpoint.trim_end_matches('/');
    let base = base.strip_suffix("/v1/events").unwrap_or(base);
    let base = base.strip_suffix("/v1").unwrap_or(base);
    let ws = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_string()
    };
    format!("{ws}/v1/events")
}

fn extract_text(content: &str) -> String {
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
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\u{22}").replace("&#39;", "\u{27}")
}

fn normalize_event(body: &Value, fallback: &Connection, session_tag: &str) -> InboundEvent {
    let event_type = body.get("type").and_then(Value::as_str).unwrap_or("unknown");
    let guild = body.get("guild").cloned().unwrap_or(Value::Null);
    let channel = body.get("channel").cloned().unwrap_or(Value::Null);
    let user = body.get("user").cloned().unwrap_or(Value::Null);
    let member = body.get("member").cloned().unwrap_or(Value::Null);
    let guild_id = id_val(guild.get("id").unwrap_or(&Value::Null));
    let mut channel_id = id_val(channel.get("id").unwrap_or(&Value::Null));
    let group_id = if !guild_id.is_empty() {
        Some(guild_id)
    } else if channel.get("type").and_then(Value::as_i64) == Some(0) {
        Some(channel_id.clone())
    } else {
        None
    };
    if channel_id.is_empty() {
        channel_id = group_id.clone().unwrap_or_default();
    }
    let mut user_id = id_val(body.pointer("/satori_qq/actual_user_id").unwrap_or(&Value::Null));
    if user_id.is_empty() {
        user_id = id_val(user.get("id").or_else(|| member.pointer("/user/id")).unwrap_or(&Value::Null));
    }
    let mut self_id = id_val(body.pointer("/login/user/id").unwrap_or(&Value::Null));
    if self_id.is_empty() {
        self_id = fallback.self_id.clone();
    }
    let platform = body.pointer("/login/platform").and_then(Value::as_str).unwrap_or(&fallback.platform).to_string();
    let login_id = format!("{platform}:{self_id}");
    let (topic, message_id, text, segments) = if event_type == "message-created" {
        let message = body.get("message").cloned().unwrap_or(Value::Null);
        let content = message.get("content").and_then(Value::as_str).unwrap_or("");
        let text = extract_text(content);
        let mid = id_val(message.get("id").unwrap_or(&Value::Null));
        ("message.created".to_string(), mid, text, Value::String(content.to_string()))
    } else {
        let topic = match event_type {
            "message-deleted" => "message.recalled",
            "guild-member-added" => "notice.group_increase",
            "guild-member-removed" => "notice.group_decrease",
            "guild-member-updated" if body.get("_type").and_then(Value::as_str) == Some("satori-qq/mute") => "notice.group_ban",
            "guild-added" => "notice.group_added",
            "guild-removed" => "notice.group_removed",
            "friend-added" => "notice.friend_added",
            "friend-removed" => "notice.friend_removed",
            "guild-request" => "request.group",
            "friend-request" => "request.friend",
            other => {
                let mapped = other.replace('-', ".");
                return InboundEvent {
                    topic: format!("event.{mapped}"),
                    event_id: format!("{}:{}:{}", login_id, body.get("sn").and_then(Value::as_i64).unwrap_or(0), event_type),
                    platform, adapter: fallback.adapter.clone(), login_id, self_id, channel_id, group_id,
                    user_id, message_id: String::new(), text: String::new(), reply_to: None,
                    segments: Value::Null, raw: body.clone(), timestamp: 0, received_at: now_ms(),
                    is_self: false, actor: None, call_chain: vec![],
                };
            }
        };
        let mid = id_val(body.pointer("/message/id").unwrap_or(&Value::Null));
        (topic.to_string(), mid, String::new(), Value::Null)
    };
    let sn = body.get("sn").and_then(Value::as_i64).unwrap_or(0);
    let raw_ts = body.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
    let timestamp = if raw_ts > 1_000_000_000_000 { raw_ts / 1000 } else { raw_ts };
    let event_id = format!("{login_id}:{sn}:{event_type}:{message_id}:{session_tag}");
    let is_self = event_type == "message-created" && user_id == self_id;
    InboundEvent {
        topic, event_id, platform, adapter: fallback.adapter.clone(), login_id, self_id,
        channel_id, group_id, user_id, message_id, text, reply_to: None, segments,
        raw: body.clone(), timestamp, received_at: now_ms(), is_self, actor: None, call_chain: vec![],
    }
}

async fn run_bot(app: Arc<App>, manager: Arc<SatoriManager>, bot: crate::config::BotConfig) {
    let endpoint = bot.url.trim().trim_end_matches('/').to_string();
    let mut backoff = 1u64;
    let mut session_sn: HashMap<String, i64> = HashMap::new();
    let mut session_id: Option<String> = None;
    loop {
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        match connect_once(&app, &manager, &bot, &endpoint, &mut session_sn, &mut session_id).await {
            Ok(()) => {
                app.log_line(&format!("satori {}: connection closed", bot.id));
                backoff = 1;
            }
            Err(error) => {
                app.log_line(&format!("satori {} {}: {error}", bot.id, endpoint));
            }
        }
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(8);
    }
}

async fn connect_once(app: &Arc<App>, manager: &Arc<SatoriManager>, bot: &crate::config::BotConfig, endpoint: &str, session_sn: &mut HashMap<String, i64>, session_id: &mut Option<String>) -> Result<(), String> {
    let url = events_url(endpoint);
    let stream = tokio::time::timeout(Duration::from_secs(10), tokio_tungstenite::connect_async(url.as_str())).await
        .map_err(|_| "connect timeout".to_string())?
        .map_err(|e| format!("connect: {e}"))?.0;
    let (mut ws_write, mut ws_read) = stream.split();
    let (out_tx, mut out_rx) = mpsc::channel::<String>(16);
    let writer = tokio::spawn(async move {
        while let Some(text) = out_rx.recv().await {
            if ws_write.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });
    let mut identify_body = json!({});
    if !bot.token.trim().is_empty() {
        identify_body["token"] = json!(bot.token);
    }
    if session_id.is_some() {
        if let Some(sn) = session_sn.values().max() {
            identify_body["sn"] = json!(sn);
        }
    }
    if out_tx.send(json!({"op": OP_IDENTIFY, "body": identify_body}).to_string()).await.is_err() {
        return Err("writer closed".into());
    }
    let ready;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("ready timeout".into());
        }
        match tokio::time::timeout(remaining, ws_read.next()).await {
            Err(_) => return Err("ready timeout".into()),
            Ok(None) => return Err("closed before ready".into()),
            Ok(Some(Err(e))) => return Err(format!("ws error: {e}")),
            Ok(Some(Ok(Message::Text(text)))) => {
                let packet: Value = serde_json::from_str(&text).map_err(|e| format!("bad frame: {e}"))?;
                match packet.get("op").and_then(Value::as_i64) {
                    Some(OP_READY) => {
                        ready = packet;
                        break;
                    }
                    Some(OP_PING) => {
                        let _ = out_tx.send(json!({"op": OP_PONG, "body": {}}).to_string()).await;
                    }
                    _ => {}
                }
            }
            Ok(Some(Ok(_))) => {}
        }
    }
    let login = ready.pointer("/body/logins/0").cloned().ok_or("READY has no logins")?;
    let self_id = id_val(login.pointer("/user/id").unwrap_or(&Value::Null));
    if self_id.is_empty() {
        return Err("READY login has no user id".into());
    }
    let platform = login.get("platform").and_then(Value::as_str).unwrap_or("red").to_string();
    let adapter = login.get("adapter").and_then(Value::as_str).unwrap_or("satori").to_string();
    let status = login.get("status").and_then(Value::as_i64).unwrap_or(1);
    let login_id = format!("{platform}:{self_id}");
    let epoch = manager.total_connects.fetch_add(1, Ordering::Relaxed) + 1;
    let conn = Arc::new(Connection {
        login_id: login_id.clone(), platform: platform.clone(), adapter: adapter.clone(), self_id: self_id.clone(),
        endpoint: endpoint.to_string(), token: bot.token.clone(),
        online: AtomicBool::new(status == 1), events_live: AtomicBool::new(true),
        connected_at: AtomicU64::new(now_secs() as u64), last_pong: AtomicU64::new(now_ms()),
        epoch: AtomicU64::new(epoch), tx: Mutex::new(Some(out_tx.clone())),
    });
    manager.connections.write().unwrap().insert(login_id.clone(), conn.clone());
    app.log_line(&format!("satori {} connected: {} ({}/{})", bot.id, login_id, adapter, platform));
    let new_session_id = ready.pointer("/body/mock/session_id").and_then(Value::as_str).map(str::to_string);
    let new_session = new_session_id != *session_id;
    if new_session {
        session_sn.clear();
    }
    *session_id = new_session_id.clone();
    let session_tag = new_session_id.unwrap_or_else(|| format!("epoch{epoch}"));
    let outcome = run_session(app, manager, &conn, &mut ws_read, &out_tx, session_sn, &session_tag).await;
    conn.events_live.store(false, Ordering::Relaxed);
    conn.online.store(false, Ordering::Relaxed);
    {
        let mut map = manager.connections.write().unwrap();
        if map.get(&login_id).is_some_and(|c| Arc::ptr_eq(c, &conn)) {
            map.remove(&login_id);
        }
    }
    *conn.tx.lock().unwrap() = None;
    writer.abort();
    outcome
}

type WsRead = futures_util::stream::SplitStream<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>>;

async fn run_session(app: &Arc<App>, manager: &Arc<SatoriManager>, conn: &Arc<Connection>, ws_read: &mut WsRead, out_tx: &mpsc::Sender<String>, session_sn: &mut HashMap<String, i64>, session_tag: &str) -> Result<(), String> {
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    loop {
        if app.shutdown.load(Ordering::Relaxed) {
            return Ok(());
        }
        tokio::select! {
            _ = ping.tick() => {
                if now_ms().saturating_sub(conn.last_pong.load(Ordering::Relaxed)) > 30_000 {
                    return Err("PONG timeout".into());
                }
                if out_tx.send(json!({"op": OP_PING, "body": {}}).to_string()).await.is_err() {
                    return Err("writer closed".into());
                }
            }
            frame = ws_read.next() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        conn.last_pong.store(now_ms(), Ordering::Relaxed);
                        let Ok(packet) = serde_json::from_str::<Value>(&text) else { continue; };
                        match packet.get("op").and_then(Value::as_i64) {
                            Some(OP_EVENT) => {
                                let Some(body) = packet.get("body") else { continue; };
                                let sid = id_val(body.pointer("/login/user/id").unwrap_or(&Value::Null));
                                let plat = body.pointer("/login/platform").and_then(Value::as_str).unwrap_or(&conn.platform);
                                let ev_login = if sid.is_empty() { conn.login_id.clone() } else { format!("{plat}:{sid}") };
                                let sn = body.get("sn").and_then(Value::as_i64).unwrap_or(0);
                                if sn > 0 {
                                    let prev = session_sn.get(&ev_login).copied().unwrap_or(0);
                                    if sn <= prev { continue; }
                                    session_sn.insert(ev_login, sn);
                                }
                                let event = normalize_event(body, conn, session_tag);
                                if !event.channel_id.is_empty() {
                                    manager.channel_routes.write().unwrap().insert(event.channel_id.clone(), event.login_id.clone());
                                }
                                manager.total_events.fetch_add(1, Ordering::Relaxed);
                                manager.last_event_at.store(now_ms(), Ordering::Relaxed);
                                if let Some(tx) = app.event_tx.lock().unwrap().clone() {
                                    if tx.try_send(event).is_err() {
                                        app.log_line("event queue full; dropped event");
                                    }
                                }
                            }
                            Some(OP_PING) => {
                                let _ = out_tx.send(json!({"op": OP_PONG, "body": {}}).to_string()).await;
                            }
                            Some(OP_PONG) => {
                                conn.last_pong.store(now_ms(), Ordering::Relaxed);
                            }
                            Some(OP_READY) => {
                                if let Some(login) = packet.pointer("/body/logins/0") {
                                    let st = login.get("status").and_then(Value::as_i64).unwrap_or(1);
                                    conn.online.store(st == 1, Ordering::Relaxed);
                                }
                            }
                            _ => {}
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => return Ok(()),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(format!("ws error: {e}")),
                }
            }
        }
    }
}
