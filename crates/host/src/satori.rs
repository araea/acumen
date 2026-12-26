use crate::app::{App, Grant};
use crate::event::InboundEvent;
use crate::util::{now_ms, now_secs};
use futures_util::{SinkExt, StreamExt};
use quick_xml::Reader as XmlReader;
use quick_xml::events::Event as XmlEvent;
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
    /// 明确在交给 QQ 之前被拒（429/503 限流、稳定中、媒体上传失败）：可在指定毫秒后安全自动重投。
    pub retry_unsent_ms: Option<u64>,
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
    pub profile: RwLock<ConnectionProfile>,
    pub tx: Mutex<Option<mpsc::Sender<String>>>,
}

#[derive(Debug, Clone, Default)]
pub struct ConnectionProfile {
    pub name: String,
    pub nick: String,
    pub avatar: String,
}

fn profile_from_login(login: &Value) -> ConnectionProfile {
    let user = login.get("user").cloned().unwrap_or(Value::Null);
    let text = |key: &str| {
        user.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_default()
    };
    let mut name = text("name");
    let nick = text("nick");
    if name.is_empty() {
        name = nick.clone();
    }
    // Adapters in the wild use all of these spellings. Keep the profile
    // normalized so the console proxy has one reliable source of truth.
    let mut avatar = ["avatar", "avatar_url", "avatarUrl", "headimgurl", "icon"]
        .iter()
        .find_map(|key| {
            let v = text(key);
            (!v.is_empty()).then_some(v)
        })
        .unwrap_or_default();
    let platform = login.get("platform").and_then(Value::as_str).unwrap_or("");
    let self_id = id_string(user.get("id").unwrap_or(&Value::Null));
    if avatar.is_empty()
        && matches!(platform.to_ascii_lowercase().as_str(), "red" | "qq")
        && !self_id.is_empty()
        && self_id.bytes().all(|b| b.is_ascii_digit())
    {
        avatar = format!("https://q.qlogo.cn/headimg_dl?dst_uin={self_id}&spec=640");
    }
    ConnectionProfile { name, nick, avatar }
}

pub struct SatoriManager {
    pub connections: RwLock<HashMap<String, Arc<Connection>>>,
    pub http: reqwest::Client,
    pub total_connects: AtomicU64,
    pub total_events: AtomicU64,
    pub last_event_at: AtomicU64,
    started: AtomicBool,
    bot_tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

fn id_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn wire_channel_matches(actual: &str, expected: &str, is_group: bool) -> bool {
    if actual == expected {
        return true;
    }
    let norm = |s: &str| -> String {
        if is_group {
            s.strip_prefix("group:").unwrap_or(s).to_string()
        } else {
            crate::receipts::strip_private_prefix(s).to_string()
        }
    };
    norm(actual) == norm(expected)
        && (is_group || actual.starts_with("private:")) == expected.starts_with("private:")
}

/// satori-link/v1 错误对象里的机器可读字段。旧适配器没有这些字段时仍走下面的兼容推断。
struct ContractErrorHint {
    category: String,
    retry_class: Option<String>,
    retry_after_ms: Option<u64>,
}

fn contract_error_hint(body: &str) -> Option<ContractErrorHint> {
    let trimmed = body.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    let category = value.get("category").and_then(Value::as_str)?.to_string();
    Some(ContractErrorHint {
        category,
        retry_class: value
            .get("retry_class")
            .and_then(Value::as_str)
            .map(str::to_string),
        retry_after_ms: value.get("retry_after_ms").and_then(Value::as_u64),
    })
}

/// HTTP 5xx 歧义判定：QQ 内核/服务器已给出明确失败码（如 code=110 被移出群）或明确“请求未交给 QQ”的 503，
/// 属于确定失败，绝不进入对账去本地历史里捞失败气泡；只有网络超时、网关断链、明确 outcome unknown 才算结果不明。
fn classify_5xx_ambiguous(status: u16, body: &str) -> bool {
    if let Some(hint) = contract_error_hint(body) {
        if hint.category == "outcome_unknown"
            || hint.retry_class.as_deref() == Some("unknown_outcome")
        {
            return true;
        }
        if matches!(
            hint.category.as_str(),
            "unsupported"
                | "permission_denied"
                | "invalid_target"
                | "temporarily_unavailable"
                | "rate_limited"
                | "platform_error"
        ) {
            return false;
        }
    }
    if body.contains("send outcome unknown")
        || body.contains("outcome unknown")
        || body.contains("code=-2")
    {
        return true;
    }
    if status == 500 && body.contains("send failed (code=") {
        return false;
    }
    if status == 503
        && (body.contains("session_stabilizing")
            || body.contains("kernel_offline")
            || body.contains("rate_limit")
            || body.contains("busy"))
    {
        return false;
    }
    true
}

fn parse_retry_after_ms(raw: &str) -> Option<u64> {
    let text = raw.trim().to_ascii_lowercase();
    if let Ok(secs) = text.parse::<f64>() {
        if secs.is_finite() && secs >= 0.0 {
            return Some((secs * 1000.0) as u64);
        }
    }
    None
}

fn retry_after_from_body(body: &str) -> Option<u64> {
    let lower = body.to_ascii_lowercase();
    let pos = lower.find("retry after")?;
    let tail = &lower[pos + "retry after".len()..];
    let digits: String = tail
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits
        .parse::<u64>()
        .ok()
        .map(|secs| secs.saturating_mul(1000))
}

/// 只有能证明「请求在交给 QQ 之前就被拒绝」的 429/503 才进入宿主安全重投；
/// 一旦请求可能已到内核，就绝不盲重发，只能走 unknown 对账。
fn classify_retry_unsent(
    status: u16,
    body: &str,
    header_retry_after_ms: Option<u64>,
) -> Option<u64> {
    if let Some(hint) = contract_error_hint(body) {
        let retry = hint.retry_class.as_deref();
        if hint.category == "outcome_unknown" || retry == Some("unknown_outcome") {
            return None;
        }
        if retry == Some("never") {
            return None;
        }
        if matches!(retry, Some("safe") | Some("safe_after_delay")) {
            let default_ms = match hint.category.as_str() {
                "rate_limited" => 3000,
                "temporarily_unavailable" => 5000,
                _ => 2000,
            };
            let hinted = hint
                .retry_after_ms
                .or(header_retry_after_ms)
                .or_else(|| retry_after_from_body(body))
                .unwrap_or(default_ms);
            let (low, high) = if hint.category == "rate_limited" {
                (500, 30_000)
            } else {
                (500, 60_000)
            };
            return Some(hinted.clamp(low, high));
        }
        if matches!(
            hint.category.as_str(),
            "unsupported" | "permission_denied" | "invalid_target" | "platform_error"
        ) {
            return None;
        }
    }
    let lower = body.to_ascii_lowercase();
    let hinted = header_retry_after_ms.or_else(|| retry_after_from_body(body));
    if status == 429 {
        return Some(hinted.unwrap_or(3000).clamp(500, 30_000));
    }
    if status == 503 {
        let pre_dispatch = lower.contains("session_stabilizing")
            || lower.contains("session stabilizing")
            || lower.contains("kernel_offline")
            || lower.contains("kernel offline")
            || lower.contains("rate_limit")
            || lower.contains("outbound_queue")
            || lower.contains("busy")
            || lower.contains("media_transfer_failed");
        if pre_dispatch {
            let default_ms = if lower.contains("media_transfer_failed") {
                2000
            } else {
                5000
            };
            return Some(hinted.unwrap_or(default_ms).clamp(500, 60_000));
        }
    }
    None
}

impl SatoriManager {
    pub fn new() -> Self {
        // 不设客户端全局总超时：媒体上传/视频发送在内核侧可持续数十秒到数分钟，统一由每次请求显式限时。
        let http = crate::http::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            connections: RwLock::new(HashMap::new()),
            http,
            total_connects: AtomicU64::new(0),
            total_events: AtomicU64::new(0),
            last_event_at: AtomicU64::new(0),
            started: AtomicBool::new(false),
            bot_tasks: Mutex::new(Vec::new()),
        }
    }

    pub fn start(self: &Arc<Self>, app: &Arc<App>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = rustls::crypto::ring::default_provider().install_default();
        self.spawn_bots(app);
    }

    fn spawn_bots(self: &Arc<Self>, app: &Arc<App>) {
        let bots = app.config.read().unwrap().bots.clone();
        let mut tasks = self.bot_tasks.lock().unwrap_or_else(|e| e.into_inner());
        for bot in bots {
            if !bot.enabled || bot.protocol != "satori" || bot.url.trim().is_empty() {
                if bot.enabled {
                    app.log_line(&format!(
                        "bot {} skipped: protocol={} url={}",
                        bot.id, bot.protocol, bot.url
                    ));
                }
                continue;
            }
            let manager = self.clone();
            let app2 = app.clone();
            let id = bot.id.clone();
            let handle = tokio::spawn(async move {
                run_bot(app2, manager, bot).await;
            });
            tasks.push(handle);
            app.log_line(&format!("bot {} connection task started", id));
        }
    }

    /// 配置热加载后重启所有连接任务：旧任务立即中止，按新配置重新连接。
    pub fn restart(self: &Arc<Self>, app: &Arc<App>) {
        let tasks: Vec<_> = self
            .bot_tasks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain(..)
            .collect();
        for task in tasks {
            task.abort();
        }
        self.connections
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        app.log_line("satori connections restarting");
        self.spawn_bots(app);
    }

    pub fn snapshot(&self) -> Value {
        let connections: Vec<Value> = self.connections.read().unwrap().values().map(|c| {
            let profile = c.profile.read().unwrap_or_else(|e| e.into_inner()).clone();
            // `events_live` 是宿主 WebSocket 会话仍然活着的权威事实；Satori 的 `login.status`
            // 只是适配器某一刻上报的平台状态，可能在 QQ/微信后台驻留时滞后或误报 0。
            // 只要事件流仍在线，对用户来说连接就是已连接/在线，不能被过期的 status 拖成离线。
            let events_live = c.events_live.load(Ordering::Relaxed);
            let connected = events_live || c.online.load(Ordering::Relaxed);
            json!({
                "login_id": c.login_id, "platform": c.platform, "adapter": c.adapter, "self_id": c.self_id,
                "online": connected, "events_live": events_live, "connected": connected,
                "connected_at": c.connected_at.load(Ordering::Relaxed),
                "epoch": c.epoch.load(Ordering::Relaxed), "endpoint": c.endpoint,
                "name": profile.name, "nick": profile.nick, "avatar": profile.avatar,
            })
        }).collect();
        json!({
            "connections": connections,
            "total_connects": self.total_connects.load(Ordering::Relaxed),
            "total_events": self.total_events.load(Ordering::Relaxed),
            "last_event_at": self.last_event_at.load(Ordering::Relaxed),
        })
    }
}

impl SatoriManager {
    /// 显式绑定发送账号：只按 login_id 或 platform(+adapter) 解析，不在多个账号/平台间猜测。
    /// 返回 (错误码, 错误信息)，供宿主服务转成 ProtoError。
    pub fn resolve_connection(
        &self,
        platform: &str,
        adapter: &str,
        login_id: &str,
    ) -> Result<Arc<Connection>, (&'static str, String)> {
        let map = self.connections.read().unwrap_or_else(|e| e.into_inner());
        if !login_id.is_empty() {
            let conn = map.get(login_id).cloned().ok_or((
                "not_connected",
                format!("login {login_id} is not connected"),
            ))?;
            if !platform.is_empty() && conn.platform != platform {
                return Err((
                    "bad_params",
                    format!(
                        "login {login_id} belongs to platform {}, not {platform}",
                        conn.platform
                    ),
                ));
            }
            if !adapter.is_empty() && conn.adapter != adapter {
                return Err((
                    "bad_params",
                    format!(
                        "login {login_id} uses adapter {}, not {adapter}",
                        conn.adapter
                    ),
                ));
            }
            if !conn.online.load(Ordering::Relaxed) && !conn.events_live.load(Ordering::Relaxed) {
                return Err(("not_connected", format!("login {login_id} is offline")));
            }
            return Ok(conn);
        }
        if platform.is_empty() {
            return Err((
                "target_platform_required",
                "explicit platform or login_id required".into(),
            ));
        }
        let mut live: Vec<Arc<Connection>> = map
            .values()
            .filter(|c| {
                c.platform == platform
                    && (adapter.is_empty() || c.adapter == adapter)
                    && (c.online.load(Ordering::Relaxed) || c.events_live.load(Ordering::Relaxed))
            })
            .cloned()
            .collect();
        live.sort_by(|a, b| a.login_id.cmp(&b.login_id));
        if live.is_empty() {
            return Err((
                "not_connected",
                format!("no connected login for platform {platform}"),
            ));
        }
        if live.len() > 1 {
            let names: Vec<&str> = live.iter().map(|c| c.login_id.as_str()).collect();
            return Err((
                "ambiguous_target",
                format!(
                    "multiple connected logins for platform {platform}: {}; bind explicit login_id",
                    names.join(", ")
                ),
            ));
        }
        Ok(live.remove(0))
    }

    /// 按 login_id 取连接（不要求在线）：调度登记时可先绑定已知账号。
    pub fn lookup_connection(&self, login_id: &str) -> Option<Arc<Connection>> {
        self.connections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(login_id)
            .cloned()
    }

    fn post_request(&self, conn: &Connection, method: &str) -> reqwest::RequestBuilder {
        let url = format!("{}/v1/{}", conn.endpoint.trim_end_matches('/'), method);
        let mut req = self
            .http
            .post(url)
            .header("Satori-Platform", &conn.platform)
            .header("Satori-User-ID", &conn.self_id);
        if !conn.token.is_empty() {
            req = req.bearer_auth(&conn.token);
        }
        req
    }

    pub async fn send(
        &self,
        grant: &Grant,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Vec<String>, SatoriError> {
        self.create_message(
            &grant.login_id,
            channel_id,
            group_id,
            user_id,
            text,
            reply_to,
            true,
        )
        .await
    }

    pub async fn call_api(
        &self,
        login_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, SatoriError> {
        self.call_api_timeout(login_id, method, params, 20).await
    }

    pub async fn call_api_timeout(
        &self,
        login_id: &str,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> Result<Value, SatoriError> {
        let conn = self
            .connections
            .read()
            .unwrap()
            .get(login_id)
            .cloned()
            .ok_or_else(|| SatoriError {
                message: format!("no live connection for login {login_id}"),
                ambiguous: false,
                retry_unsent_ms: None,
            })?;
        let timeout_secs = timeout_secs.clamp(1, 300);
        let req = self
            .post_request(&conn, method)
            .json(&params)
            .timeout(Duration::from_secs(timeout_secs + 2));
        let response = tokio::time::timeout(Duration::from_secs(timeout_secs), req.send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                return Err(SatoriError {
                    message: format!("{method} failed: {e}"),
                    ambiguous: !e.is_connect(),
                    retry_unsent_ms: None,
                });
            }
            Err(_) => {
                return Err(SatoriError {
                    message: format!("{method} timeout"),
                    ambiguous: true,
                    retry_unsent_ms: None,
                });
            }
        };
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(SatoriError {
                message: format!(
                    "{method} HTTP {}: {}",
                    status.as_u16(),
                    body.chars().take(200).collect::<String>()
                ),
                ambiguous: status.is_server_error(),
                retry_unsent_ms: None,
            });
        }
        if body.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }
}

impl SatoriManager {
    /// 单页 message.list（direction=before，order=asc），返回消息与下一页游标（next 为字符串消息序号）。
    pub async fn list_messages_page(
        &self,
        login_id: &str,
        channel_id: &str,
        limit: u32,
        next: Option<&str>,
        timeout_secs: u64,
    ) -> Result<(Vec<Value>, Option<String>), SatoriError> {
        let mut params = json!({"channel_id": channel_id, "limit": limit.clamp(1, 100), "direction": "before", "order": "asc"});
        if let Some(cur) = next.map(str::trim).filter(|s| !s.is_empty() && *s != "0") {
            params["next"] = json!(cur);
        }
        let value = self
            .call_api_timeout(login_id, "message.list", params, timeout_secs)
            .await?;
        let items = if let Some(array) = value.as_array() {
            array.clone()
        } else if let Some(array) = value.get("data").and_then(Value::as_array) {
            array.clone()
        } else if value.is_object() && value.get("id").is_some() {
            vec![value.clone()]
        } else {
            vec![]
        };
        let next_cursor = value
            .get("next")
            .map(id_string)
            .filter(|s| !s.is_empty() && s != "0");
        Ok((items, next_cursor))
    }

    /// 按 message_id 精确点查（O(1)）：404/未找到返回 Ok(None)，不触发网络重试风暴。
    pub async fn get_message(
        &self,
        login_id: &str,
        channel_id: &str,
        message_id: &str,
    ) -> Result<Option<Value>, SatoriError> {
        if message_id.trim().is_empty() {
            return Ok(None);
        }
        let value = match self
            .call_api_timeout(
                login_id,
                "message.get",
                json!({
                    "channel_id": channel_id, "message_id": message_id
                }),
                10,
            )
            .await
        {
            Ok(v) => v,
            Err(e)
                if e.message.contains("HTTP 404")
                    || e.message.contains("HTTP 400") && e.message.contains("not found") =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        if value.is_object() && value.get("id").is_some() {
            return Ok(Some(value));
        }
        if let Some(data) = value
            .get("data")
            .filter(|d| d.is_object() && d.get("id").is_some())
        {
            return Ok(Some(data.clone()));
        }
        Ok(None)
    }

    pub async fn upload_file(
        &self,
        login_id: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<String, SatoriError> {
        let conn = self
            .connections
            .read()
            .unwrap()
            .get(login_id)
            .cloned()
            .ok_or_else(|| SatoriError {
                message: format!("no live connection for login {login_id}"),
                ambiguous: false,
                retry_unsent_ms: None,
            })?;
        let part = reqwest::multipart::Part::bytes(bytes)
            .file_name(name.to_string())
            .mime_str(mime)
            .map_err(|e| SatoriError {
                message: format!("bad mime: {e}"),
                ambiguous: false,
                retry_unsent_ms: None,
            })?;
        let form = reqwest::multipart::Form::new().part("file", part);
        let upload_secs = crate::util::env_var("ACUMEN_UPLOAD_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(|v| v.clamp(30, 1200))
            .unwrap_or(300);
        let upload_req = self
            .post_request(&conn, "upload.create")
            .multipart(form)
            .timeout(Duration::from_secs(upload_secs + 15));
        let response =
            tokio::time::timeout(Duration::from_secs(upload_secs), upload_req.send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                return Err(SatoriError {
                    message: format!("upload.create failed: {e}"),
                    ambiguous: false,
                    retry_unsent_ms: if e.is_connect() { None } else { Some(2000) },
                });
            }
            Err(_) => {
                return Err(SatoriError {
                    message: "upload.create timeout".into(),
                    ambiguous: false,
                    retry_unsent_ms: Some(2000),
                });
            }
        };
        let status = response.status();
        let header_retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after_ms);
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let retry_ms = classify_retry_unsent(status.as_u16(), &body, header_retry_after);
            return Err(SatoriError {
                message: format!(
                    "upload.create HTTP {}: {}",
                    status.as_u16(),
                    body.chars().take(200).collect::<String>()
                ),
                ambiguous: false,
                retry_unsent_ms: retry_ms,
            });
        }
        let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        if let Some(file) = value.get("file").and_then(Value::as_str) {
            return Ok(file.to_string());
        }
        if let Some(file) = value.pointer("/data/file").and_then(Value::as_str) {
            return Ok(file.to_string());
        }
        if let Some(file) = value
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.get("file"))
            .and_then(Value::as_str)
        {
            return Ok(file.to_string());
        }
        Err(SatoriError {
            message: "upload.create response has no file resource".into(),
            ambiguous: true,
            retry_unsent_ms: None,
        })
    }

    pub async fn send_content(
        &self,
        login_id: &str,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        content: &str,
        reply_to: Option<&str>,
    ) -> Result<Vec<String>, SatoriError> {
        self.create_message(
            login_id, channel_id, group_id, user_id, content, reply_to, false,
        )
        .await
    }

    /// 统一 message.create 出口：线网 channel_id 归一、确定性业务失败不误判为“结果不明”、200 响应落点复核。
    async fn create_message(
        &self,
        login_id: &str,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
        include_plain: bool,
    ) -> Result<Vec<String>, SatoriError> {
        let conn = self
            .connections
            .read()
            .unwrap()
            .get(login_id)
            .cloned()
            .ok_or_else(|| SatoriError {
                message: format!("no live connection for login {login_id}"),
                ambiguous: false,
                retry_unsent_ms: None,
            })?;
        let group_val: Option<String> = group_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.strip_prefix("group:").unwrap_or(s).to_string());
        let is_group = group_val.is_some()
            || (group_id.is_none() && user_id.is_none() && !channel_id.starts_with("private:"));
        let (wire_channel, user_val, gid_val, message_type) = if let Some(gid) = group_val {
            let bare_gid = gid.strip_prefix("private:").unwrap_or(&gid).to_string();
            (bare_gid.clone(), None, Some(bare_gid), "group")
        } else {
            let raw_peer = user_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| crate::receipts::strip_private_prefix(channel_id));
            let bare_user = crate::receipts::strip_private_prefix(raw_peer).to_string();
            let wechat = crate::receipts::is_wechat_platform(&conn.platform, &conn.adapter);
            if bare_user.is_empty() {
                return Err(SatoriError {
                    message: "private channel missing peer id".into(),
                    ambiguous: false,
                    retry_unsent_ms: None,
                });
            }
            let wire = if wechat {
                bare_user.clone()
            } else {
                format!("private:{bare_user}")
            };
            (wire, Some(bare_user), None, "private")
        };
        let mut body = json!({
            "channel_id": wire_channel,
            "content": text,
            "message_type": message_type,
            "group_id": gid_val,
            "user_id": user_val,
            "reply_to": reply_to,
        });
        if include_plain {
            body["message"] = json!([{"type": "text", "data": {"text": text}}]);
        }
        let expected_type: i64 = if is_group { 0 } else { 1 };
        let has_media = text.contains("<video")
            || text.contains("<audio")
            || text.contains("<file")
            || text.contains("<img");
        let timeout_secs = if has_media {
            crate::util::env_var("ACUMEN_MSG_CREATE_MEDIA_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(180)
                .clamp(1, 900)
        } else {
            crate::util::env_var("ACUMEN_MSG_CREATE_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(70)
                .clamp(1, 300)
        };
        let create_req = self
            .post_request(&conn, "message.create")
            .json(&body)
            .timeout(Duration::from_secs(timeout_secs + 5));
        let response =
            tokio::time::timeout(Duration::from_secs(timeout_secs), create_req.send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let ambiguous = !e.is_connect();
                return Err(SatoriError {
                    message: format!("message.create failed: {e}"),
                    ambiguous,
                    retry_unsent_ms: None,
                });
            }
            Err(_) => {
                return Err(SatoriError {
                    message: "message.create timeout".into(),
                    ambiguous: true,
                    retry_unsent_ms: None,
                });
            }
        };
        let status = response.status();
        let header_retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after_ms);
        let text_body = match tokio::time::timeout(Duration::from_secs(20), response.text()).await {
            Ok(Ok(t)) => t,
            _ => {
                return Err(SatoriError {
                    message: "message.create response lost".into(),
                    ambiguous: true,
                    retry_unsent_ms: None,
                });
            }
        };
        if !status.is_success() {
            let retry_unsent_ms =
                classify_retry_unsent(status.as_u16(), &text_body, header_retry_after);
            let ambiguous = if retry_unsent_ms.is_some() {
                false
            } else if status.is_server_error() {
                classify_5xx_ambiguous(status.as_u16(), &text_body)
            } else {
                false
            };
            return Err(SatoriError {
                message: format!(
                    "message.create HTTP {}: {}",
                    status.as_u16(),
                    text_body.chars().take(400).collect::<String>()
                ),
                ambiguous,
                retry_unsent_ms,
            });
        }
        let value: Value = if text_body.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text_body).unwrap_or(Value::Null)
        };
        let items = if let Some(array) = value.as_array() {
            array.clone()
        } else if let Some(array) = value.get("data").and_then(Value::as_array) {
            array.clone()
        } else if value.is_object() && value.get("id").is_some() {
            vec![value]
        } else {
            vec![]
        };
        for item in &items {
            if let Some(ch) = item.get("channel").filter(|c| c.is_object()) {
                if let Some(ct) = ch.get("type").and_then(Value::as_i64) {
                    if ct != expected_type {
                        return Err(SatoriError {
                            message: format!(
                                "message.create 落点类型不符：期望 {} (type={expected_type})，服务端返回 channel.type={ct}",
                                message_type
                            ),
                            ambiguous: false,
                            retry_unsent_ms: None,
                        });
                    }
                }
                if let Some(cid) = ch.get("id").map(id_string).filter(|s| !s.is_empty()) {
                    if !wire_channel_matches(&cid, &wire_channel, is_group) {
                        return Err(SatoriError {
                            message: format!(
                                "message.create 落点会话不符：期望 {wire_channel}，服务端返回 {cid}"
                            ),
                            ambiguous: false,
                            retry_unsent_ms: None,
                        });
                    }
                }
            }
        }
        Ok(items
            .iter()
            .map(|item| id_string(item.get("id").unwrap_or(&Value::Null)))
            .filter(|s| !s.is_empty())
            .collect())
    }
}

pub(crate) fn id_val(value: &Value) -> String {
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
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\u{22}")
        .replace("&#39;", "\u{27}")
}

fn xml_local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or("").to_ascii_lowercase()
}

fn xml_attrs(e: &quick_xml::events::BytesStart<'_>) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for attr in e.attributes().flatten() {
        let key = xml_local(attr.key.as_ref());
        // XML 属性值按规范必须反转义：QQ 卡片是 <satori-qq:json data="{&quot;meta&quot;:...}"/>，
        // 不反转义会把 &quot; 留在 JSON 里，下游解析失败并把预览图当链接。
        let value = attr
            .unescape_value()
            .map(|value| value.into_owned())
            .unwrap_or_else(|_| attr.value.to_string());
        out.insert(key, value);
    }
    out
}

fn push_text_segment(segments: &mut Vec<Value>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = segments.last_mut() {
        if last.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(slot) = last
                .pointer_mut("/data/text")
                .and_then(|v| v.as_str())
                .map(str::to_string)
            {
                let mut merged = slot;
                merged.push_str(text);
                last["data"]["text"] = json!(merged);
                return;
            }
        }
    }
    segments.push(json!({"type": "text", "data": {"text": text}}));
}

/// Satori XML 方言会把布尔属性写成裸属性（如 <message forward id="..."/>），
/// 标准 XML 解析器要求属性必须有值；先在标签内规范化，引号里的内容原样保留。
fn normalize_satori_xml(content: &str) -> String {
    if !content.contains('<') {
        return content.to_string();
    }
    let chars: Vec<char> = content.chars().collect();
    let mut out = String::with_capacity(content.len() + 16);
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] != '<' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        if i + 1 < chars.len() && matches!(chars[i + 1], '/' | '!' | '?') {
            while i < chars.len() {
                out.push(chars[i]);
                let done = chars[i] == '>';
                i += 1;
                if done {
                    break;
                }
            }
            continue;
        }
        out.push('<');
        i += 1;
        while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], '>' | '/') {
            out.push(chars[i]);
            i += 1;
        }
        loop {
            while i < chars.len() && chars[i].is_whitespace() {
                out.push(chars[i]);
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            if chars[i] == '>' {
                out.push('>');
                i += 1;
                break;
            }
            if chars[i] == '/' {
                out.push('/');
                i += 1;
                continue;
            }
            let start = i;
            while i < chars.len()
                && !chars[i].is_whitespace()
                && !matches!(chars[i], '=' | '/' | '>')
            {
                i += 1;
            }
            if i == start {
                out.push(chars[i]);
                i += 1;
                continue;
            }
            for ch in &chars[start..i] {
                out.push(*ch);
            }
            let mut gap = String::new();
            while i < chars.len() && chars[i].is_whitespace() {
                gap.push(chars[i]);
                i += 1;
            }
            if i < chars.len() && chars[i] == '=' {
                out.push_str(&gap);
                out.push('=');
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    out.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() && matches!(chars[i], '"' | '\'') {
                    let quote = chars[i];
                    out.push(quote);
                    i += 1;
                    while i < chars.len() {
                        let ch = chars[i];
                        out.push(ch);
                        i += 1;
                        if ch == quote {
                            break;
                        }
                    }
                } else {
                    while i < chars.len()
                        && !chars[i].is_whitespace()
                        && !matches!(chars[i], '>' | '/')
                    {
                        out.push(chars[i]);
                        i += 1;
                    }
                }
            } else {
                out.push_str("=\"true\"");
                out.push_str(&gap);
            }
        }
    }
    out
}

fn snake_attr_key(key: &str) -> String {
    let mut out = String::new();
    let mut prev_lower_or_digit = false;
    for ch in key.chars() {
        if matches!(ch, '-' | '_' | ' ') {
            if !out.is_empty() && !out.ends_with('_') {
                out.push('_');
            }
            prev_lower_or_digit = false;
        } else if ch.is_ascii_uppercase() {
            if prev_lower_or_digit && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
            prev_lower_or_digit = false;
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_lower_or_digit = ch.is_ascii_alphanumeric();
        }
    }
    while out.ends_with('_') {
        out.pop();
    }
    out
}

fn attr_value_for_key(key: &str, raw: &str) -> Value {
    // 媒体尺寸/类型这类字段给数字，其余保留字符串，避免插件按字符串读时丢精度或类型错。
    if matches!(
        key,
        "sub_type" | "file_size" | "width" | "height" | "duration" | "size"
    ) {
        if let Ok(n) = raw.trim().parse::<i64>() {
            return json!(n);
        }
    }
    json!(raw)
}

fn normalized_attrs(
    attrs: &std::collections::HashMap<String, String>,
) -> serde_json::Map<String, Value> {
    let mut data = serde_json::Map::new();
    for (key, value) in attrs {
        let normalized = snake_attr_key(key);
        if normalized.is_empty() {
            continue;
        }
        data.insert(normalized.clone(), attr_value_for_key(&normalized, value));
    }
    data
}

fn string_attr(data: &mut serde_json::Map<String, Value>, key: &str, fallback: &str) {
    let value = data
        .get(key)
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| fallback.to_string());
    data.insert(key.to_string(), json!(value));
}

/// 把 Satori 消息 XML 解析成纯文本、结构化消息段与引用目标。
/// 解析失败时退回旧的去标签文本，保证任何外来内容都不会丢。
pub(crate) fn parse_content(content: &str) -> (String, Value, Option<String>) {
    if content.trim().is_empty() {
        return (String::new(), json!([]), None);
    }
    let normalized = normalize_satori_xml(content);
    let mut reader = XmlReader::from_str(&normalized);
    reader.config_mut().trim_text(false);
    let mut text = String::new();
    let mut segments: Vec<Value> = Vec::new();
    let mut reply_to: Option<String> = None;
    loop {
        match reader.read_event() {
            Ok(XmlEvent::Start(e)) | Ok(XmlEvent::Empty(e)) => {
                let name = xml_local(e.name().as_ref());
                let attrs = xml_attrs(&e);
                match name.as_str() {
                    "message" | "root" => {
                        // Satori 的合并转发是 <message forward id="..."/>；它和消息根标签同名，
                        // 只看名字会被当成根节点丢掉。
                        if name == "message"
                            && attrs
                                .get("forward")
                                .is_some_and(|v| !matches!(v.as_str(), "false" | "0"))
                        {
                            let data: serde_json::Map<String, Value> =
                                attrs.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                            segments.push(json!({"type": "forward", "data": data}));
                        }
                    }
                    "at" => {
                        let mut data = normalized_attrs(&attrs);
                        string_attr(&mut data, "id", "");
                        string_attr(&mut data, "name", "");
                        let id = data
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if id.eq_ignore_ascii_case("all") && !data.contains_key("type") {
                            data.insert("type".into(), json!("all"));
                        }
                        segments.push(json!({"type": "at", "data": data}));
                    }
                    "img" | "image" => {
                        let mut data = normalized_attrs(&attrs);
                        string_attr(&mut data, "src", "");
                        string_attr(&mut data, "file", "");
                        segments.push(json!({"type": "image", "data": data}));
                    }
                    "file" => {
                        let mut data = normalized_attrs(&attrs);
                        string_attr(&mut data, "src", "");
                        string_attr(&mut data, "name", "");
                        if let Some(raw) = attrs.get("size") {
                            if let Ok(n) = raw.parse::<u64>() {
                                data.insert("size".into(), json!(n));
                            }
                        } else if let Some(raw) =
                            attrs.get("file-size").or_else(|| attrs.get("file_size"))
                        {
                            if let Ok(n) = raw.parse::<u64>() {
                                data.insert("size".into(), json!(n));
                            }
                        }
                        segments.push(json!({"type": "file", "data": data}));
                    }
                    "audio" | "video" | "face" | "emoji" | "button" => {
                        let mut data = normalized_attrs(&attrs);
                        let kind = if name == "emoji" {
                            "face"
                        } else {
                            name.as_str()
                        };
                        if kind == "face" {
                            string_attr(&mut data, "id", "");
                        }
                        segments.push(json!({"type": kind, "data": data}));
                    }
                    "quote" => {
                        let id = attrs.get("id").cloned().unwrap_or_default();
                        if !id.is_empty() {
                            reply_to = Some(id.clone());
                        }
                        segments.push(json!({"type": "quote", "data": {"id": id}}));
                    }
                    "forward" => {
                        let data: serde_json::Map<String, Value> =
                            attrs.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
                        segments.push(json!({"type": "forward", "data": data}));
                    }
                    other => {
                        let mut data = normalized_attrs(&attrs);
                        if other == "mface" {
                            if data
                                .get("emoji_id")
                                .and_then(Value::as_str)
                                .is_none_or(str::is_empty)
                            {
                                if let Some(id) = data
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                {
                                    data.insert("emoji_id".into(), json!(id));
                                }
                            }
                            string_attr(&mut data, "emoji_id", "");
                        }
                        segments.push(json!({"type": other, "data": data}));
                    }
                }
            }
            Ok(XmlEvent::Text(e)) => {
                let raw = e.into_inner();
                let decoded = quick_xml::escape::unescape(raw.as_ref())
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| raw.as_ref().to_string());
                text.push_str(&decoded);
                push_text_segment(&mut segments, &decoded);
            }
            Ok(XmlEvent::CData(e)) => {
                let decoded = e.into_inner().as_ref().to_string();
                text.push_str(&decoded);
                push_text_segment(&mut segments, &decoded);
            }
            Ok(XmlEvent::GeneralRef(r)) => {
                let name = r.into_inner().as_ref().to_string();
                let value = if let Some(number) = name.strip_prefix("#x") {
                    u32::from_str_radix(number, 16)
                        .ok()
                        .and_then(char::from_u32)
                } else if let Some(number) = name.strip_prefix('#') {
                    number.parse::<u32>().ok().and_then(char::from_u32)
                } else {
                    quick_xml::escape::resolve_xml_entity(&name).and_then(|v| v.chars().next())
                }
                .map(|c| c.to_string())
                .unwrap_or_else(|| format!("&{name};"));
                text.push_str(&value);
                push_text_segment(&mut segments, &value);
            }
            Ok(XmlEvent::Eof) => break,
            Err(_) => {
                let plain = extract_text(content);
                let segments = if plain.is_empty() {
                    json!([])
                } else {
                    json!([{"type": "text", "data": {"text": plain}}])
                };
                return (plain, segments, None);
            }
            _ => {}
        }
    }
    let cleaned = text.trim().to_string();
    (cleaned, Value::Array(segments), reply_to)
}

fn normalize_event(body: &Value, fallback: &Connection, session_tag: &str) -> InboundEvent {
    let event_type = body
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let guild = body.get("guild").cloned().unwrap_or(Value::Null);
    let channel = body.get("channel").cloned().unwrap_or(Value::Null);
    let user = body.get("user").cloned().unwrap_or(Value::Null);
    let member = body.get("member").cloned().unwrap_or(Value::Null);
    let guild_id = id_val(guild.get("id").unwrap_or(&Value::Null));
    let mut channel_id = id_val(channel.get("id").unwrap_or(&Value::Null));
    let ch_type = channel.get("type").and_then(Value::as_i64);
    let explicit_private = channel_id.starts_with("private:") || ch_type == Some(1);
    let group_id = if explicit_private {
        None
    } else if channel_id.ends_with("@chatroom") {
        Some(channel_id.clone())
    } else if !guild_id.is_empty() {
        Some(guild_id)
    } else if ch_type == Some(0) {
        Some(channel_id.clone())
    } else {
        None
    };
    if channel_id.is_empty() {
        channel_id = group_id.clone().unwrap_or_default();
    }
    let mut user_id = id_val(
        body.pointer("/satori_qq/actual_user_id")
            .unwrap_or(&Value::Null),
    );
    if user_id.is_empty() {
        user_id = id_val(
            user.get("id")
                .or_else(|| member.pointer("/user/id"))
                .unwrap_or(&Value::Null),
        );
    }
    let mut self_id = id_val(body.pointer("/login/user/id").unwrap_or(&Value::Null));
    if self_id.is_empty() {
        self_id = fallback.self_id.clone();
    }
    let platform = body
        .pointer("/login/platform")
        .and_then(Value::as_str)
        .unwrap_or(&fallback.platform)
        .to_string();
    let login_id = format!("{platform}:{self_id}");
    let mut parsed_reply: Option<String> = None;
    let (topic, message_id, text, segments) = if event_type == "message-created" {
        let message = body.get("message").cloned().unwrap_or(Value::Null);
        let content = message.get("content").and_then(Value::as_str).unwrap_or("");
        let (text, segments, reply) = parse_content(content);
        parsed_reply = reply;
        let mid = id_val(message.get("id").unwrap_or(&Value::Null));
        ("message.created".to_string(), mid, text, segments)
    } else {
        let topic = match event_type {
            "message-deleted" => "message.recalled",
            "guild-member-added" => "notice.group_increase",
            "guild-member-removed" => "notice.group_decrease",
            "guild-member-updated"
                if body.get("_type").and_then(Value::as_str) == Some("satori-qq/mute") =>
            {
                "notice.group_ban"
            }
            "guild-added" => "notice.group_added",
            "guild-removed" => "notice.group_removed",
            "friend-added" => "notice.friend_added",
            "friend-removed" => "notice.friend_removed",
            "guild-request" => "request.group",
            "guild-member-request" => "request.group",
            "friend-request" => "request.friend",
            other => {
                let mapped = other.replace('-', ".");
                return InboundEvent {
                    topic: format!("event.{mapped}"),
                    event_id: format!(
                        "{}:{}:{}",
                        login_id,
                        body.get("sn").and_then(Value::as_i64).unwrap_or(0),
                        event_type
                    ),
                    platform,
                    adapter: fallback.adapter.clone(),
                    login_id,
                    self_id,
                    channel_id,
                    group_id,
                    user_id,
                    message_id: String::new(),
                    text: String::new(),
                    reply_to: None,
                    segments: Value::Null,
                    raw: body.clone(),
                    timestamp: 0,
                    received_at: now_ms(),
                    is_self: false,
                    actor: None,
                    call_chain: vec![],
                    skip_features: Vec::new(),
                };
            }
        };
        let mid = id_val(body.pointer("/message/id").unwrap_or(&Value::Null));
        (topic.to_string(), mid, String::new(), Value::Null)
    };
    let sn = body.get("sn").and_then(Value::as_i64).unwrap_or(0);
    let raw_ts = body.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
    let timestamp = if raw_ts > 1_000_000_000_000 {
        raw_ts / 1000
    } else {
        raw_ts
    };
    let event_id = format!("{login_id}:{sn}:{event_type}:{message_id}:{session_tag}");
    // 号主在 QQ 客户端亲手发的消息（manual_self）user_id 也等于 self_id，但不是机器人代发的：
    // 必须放行给 receive/pipeline（由 self_recalls 等插件自行判断），否则号主手发永远收不到。
    let manual_self = body
        .pointer("/satori_qq/manual_self")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || body
            .pointer("/user/id")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("qq-client:"));
    let is_self = event_type == "message-created" && user_id == self_id && !manual_self;
    InboundEvent {
        topic,
        event_id,
        platform,
        adapter: fallback.adapter.clone(),
        login_id,
        self_id,
        channel_id,
        group_id,
        user_id,
        message_id,
        text,
        reply_to: parsed_reply,
        segments,
        raw: body.clone(),
        timestamp,
        received_at: now_ms(),
        is_self,
        actor: None,
        call_chain: vec![],
        skip_features: Vec::new(),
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
        match connect_once(
            &app,
            &manager,
            &bot,
            &endpoint,
            &mut session_sn,
            &mut session_id,
        )
        .await
        {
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

async fn connect_once(
    app: &Arc<App>,
    manager: &Arc<SatoriManager>,
    bot: &crate::config::BotConfig,
    endpoint: &str,
    session_sn: &mut HashMap<String, i64>,
    session_id: &mut Option<String>,
) -> Result<(), String> {
    let url = events_url(endpoint);
    let stream = tokio::time::timeout(
        Duration::from_secs(10),
        tokio_tungstenite::connect_async(url.as_str()),
    )
    .await
    .map_err(|_| "connect timeout".to_string())?
    .map_err(|e| format!("connect: {e}"))?
    .0;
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
    if out_tx
        .send(json!({"op": OP_IDENTIFY, "body": identify_body}).to_string())
        .await
        .is_err()
    {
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
                let packet: Value =
                    serde_json::from_str(&text).map_err(|e| format!("bad frame: {e}"))?;
                match packet.get("op").and_then(Value::as_i64) {
                    Some(OP_READY) => {
                        ready = packet;
                        break;
                    }
                    Some(OP_PING) => {
                        let _ = out_tx
                            .send(json!({"op": OP_PONG, "body": {}}).to_string())
                            .await;
                    }
                    _ => {}
                }
            }
            Ok(Some(Ok(_))) => {}
        }
    }
    let login = ready
        .pointer("/body/logins/0")
        .cloned()
        .ok_or("READY has no logins")?;
    let self_id = id_val(login.pointer("/user/id").unwrap_or(&Value::Null));
    if self_id.is_empty() {
        return Err("READY login has no user id".into());
    }
    let platform = login
        .get("platform")
        .and_then(Value::as_str)
        .unwrap_or("red")
        .to_string();
    let adapter = login
        .get("adapter")
        .and_then(Value::as_str)
        .unwrap_or("satori")
        .to_string();
    let status = login.get("status").and_then(Value::as_i64).unwrap_or(1);
    let login_id = format!("{platform}:{self_id}");
    let epoch = manager.total_connects.fetch_add(1, Ordering::Relaxed) + 1;
    let profile = profile_from_login(&login);
    let conn = Arc::new(Connection {
        login_id: login_id.clone(),
        platform: platform.clone(),
        adapter: adapter.clone(),
        self_id: self_id.clone(),
        endpoint: endpoint.to_string(),
        token: bot.token.clone(),
        online: AtomicBool::new(status == 1),
        events_live: AtomicBool::new(true),
        connected_at: AtomicU64::new(now_secs() as u64),
        last_pong: AtomicU64::new(now_ms()),
        epoch: AtomicU64::new(epoch),
        profile: RwLock::new(profile),
        tx: Mutex::new(Some(out_tx.clone())),
    });
    manager
        .connections
        .write()
        .unwrap()
        .insert(login_id.clone(), conn.clone());
    app.log_line(&format!(
        "satori {} connected: {} ({}/{})",
        bot.id, login_id, adapter, platform
    ));
    let new_session_id = ready
        .pointer("/body/mock/session_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    let new_session = new_session_id != *session_id;
    if new_session {
        session_sn.clear();
    }
    *session_id = new_session_id.clone();
    let session_tag = new_session_id.unwrap_or_else(|| format!("epoch{epoch}"));
    let outcome = run_session(
        app,
        manager,
        &conn,
        &mut ws_read,
        &out_tx,
        session_sn,
        &session_tag,
    )
    .await;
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

type WsRead = futures_util::stream::SplitStream<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

async fn run_session(
    app: &Arc<App>,
    manager: &Arc<SatoriManager>,
    conn: &Arc<Connection>,
    ws_read: &mut WsRead,
    out_tx: &mpsc::Sender<String>,
    session_sn: &mut HashMap<String, i64>,
    session_tag: &str,
) -> Result<(), String> {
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
                                manager.total_events.fetch_add(1, Ordering::Relaxed);
                                manager.last_event_at.store(now_ms(), Ordering::Relaxed);
                                if let Some(tx) = app.event_tx.lock().unwrap().clone() {
                                    if let Err(error) = tx.try_send(event) {
                                        app.metrics.note_event_dropped("satori_queue_full");
                                        app.log_line(&format!("event queue full; dropped event: {error}"));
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
                                    let next = profile_from_login(login);
                                    if !next.name.is_empty() || !next.avatar.is_empty() {
                                        *conn.profile.write().unwrap_or_else(|e| e.into_inner()) = next;
                                    }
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

#[cfg(test)]
mod resolve_tests {
    use super::*;

    fn conn(
        platform: &str,
        adapter: &str,
        id: &str,
        self_id: &str,
        online: bool,
    ) -> Arc<Connection> {
        Arc::new(Connection {
            login_id: id.to_string(),
            platform: platform.to_string(),
            adapter: adapter.to_string(),
            self_id: self_id.to_string(),
            endpoint: "http://127.0.0.1:1".into(),
            token: String::new(),
            online: AtomicBool::new(online),
            events_live: AtomicBool::new(online),
            connected_at: AtomicU64::new(1),
            last_pong: AtomicU64::new(1),
            epoch: AtomicU64::new(1),
            profile: RwLock::new(ConnectionProfile::default()),
            tx: Mutex::new(None),
        })
    }

    fn manager() -> SatoriManager {
        let m = SatoriManager::new();
        {
            let mut map = m.connections.write().unwrap();
            map.insert("red:1".into(), conn("red", "satori-qq", "red:1", "1", true));
            map.insert(
                "red:2".into(),
                conn("red", "satori-qq2", "red:2", "2", true),
            );
            map.insert(
                "wechat:w1".into(),
                conn("wechat", "satori-wx", "wechat:w1", "w1", false),
            );
        }
        m
    }

    #[test]
    fn retry_unsent_classification_only_for_pre_dispatch_rejections() {
        assert_eq!(
            classify_retry_unsent(503, "{\"code\":\"session_stabilizing\"}", Some(9000)),
            Some(9000)
        );
        assert_eq!(
            classify_retry_unsent(
                503,
                "{\"message\":\"QQ session stabilizing; retry after 9s\"}",
                None
            ),
            Some(9000)
        );
        assert_eq!(classify_retry_unsent(429, "rate_limit", None), Some(3000));
        assert_eq!(
            classify_retry_unsent(503, "{\"code\":\"media_transfer_failed\"}", None),
            Some(2000)
        );
        assert_eq!(
            classify_retry_unsent(503, "gateway exploded", Some(1000)),
            None,
            "unknown 503 stays ambiguous"
        );
        assert_eq!(classify_retry_unsent(400, "send_rejected", None), None);
        assert_eq!(
            classify_retry_unsent(500, "send failed (code=-2): outcome unknown", None),
            None
        );
    }

    #[test]
    fn contract_error_fields_drive_retry_and_ambiguity() {
        assert_eq!(
            classify_retry_unsent(
                503,
                r#"{"contract":"satori-link/v1","code":"login_offline","category":"temporarily_unavailable","retry_class":"safe"}"#,
                None
            ),
            Some(5000),
            "contract safe pre-dispatch rejection is retryable without legacy code guessing"
        );
        assert_eq!(
            classify_retry_unsent(
                429,
                r#"{"category":"rate_limited","retry_class":"safe_after_delay","retry_after_ms":1500}"#,
                None
            ),
            Some(1500),
            "explicit retry_after_ms wins"
        );
        assert_eq!(
            classify_retry_unsent(
                503,
                r#"{"category":"temporarily_unavailable","retry_class":"safe_after_delay","retry_after_ms":1200}"#,
                Some(9000)
            ),
            Some(1200),
            "body retry_after_ms is more precise than the legacy header"
        );
        assert_eq!(
            classify_retry_unsent(
                503,
                r#"{"category":"outcome_unknown","retry_class":"unknown_outcome","diagnostic_ref":"diag://x"}"#,
                Some(5000)
            ),
            None,
            "unknown outcome is never blindly retried"
        );
        assert_eq!(
            classify_retry_unsent(
                503,
                r#"{"category":"platform_error","retry_class":"never","diagnostic_ref":"diag://x"}"#,
                Some(5000)
            ),
            None,
            "platform error with retry_class never is not retried"
        );
        assert!(classify_5xx_ambiguous(
            503,
            r#"{"category":"outcome_unknown","retry_class":"unknown_outcome","diagnostic_ref":"diag://x"}"#
        ));
        assert!(!classify_5xx_ambiguous(
            503,
            r#"{"category":"temporarily_unavailable","retry_class":"safe","message":"login_offline"}"#
        ));
        assert!(!classify_5xx_ambiguous(
            500,
            r#"{"category":"platform_error","retry_class":"never","diagnostic_ref":"diag://x"}"#
        ));
    }

    #[test]
    fn resolve_never_guesses_between_accounts() {
        let m = manager();
        assert_eq!(
            m.resolve_connection("red", "", "").err().unwrap().0,
            "ambiguous_target"
        );
        assert_eq!(
            m.resolve_connection("", "", "").err().unwrap().0,
            "target_platform_required"
        );
        assert_eq!(
            m.resolve_connection("wechat", "", "").err().unwrap().0,
            "not_connected"
        );
        assert_eq!(
            m.resolve_connection("myspace", "", "").err().unwrap().0,
            "not_connected"
        );
        assert_eq!(
            m.resolve_connection("", "", "red:999").err().unwrap().0,
            "not_connected"
        );
        assert_eq!(
            m.resolve_connection("wechat", "", "red:1").err().unwrap().0,
            "bad_params"
        );
        assert_eq!(
            m.resolve_connection("red", "satori-wx", "red:1")
                .err()
                .unwrap()
                .0,
            "bad_params"
        );
    }

    #[test]
    fn resolve_accepts_explicit_unique_bindings() {
        let m = manager();
        assert_eq!(
            m.resolve_connection("red", "satori-qq", "")
                .unwrap()
                .login_id,
            "red:1"
        );
        assert_eq!(
            m.resolve_connection("", "", "red:2").unwrap().login_id,
            "red:2"
        );
        assert_eq!(
            m.resolve_connection("red", "", "red:1").unwrap().self_id,
            "1"
        );
    }

    #[test]
    fn snapshot_keeps_live_session_online_when_platform_status_is_stale() {
        // 真实 QQ 适配器在后台驻留时可能 READY/status 报 0，但事件流仍然活着；
        // 控制台据此显示“在线”，不能被过期的 login.status 误判成离线。
        let m = SatoriManager::new();
        let c = conn("red", "satori-qq", "red:9", "9", false);
        c.events_live.store(true, Ordering::Relaxed);
        m.connections.write().unwrap().insert("red:9".into(), c);
        let snap = m.snapshot();
        let item = &snap["connections"][0];
        assert_eq!(item["online"], true);
        assert_eq!(item["connected"], true);
        assert_eq!(item["events_live"], true);
    }
}

#[cfg(test)]
mod content_tests {
    use super::*;

    #[test]
    fn parse_content_unescapes_real_miniapp_card_data() {
        // 生产实际收到的形状：属性值里 &quot; 与换行并存，再由下游 serde_json 解析。
        let content = "<satori-qq:json data=\"{\n  &quot;app&quot; : &quot;com.tencent.miniapp_01&quot;,\n  &quot;meta&quot; : {\n    &quot;detail_1&quot; : {\n      &quot;preview&quot; : &quot;https:\\/\\/qq.ugcimg.cn\\/v1\\/preview.jpg&quot;,\n      &quot;title&quot; : &quot;哔哩哔哩&quot;,\n      &quot;qqdocurl&quot; : &quot;https:\\/\\/b23.tv\\/5auXAAj?share_medium=android&amp;share_source=qq&amp;bbid=ABC&quot;\n    }\n  }\n}\"/>";
        let (text, segments, reply) = parse_content(content);
        assert!(text.is_empty(), "text={text}");
        assert!(reply.is_none());
        let seg = &segments.as_array().expect("segments")[0];
        assert_eq!(seg.get("type").and_then(Value::as_str), Some("json"));
        let payload = seg
            .pointer("/data/data")
            .and_then(Value::as_str)
            .expect("raw payload");
        assert!(
            !payload.contains("&quot;"),
            "payload still escaped: {payload}"
        );
        let value: Value = serde_json::from_str(payload).expect("valid json after unescape");
        assert_eq!(
            value
                .pointer("/meta/detail_1/qqdocurl")
                .and_then(Value::as_str),
            Some("https://b23.tv/5auXAAj?share_medium=android&share_source=qq&bbid=ABC")
        );
    }

    #[test]
    fn parse_content_keeps_forward_descriptor_fields() {
        let content = "<message forward id=\"res-1\" content=\"&lt;msg&gt;x&lt;/msg&gt;\" element_type=\"16\"/>";
        let (_, segments, _) = parse_content(content);
        let seg = &segments.as_array().expect("segments")[0];
        assert_eq!(seg.get("type").and_then(Value::as_str), Some("forward"));
        assert_eq!(
            seg.pointer("/data/id").and_then(Value::as_str),
            Some("res-1")
        );
        assert_eq!(
            seg.pointer("/data/content").and_then(Value::as_str),
            Some("<msg>x</msg>")
        );
        assert_eq!(
            seg.pointer("/data/element_type").and_then(Value::as_str),
            Some("16")
        );
    }

    #[test]
    fn parse_content_normalizes_segment_types_and_snake_case_attrs() {
        let content = "<satori-qq:mface emoji-id=\"2d2be8c4\" emoji-package-id=\"248204\" key=\"fefb\" summary=\"[跳舞]\"/><emoji id=\"14\"/><img src=\"https://x/a.gif\" sub-type=\"1\" summary=\"[动画表情]\" file-size=\"1234\"/><at id=\"all\"/>";
        let (_, segments, _) = parse_content(content);
        let arr = segments.as_array().expect("segments");
        assert_eq!(arr.len(), 4, "{segments}");
        assert_eq!(arr[0].get("type").and_then(Value::as_str), Some("mface"));
        assert_eq!(
            arr[0].pointer("/data/emoji_id").and_then(Value::as_str),
            Some("2d2be8c4")
        );
        assert_eq!(
            arr[0]
                .pointer("/data/emoji_package_id")
                .and_then(Value::as_str),
            Some("248204")
        );
        assert_eq!(
            arr[0].pointer("/data/key").and_then(Value::as_str),
            Some("fefb")
        );
        assert_eq!(arr[1].get("type").and_then(Value::as_str), Some("face"));
        assert_eq!(
            arr[1].pointer("/data/id").and_then(Value::as_str),
            Some("14")
        );
        assert_eq!(arr[2].get("type").and_then(Value::as_str), Some("image"));
        assert_eq!(
            arr[2].pointer("/data/src").and_then(Value::as_str),
            Some("https://x/a.gif")
        );
        assert_eq!(
            arr[2].pointer("/data/sub_type").and_then(Value::as_i64),
            Some(1)
        );
        assert_eq!(
            arr[2].pointer("/data/summary").and_then(Value::as_str),
            Some("[动画表情]")
        );
        assert_eq!(
            arr[2].pointer("/data/file_size").and_then(Value::as_i64),
            Some(1234)
        );
        assert_eq!(
            arr[3].pointer("/data/type").and_then(Value::as_str),
            Some("all")
        );
    }
}
