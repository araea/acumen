//! Satori 适配器连接中心。
//!
//! - 每条 bot 连接任务独占连接状态，通过 watch channel 发布快照，HTTP 发送只读取快照；
//! - READY 声明账号身份、平台描述、能力与会话纪元，事件必须属于连接已知登录；
//! - 发送请求带幂等键，错误统一分类为 AdapterError，结果不明不盲目重发。
#![allow(clippy::result_large_err, clippy::too_many_arguments, dead_code)]

use crate::content::{escape_plain_text, parse_content};
use crate::event::{InboundEvent, normalize_event};
use crate::http;
use acumen_contract::error::{classify_http_error, parse_retry_after_ms};
use acumen_contract::identity::{AccountIdentity, SessionStamp, canonical_login_id};
use acumen_contract::platform::{PlatformCatalog, PlatformProfile};
use acumen_contract::{AdapterError, Capability, MediaRef, RetryClass, SendReceipt, SessionEpoch};
use futures_util::{SinkExt, StreamExt};
use reqwest::RequestBuilder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

const OP_EVENT: i64 = 0;
const OP_PING: i64 = 1;
const OP_PONG: i64 = 2;
const OP_IDENTIFY: i64 = 3;
const OP_READY: i64 = 4;

pub trait EventSink: Send + Sync + 'static {
    /// 非阻塞提交；返回 false 表示被拒绝/队列满，由适配器计入丢弃。
    fn submit(&self, event: InboundEvent) -> bool;
}

impl<F> EventSink for F
where
    F: Fn(InboundEvent) -> bool + Send + Sync + 'static,
{
    fn submit(&self, event: InboundEvent) -> bool {
        self(event)
    }
}

#[derive(Debug, Clone)]
pub struct AdapterConfig {
    pub id: String,
    pub endpoint: String,
    pub token: String,
}

#[derive(Debug, Clone, Default)]
pub struct ConnectionProfile {
    pub name: String,
    pub nick: String,
    pub avatar: String,
}

#[derive(Debug, Clone)]
pub struct ConnectionSnapshot {
    pub connection_id: u64,
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub self_id: String,
    pub endpoint: String,
    pub token: String,
    pub online: bool,
    pub events_live: bool,
    pub connected_at: u64,
    pub last_pong: u64,
    pub session_id: String,
    pub session_epoch: u32,
    pub profile: ConnectionProfile,
    pub platform_profile: Option<PlatformProfile>,
    pub capability: Option<Capability>,
    pub capabilities_stale: bool,
}

impl ConnectionSnapshot {
    pub fn available(&self) -> bool {
        self.online || self.events_live
    }
    pub fn identity(&self) -> AccountIdentity {
        AccountIdentity {
            login_id: self.login_id.clone(),
            platform: self.platform.clone(),
            adapter: self.adapter.clone(),
            self_id: self.self_id.clone(),
            session: SessionEpoch {
                id: self.session_id.clone(),
                epoch: self.session_epoch,
            },
        }
    }
    pub fn stamp(&self) -> SessionStamp {
        SessionStamp::new(self.session_id.clone(), self.session_epoch, 0)
    }
    pub fn to_json(&self) -> Value {
        let connected = self.events_live || self.online;
        let capability = self.capability.as_ref().map(|c| {
            let mut value = serde_json::to_value(c).unwrap_or(Value::Null);
            if let Some(obj) = value.as_object_mut() {
                obj.insert("stale".into(), json!(self.capabilities_stale));
                obj.insert("summary".into(), json!(c.summary()));
            }
            value
        });
        json!({
            "connection_id": self.connection_id,
            "login_id": self.login_id, "platform": self.platform, "adapter": self.adapter,
            "self_id": self.self_id, "online": connected, "events_live": self.events_live,
            "connected": connected, "connected_at": self.connected_at,
            "epoch": self.session_epoch, "session_id": self.session_id,
            "session_epoch": self.session_epoch, "endpoint": self.endpoint,
            "name": self.profile.name, "nick": self.profile.nick, "avatar": self.profile.avatar,
            "platform_profile": self.platform_profile,
            "capabilities": capability,
            "capabilities_stale": self.capabilities_stale,
        })
    }
}

#[derive(Clone)]
pub struct ConnectionHandle {
    rx: watch::Receiver<ConnectionSnapshot>,
}

impl ConnectionHandle {
    pub fn snapshot(&self) -> ConnectionSnapshot {
        self.rx.borrow().clone()
    }
}

struct SessionLogin {
    identity: AccountIdentity,
    profile: ConnectionProfile,
    platform_profile: PlatformProfile,
    snapshot_tx: watch::Sender<ConnectionSnapshot>,
}

pub struct MessageCreate<'a> {
    pub login_id: &'a str,
    pub channel_id: &'a str,
    pub group_id: Option<&'a str>,
    pub user_id: Option<&'a str>,
    pub text: &'a str,
    pub reply_to: Option<&'a str>,
    pub include_plain: bool,
    pub idempotency_key: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedAdapterState {
    #[serde(default)]
    profiles: Vec<PlatformProfile>,
    #[serde(default)]
    capabilities: HashMap<String, Capability>,
}

pub struct AdapterHub {
    http: reqwest::Client,
    connections: RwLock<HashMap<String, ConnectionHandle>>,
    catalog: RwLock<PlatformCatalog>,
    capability_cache: RwLock<HashMap<String, Capability>>,
    state_dir: RwLock<Option<PathBuf>>,
    pub total_connects: AtomicU64,
    pub total_events: AtomicU64,
    pub last_event_at: AtomicU64,
    dropped_events: AtomicU64,
    rejected_identity_events: AtomicU64,
    capability_updates: AtomicU64,
    next_connection_id: AtomicU64,
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    started: AtomicBool,
    log: Arc<dyn Fn(String) + Send + Sync>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn id_val(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// 把登录资料里的非空字段合并进连接快照：后到的登录事件只补全变化的部分，
/// 不会因为某次事件缺了头像或昵称而把已有资料清空。
fn merge_login_profile(snap: &mut ConnectionSnapshot, next: &ConnectionProfile) {
    if !next.name.is_empty() {
        snap.profile.name = next.name.clone();
    }
    if !next.nick.is_empty() {
        snap.profile.nick = next.nick.clone();
    }
    if !next.avatar.is_empty() {
        snap.profile.avatar = next.avatar.clone();
    }
}

/// 处理 login-added / login-updated / login-removed 事件对连接快照的更新。
fn apply_login_event_snapshot(
    snap: &mut ConnectionSnapshot,
    event_type: &str,
    login: &Value,
    fallback_profile: &PlatformProfile,
) {
    if event_type == "login-removed" {
        snap.online = false;
        return;
    }
    if login.is_null() {
        return;
    }
    if let Some(pp) = PlatformProfile::from_login(login) {
        snap.platform_profile = Some(pp);
    }
    let next = profile_from_login(login, Some(fallback_profile));
    merge_login_profile(snap, &next);
    snap.online = login_status_online(login);
}

fn profile_from_login(
    login: &Value,
    platform_profile: Option<&PlatformProfile>,
) -> ConnectionProfile {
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
    let known = [
        "avatar",
        "avatar_url",
        "avatarUrl",
        "headimg",
        "headimgurl",
        "icon",
    ]
    .iter()
    .find_map(|key| {
        let v = text(key);
        (!v.is_empty()).then_some(v)
    })
    .unwrap_or_default();
    let self_id = id_val(user.get("id").unwrap_or(&Value::Null));
    let avatar = platform_profile
        .and_then(|p| p.avatar_url(&self_id, Some(&known)))
        .unwrap_or(known);
    ConnectionProfile { name, nick, avatar }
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

/// Parse, normalize, validate and hash an adapter capability payload once at connect/reconnect.
pub fn normalize_capability(raw: &Value, profile: Option<&Value>) -> Option<Capability> {
    let raw = raw.get("result").unwrap_or(raw);
    let src = raw.as_object()?;
    let mut clean = serde_json::Map::new();
    let pick_list = |keys: &[&str]| -> Option<Value> {
        for key in keys {
            if let Some(v) = src.get(*key) {
                return Some(v.clone());
            }
        }
        None
    };
    if let Some(v) = pick_list(&["methods", "standard_methods"]) {
        clean.insert("methods".into(), v);
    }
    if let Some(v) = pick_list(&["events", "event_types"]) {
        clean.insert("events".into(), v);
    }
    if let Some(v) = pick_list(&["elements", "message_elements"]) {
        clean.insert("elements".into(), v);
    }
    if let Some(v) = pick_list(&["actions"]) {
        clean.insert("actions".into(), v);
    } else {
        clean.insert("actions".into(), json!([]));
    }
    if let Some(v) = pick_list(&["unsupported"]) {
        clean.insert("unsupported".into(), v);
    } else {
        clean.insert("unsupported".into(), json!([]));
    }
    let mut limits = serde_json::Map::new();
    if let Some(old) = src.get("limits").and_then(Value::as_object) {
        for key in [
            "upload_bytes",
            "media_max_bytes",
            "inline_media_bytes",
            "inline_image_bytes",
            "message_elements",
            "messages_per_request",
            "images_per_message",
            "send_timeout_ms",
            "media_ttl_ms",
            "media_received_ttl_ms",
            "media_streaming",
            "media_range",
            "replay_events",
            "heartbeat_ms",
        ] {
            if let Some(v) = old.get(key) {
                limits.insert(key.to_string(), v.clone());
            }
        }
    }
    let upload = limits
        .get("upload_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(1_048_576);
    limits
        .entry("media_max_bytes".to_string())
        .or_insert_with(|| json!(upload));
    limits
        .entry("media_ttl_ms".to_string())
        .or_insert_with(|| json!(300_000u64));
    limits
        .entry("media_received_ttl_ms".to_string())
        .or_insert_with(|| json!(604_800_000u64));
    limits
        .entry("media_streaming".to_string())
        .or_insert_with(|| json!(true));
    limits
        .entry("media_range".to_string())
        .or_insert_with(|| json!(true));
    limits
        .entry("replay_events".to_string())
        .or_insert_with(|| json!(4096u64));
    limits
        .entry("heartbeat_ms".to_string())
        .or_insert_with(|| json!(20_000u64));
    clean.insert("limits".into(), Value::Object(limits));
    if let Some(v) = src.get("platform_profile") {
        clean.insert("platform_profile".into(), v.clone());
    } else if let Some(p) = profile {
        clean.insert("platform_profile".into(), p.clone());
    }
    if let Some(v) = src.get("platform_extension") {
        clean.insert("platform_extension".into(), v.clone());
    }
    if let Some(v) = src.get("updated_at_ms").filter(|v| v.is_u64()) {
        clean.insert("updated_at_ms".into(), v.clone());
    }
    if let Some(v) = src.get("version").filter(|v| v.is_u64()) {
        clean.insert("version".into(), v.clone());
    }
    if let Some(v) = src.get("digest").filter(|v| v.is_string()) {
        clean.insert("digest".into(), v.clone());
    }
    let mut cap: Capability = serde_json::from_value(Value::Object(clean.clone())).ok()?;
    if cap.validate().is_err() {
        return None;
    }
    let digest = acumen_contract::capability_digest_value(&Value::Object(clean));
    if let Some(given) = &cap.digest {
        if given.len() == 64 && !given.eq_ignore_ascii_case(&digest) {
            cap.digest = Some(digest);
        }
    } else {
        cap.digest = Some(digest);
    }
    if cap.version.unwrap_or(0) == 0 {
        cap.version = Some(1);
    }
    if cap.updated_at_ms.unwrap_or(0) == 0 {
        cap.updated_at_ms = Some(now_ms());
    }
    Some(cap)
}

fn capability_from_ready(body: &Value, rb: &Value, login: &Value) -> Option<Value> {
    login
        .get("capabilities")
        .cloned()
        .or_else(|| rb.get("capabilities").cloned())
        .or_else(|| body.get("capabilities").cloned())
        .or_else(|| body.pointer("/payload/capabilities").cloned())
}

fn parse_upload_media(
    value: &Value,
    snapshot: &ConnectionSnapshot,
    name: &str,
    mime: &str,
    size: u64,
) -> Result<MediaRef, AdapterError> {
    let root = value
        .get("result")
        .or_else(|| value.get("data"))
        .unwrap_or(value);
    let root = if let Some(arr) = root.as_array() {
        arr.first().cloned().unwrap_or(Value::Null)
    } else {
        root.clone()
    };
    let mut uri = String::new();
    let mut media_value: Option<Value> = None;
    if let Some(obj) = root.as_object() {
        if let Some(v) = obj.get("file__media").or_else(|| obj.get("media")) {
            media_value = Some(v.clone());
        }
        if uri.is_empty() {
            for key in ["file", "url"] {
                if let Some(s) = obj.get(key).and_then(Value::as_str)
                    && !s.is_empty()
                {
                    uri = s.to_string();
                    break;
                }
            }
        }
        if let Some(files) = obj.get("files").and_then(Value::as_object)
            && let Some(entry) = files.get("file").or_else(|| files.values().next())
        {
            if let Some(s) = entry
                .get("url")
                .or_else(|| entry.get("file"))
                .and_then(Value::as_str)
                && uri.is_empty()
            {
                uri = s.to_string();
            }
            if media_value.is_none() {
                media_value = entry.get("media").cloned();
            }
        }
        if uri.is_empty() {
            for v in obj.values() {
                if let Some(s) = v.as_str()
                    && s.starts_with("internal:")
                {
                    uri = s.to_string();
                    break;
                }
            }
        }
    }
    if uri.is_empty() {
        return Err(AdapterError::unknown(
            "upload.create response has no file resource",
        ));
    }
    let caps = snapshot.capability.as_ref();
    let ttl_ms = caps
        .map(|c| c.limits.effective_media_ttl_ms())
        .unwrap_or(300_000);
    let max_bytes = caps.map(|c| c.limits.effective_media_max_bytes());
    let mut parsed: Option<MediaRef> = media_value.and_then(|mut m| {
        if let Some(obj) = m.as_object_mut() {
            if !obj.contains_key("filename")
                && let Some(old) = obj.remove("name")
            {
                obj.insert("filename".into(), old);
            }
            obj.entry("streaming".to_string())
                .or_insert_with(|| json!(true));
            obj.entry("range".to_string())
                .or_insert_with(|| json!(true));
        }
        serde_json::from_value::<MediaRef>(m).ok()
    });
    if parsed.is_none() {
        parsed = Some(MediaRef {
            uri: uri.clone(),
            owner_login: snapshot.login_id.clone(),
            mime: mime.to_string(),
            filename: name.to_string(),
            size_bytes: size,
            sha256: None,
            max_bytes,
            streaming: true,
            range: true,
            ttl_ms: Some(ttl_ms),
            expires_at_ms: Some(now_ms().saturating_add(ttl_ms)),
        });
    }
    let mut media = parsed.ok_or_else(|| AdapterError::unknown("invalid upload media ref"))?;
    if media.uri.is_empty() {
        media.uri = uri;
    }
    if media.owner_login.is_empty() {
        media.owner_login = snapshot.login_id.clone();
    }
    if media.owner_login != snapshot.login_id {
        return Err(AdapterError::new(
            acumen_contract::ErrorCategory::InvalidTarget,
            "media_owner_mismatch",
            format!(
                "upload belongs to {}, expected {}",
                media.owner_login, snapshot.login_id
            ),
        ));
    }
    if media.mime.is_empty() {
        media.mime = mime.to_string();
    }
    if media.filename.is_empty() {
        media.filename = name.to_string();
    }
    if media.size_bytes == 0 {
        media.size_bytes = size;
    }
    if media.size_bytes != size {
        return Err(AdapterError::platform(
            format!(
                "upload size mismatch: adapter reported {}, local file {}",
                media.size_bytes, size
            ),
            "diag://acumen/upload-size",
        ));
    }
    if media.max_bytes.is_none() {
        media.max_bytes = max_bytes;
    }
    if media.ttl_ms.is_none() {
        media.ttl_ms = Some(ttl_ms);
    }
    if media.expires_at_ms.is_none() {
        media.expires_at_ms = Some(now_ms().saturating_add(media.ttl_ms.unwrap_or(ttl_ms)));
    }
    media.validate().map_err(|e| {
        AdapterError::new(
            acumen_contract::ErrorCategory::PlatformError,
            "invalid_media_ref",
            e,
        )
    })?;
    Ok(media)
}

fn login_status_online(login: &Value) -> bool {
    match login.get("status") {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) == 1,
        Some(Value::String(s)) => matches!(s.as_str(), "online" | "1"),
        _ => true,
    }
}

fn ready_body(packet_body: &Value) -> &Value {
    if packet_body.get("logins").is_some() {
        packet_body
    } else if packet_body
        .get("payload")
        .and_then(|p| p.get("logins"))
        .is_some()
    {
        packet_body.get("payload").unwrap_or(packet_body)
    } else {
        packet_body
    }
}

impl AdapterHub {
    pub fn new(log: Arc<dyn Fn(String) + Send + Sync>) -> Arc<Self> {
        let http = http::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Arc::new(Self {
            http,
            connections: RwLock::new(HashMap::new()),
            catalog: RwLock::new(PlatformCatalog::new()),
            capability_cache: RwLock::new(HashMap::new()),
            state_dir: RwLock::new(None),
            total_connects: AtomicU64::new(0),
            total_events: AtomicU64::new(0),
            last_event_at: AtomicU64::new(0),
            dropped_events: AtomicU64::new(0),
            rejected_identity_events: AtomicU64::new(0),
            capability_updates: AtomicU64::new(0),
            next_connection_id: AtomicU64::new(1),
            tasks: Mutex::new(Vec::new()),
            started: AtomicBool::new(false),
            log,
        })
    }

    fn log(&self, message: impl AsRef<str>) {
        (self.log)(message.as_ref().to_string());
    }

    /// 持久化平台资料与能力快照目录；启动/重连时从适配器刷新，离线时仍可读取最后快照。
    pub fn configure_state(&self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        *self.state_dir.write().unwrap_or_else(|e| e.into_inner()) = Some(dir.to_path_buf());
        let path = dir.join("adapter-state.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let Ok(state) = serde_json::from_str::<PersistedAdapterState>(&text) else {
            return;
        };
        {
            let mut catalog = self.catalog.write().unwrap_or_else(|e| e.into_inner());
            for profile in state.profiles {
                catalog.register(profile);
            }
        }
        {
            let mut cache = self
                .capability_cache
                .write()
                .unwrap_or_else(|e| e.into_inner());
            for (login, cap) in state.capabilities {
                cache.insert(login, cap);
            }
        }
        self.log("adapter state cache loaded from state/adapter-state.json");
    }

    fn persist_state(&self) {
        let dir = self
            .state_dir
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(dir) = dir else {
            return;
        };
        let state = PersistedAdapterState {
            profiles: self
                .catalog
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .profiles(),
            capabilities: self
                .capability_cache
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        };
        let Ok(raw) = serde_json::to_vec_pretty(&state) else {
            return;
        };
        let tmp = dir.join(format!("adapter-state.json.tmp-{}", std::process::id()));
        let path = dir.join("adapter-state.json");
        if std::fs::write(&tmp, raw).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }

    pub fn catalog(&self) -> PlatformCatalog {
        self.catalog
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn register_profile(&self, profile: PlatformProfile) {
        {
            let mut catalog = self.catalog.write().unwrap_or_else(|e| e.into_inner());
            catalog.register(profile);
        }
        self.persist_state();
    }

    pub fn store_capability(&self, login_id: &str, capability: Capability) {
        {
            let mut cache = self
                .capability_cache
                .write()
                .unwrap_or_else(|e| e.into_inner());
            cache.insert(login_id.to_string(), capability);
        }
        self.capability_updates.fetch_add(1, Ordering::Relaxed);
        self.persist_state();
    }

    pub fn cached_capability(&self, login_id: &str) -> Option<Capability> {
        if let Some(snap) = self.lookup_connection(login_id)
            && let Some(cap) = snap.capability
        {
            return Some(cap);
        }
        self.capability_cache
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(login_id)
            .cloned()
    }

    pub fn capabilities_for_platform(&self, platform: &str) -> Option<Capability> {
        let want = self
            .catalog
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .canonical_or_lower(platform);
        if let Some(conn) = self
            .connections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(ConnectionHandle::snapshot)
            .find(|c| c.platform == want)
            && conn.capability.is_some()
        {
            return conn.capability;
        }
        let cache = self
            .capability_cache
            .read()
            .unwrap_or_else(|e| e.into_inner());
        cache
            .iter()
            .find(|(login, _)| login.split_once(':').map(|(p, _)| p) == Some(want.as_str()))
            .map(|(_, cap)| cap.clone())
    }

    pub fn property(&self, login_id: &str, key: &str) -> Option<Value> {
        let snap = self.lookup_connection(login_id)?;
        let cap = snap.capability?;
        match key {
            "digest" => cap.digest.map(Value::String),
            "version" => cap.version.map(|v| json!(v)),
            "updated_at_ms" => cap.updated_at_ms.map(|v| json!(v)),
            "limits" => serde_json::to_value(cap.limits).ok(),
            "methods" => serde_json::to_value(cap.methods).ok(),
            "events" => serde_json::to_value(cap.events).ok(),
            "elements" => serde_json::to_value(cap.elements).ok(),
            "actions" => serde_json::to_value(cap.actions).ok(),
            "unsupported" => serde_json::to_value(cap.unsupported).ok(),
            "platform_profile" => snap
                .platform_profile
                .and_then(|p| serde_json::to_value(p).ok()),
            "platform_extension" => cap.platform_extension,
            _ => None,
        }
    }

    async fn fetch_capability(
        &self,
        endpoint: &str,
        token: &str,
        platform: &str,
        self_id: &str,
        profile: Option<&Value>,
    ) -> Option<Capability> {
        let url = format!(
            "{}/v1/internal/capabilities",
            endpoint.trim_end_matches('/')
        );
        let mut req = self
            .http
            .post(url)
            .header("Satori-Platform", platform)
            .header("Satori-User-ID", self_id)
            .json(&json!({}))
            .timeout(Duration::from_secs(5));
        if !token.trim().is_empty() {
            req = req.bearer_auth(token);
        }
        let response = tokio::time::timeout(Duration::from_secs(5), req.send())
            .await
            .ok()?
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        let value: Value = serde_json::from_str(&response.text().await.ok()?).ok()?;
        normalize_capability(&value, profile)
    }

    pub fn start(self: &Arc<Self>, configs: Vec<AdapterConfig>, sink: Arc<dyn EventSink>) {
        if self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        self.spawn_bots(configs, sink);
    }

    pub fn restart(self: &Arc<Self>, configs: Vec<AdapterConfig>, sink: Arc<dyn EventSink>) {
        let tasks: Vec<_> = self
            .tasks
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
        self.log("satori connections restarting");
        self.spawn_bots(configs, sink);
    }

    fn spawn_bots(self: &Arc<Self>, configs: Vec<AdapterConfig>, sink: Arc<dyn EventSink>) {
        let mut tasks = self.tasks.lock().unwrap_or_else(|e| e.into_inner());
        for cfg in configs {
            let endpoint = cfg.endpoint.trim().trim_end_matches('/').to_string();
            if endpoint.is_empty() {
                self.log(format!("bot {} skipped: empty endpoint", cfg.id));
                continue;
            }
            let cfg = AdapterConfig { endpoint, ..cfg };
            let manager = self.clone();
            let sink = sink.clone();
            let id = cfg.id.clone();
            let handle = tokio::spawn(async move {
                run_bot(manager, cfg, sink).await;
            });
            tasks.push(handle);
            self.log(format!("bot {id} connection task started"));
        }
    }

    pub fn snapshot(&self) -> Value {
        let mut connections: Vec<ConnectionSnapshot> = self
            .connections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(ConnectionHandle::snapshot)
            .collect();
        connections.sort_by(|a, b| a.login_id.cmp(&b.login_id));
        let items: Vec<Value> = connections
            .iter()
            .map(ConnectionSnapshot::to_json)
            .collect();
        json!({
            "connections": items,
            "total_connects": self.total_connects.load(Ordering::Relaxed),
            "total_events": self.total_events.load(Ordering::Relaxed),
            "last_event_at": self.last_event_at.load(Ordering::Relaxed),
            "dropped_events": self.dropped_events.load(Ordering::Relaxed),
            "rejected_identity_events": self.rejected_identity_events.load(Ordering::Relaxed),
            "capability_updates": self.capability_updates.load(Ordering::Relaxed),
        })
    }

    pub fn connections(&self) -> Vec<ConnectionSnapshot> {
        let mut connections: Vec<ConnectionSnapshot> = self
            .connections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(ConnectionHandle::snapshot)
            .collect();
        connections.sort_by(|a, b| a.login_id.cmp(&b.login_id));
        connections
    }

    pub fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    pub fn lookup_handle(&self, login_id: &str) -> Option<ConnectionHandle> {
        self.connections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(login_id)
            .cloned()
    }

    pub fn lookup_connection(&self, login_id: &str) -> Option<ConnectionSnapshot> {
        self.lookup_handle(login_id).map(|h| h.snapshot())
    }

    /// 显式绑定发送账号：只按 login_id 或 platform(+adapter) 解析，不在多个账号/平台间猜测。
    pub fn resolve_connection(
        &self,
        platform: &str,
        adapter: &str,
        login_id: &str,
    ) -> Result<ConnectionSnapshot, (&'static str, String)> {
        let map = self.connections.read().unwrap_or_else(|e| e.into_inner());
        if !login_id.is_empty() {
            let snap = map.get(login_id).cloned().map(|h| h.snapshot()).ok_or((
                "not_connected",
                format!("login {login_id} is not connected"),
            ))?;
            if !platform.is_empty() && snap.platform != platform {
                return Err((
                    "bad_params",
                    format!(
                        "login {login_id} belongs to platform {}, not {platform}",
                        snap.platform
                    ),
                ));
            }
            if !adapter.is_empty() && snap.adapter != adapter {
                return Err((
                    "bad_params",
                    format!(
                        "login {login_id} uses adapter {}, not {adapter}",
                        snap.adapter
                    ),
                ));
            }
            if !snap.available() {
                return Err(("not_connected", format!("login {login_id} is offline")));
            }
            return Ok(snap);
        }
        if platform.is_empty() {
            return Err((
                "target_platform_required",
                "explicit platform or login_id required".into(),
            ));
        }
        let mut live: Vec<ConnectionSnapshot> = map
            .values()
            .map(ConnectionHandle::snapshot)
            .filter(|c| {
                c.platform == platform
                    && (adapter.is_empty() || c.adapter == adapter)
                    && c.available()
            })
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

    fn snapshot_for(&self, login_id: &str) -> Result<ConnectionSnapshot, AdapterError> {
        self.lookup_connection(login_id).ok_or_else(|| {
            AdapterError::new(
                acumen_contract::ErrorCategory::TemporarilyUnavailable,
                "not_connected",
                format!("no live connection for login {login_id}"),
            )
        })
    }

    fn post_request(&self, snap: &ConnectionSnapshot, method: &str) -> RequestBuilder {
        let url = format!("{}/v1/{}", snap.endpoint.trim_end_matches('/'), method);
        let mut req = self
            .http
            .post(url)
            .header("Satori-Platform", &snap.platform)
            .header("Satori-User-ID", &snap.self_id);
        if !snap.token.is_empty() {
            req = req.bearer_auth(&snap.token);
        }
        req
    }

    pub async fn call_api(
        &self,
        login_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, AdapterError> {
        self.call_api_timeout(login_id, method, params, 20).await
    }

    pub async fn call_api_timeout(
        &self,
        login_id: &str,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> Result<Value, AdapterError> {
        let snapshot = self.snapshot_for(login_id)?;
        let timeout_secs = timeout_secs.clamp(1, 300);
        let req = self
            .post_request(&snapshot, method)
            .json(&params)
            .timeout(Duration::from_secs(timeout_secs + 2));
        let response = tokio::time::timeout(Duration::from_secs(timeout_secs), req.send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let ambiguous = !e.is_connect();
                let mut err = if ambiguous {
                    AdapterError::unknown(format!("{method} failed: {e}"))
                } else {
                    AdapterError::new(
                        acumen_contract::ErrorCategory::TemporarilyUnavailable,
                        "connect_failed",
                        format!("{method} failed: {e}"),
                    )
                };
                err.message = format!("{method} failed: {e}");
                return Err(err);
            }
            Err(_) => {
                let mut err = AdapterError::unknown(format!("{method} timeout"));
                err.message = format!("{method} timeout");
                return Err(err);
            }
        };
        let status = response.status();
        let header_retry = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after_ms);
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let mut err = classify_http_error(status.as_u16(), &body, header_retry);
            err.message = format!(
                "{method} HTTP {}: {}",
                status.as_u16(),
                body.chars().take(200).collect::<String>()
            );
            return Err(err);
        }
        if body.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&body).unwrap_or(Value::Null))
    }

    pub async fn list_messages_page(
        &self,
        login_id: &str,
        channel_id: &str,
        limit: u32,
        next: Option<&str>,
        timeout_secs: u64,
    ) -> Result<(Vec<Value>, Option<String>), AdapterError> {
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
        } else if let Some(array) = value.pointer("/payload/items").and_then(Value::as_array) {
            array.clone()
        } else {
            vec![]
        };
        let next_cursor = value
            .get("next")
            .or_else(|| value.pointer("/payload/next_cursor"))
            .map(id_val)
            .filter(|s| !s.is_empty() && s != "0");
        Ok((items, next_cursor))
    }

    pub async fn get_message(
        &self,
        login_id: &str,
        channel_id: &str,
        message_id: &str,
    ) -> Result<Option<Value>, AdapterError> {
        if message_id.trim().is_empty() {
            return Ok(None);
        }
        let value = match self
            .call_api_timeout(
                login_id,
                "message.get",
                json!({"channel_id": channel_id, "message_id": message_id}),
                10,
            )
            .await
        {
            Ok(v) => v,
            Err(e)
                if e.message.contains("HTTP 404")
                    || (e.message.contains("HTTP 400") && e.message.contains("not found")) =>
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

    fn upload_capability_check(
        &self,
        snapshot: &ConnectionSnapshot,
        size: u64,
    ) -> Result<(), AdapterError> {
        if let Some(cap) = &snapshot.capability {
            if !cap.supports_method("upload.create") {
                return Err(AdapterError::new(
                    acumen_contract::ErrorCategory::Unsupported,
                    "upload_unsupported",
                    format!(
                        "adapter {} does not advertise upload.create",
                        snapshot.adapter
                    ),
                ));
            }
            let max = cap.limits.effective_media_max_bytes();
            if size > max {
                return Err(AdapterError::new(
                    acumen_contract::ErrorCategory::InvalidTarget,
                    "payload_too_large",
                    format!("upload size {size} exceeds adapter limit {max}"),
                ));
            }
        }
        Ok(())
    }

    async fn upload_request(
        &self,
        snapshot: &ConnectionSnapshot,
        name: &str,
        mime: &str,
        size: u64,
        body: reqwest::Body,
    ) -> Result<MediaRef, AdapterError> {
        self.upload_capability_check(snapshot, size)?;
        let part = reqwest::multipart::Part::stream_with_length(body, size)
            .file_name(name.to_string())
            .mime_str(mime)
            .map_err(|e| {
                AdapterError::new(
                    acumen_contract::ErrorCategory::InvalidTarget,
                    "bad_mime",
                    format!("bad mime: {e}"),
                )
            })?;
        let form = reqwest::multipart::Form::new().part("file", part);
        let upload_secs = std::env::var("ACUMEN_UPLOAD_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(|v| v.clamp(30, 1200))
            .unwrap_or(300);
        let upload_req = self
            .post_request(snapshot, "upload.create")
            .header("X-Satori-Contract", "1")
            .multipart(form)
            .timeout(Duration::from_secs(upload_secs + 15));
        let response =
            tokio::time::timeout(Duration::from_secs(upload_secs), upload_req.send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let retry = !e.is_connect();
                let mut err = AdapterError::new(
                    acumen_contract::ErrorCategory::TemporarilyUnavailable,
                    "upload_failed",
                    format!("upload.create failed: {e}"),
                );
                if retry {
                    err = err.with_retry_delay(2000);
                }
                return Err(err);
            }
            Err(_) => {
                return Err(AdapterError::new(
                    acumen_contract::ErrorCategory::TemporarilyUnavailable,
                    "upload_timeout",
                    "upload.create timeout",
                )
                .with_retry_delay(2000));
            }
        };
        let status = response.status();
        let header_retry = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after_ms);
        let body = response.text().await.unwrap_or_default();
        if !status.is_success() {
            let mut err = classify_http_error(status.as_u16(), &body, header_retry);
            err.ambiguous = false;
            err.message = format!(
                "upload.create HTTP {}: {}",
                status.as_u16(),
                body.chars().take(200).collect::<String>()
            );
            return Err(err);
        }
        let value: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        parse_upload_media(&value, snapshot, name, mime, size)
    }

    /// 流式上传本地文件，返回统一 MediaRef；不把文件读入内存。
    pub async fn upload_media_file(
        &self,
        login_id: &str,
        path: &Path,
        name: &str,
        mime: &str,
    ) -> Result<MediaRef, AdapterError> {
        let snapshot = self.snapshot_for(login_id)?;
        let meta = tokio::fs::metadata(path).await.map_err(|e| {
            AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "file_unreadable",
                format!("cannot read upload source: {e}"),
            )
        })?;
        if !meta.is_file() {
            return Err(AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "file_unreadable",
                "upload source is not a regular file",
            ));
        }
        let size = meta.len();
        if size == 0 {
            return Err(AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "empty_file",
                "upload source is empty",
            ));
        }
        self.upload_capability_check(&snapshot, size)?;
        let file = tokio::fs::File::open(path).await.map_err(|e| {
            AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "file_unreadable",
                format!("cannot open upload source: {e}"),
            )
        })?;
        let stream = futures_util::stream::unfold(file, |mut file| async move {
            let mut buf = vec![0u8; 64 * 1024];
            match file.read(&mut buf).await {
                Ok(0) => None,
                Ok(n) => {
                    buf.truncate(n);
                    Some((Ok::<Vec<u8>, std::io::Error>(buf), file))
                }
                Err(e) => Some((Err::<Vec<u8>, std::io::Error>(e), file)),
            }
        });
        // 保留变量名使 borrow checker 明确文件生命周期覆盖整个请求体。
        let body = reqwest::Body::wrap_stream(stream);
        self.upload_request(&snapshot, name, mime, size, body).await
    }

    pub async fn upload_media_bytes(
        &self,
        login_id: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<MediaRef, AdapterError> {
        let snapshot = self.snapshot_for(login_id)?;
        let size = bytes.len() as u64;
        if size == 0 {
            return Err(AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "empty_file",
                "upload source is empty",
            ));
        }
        self.upload_capability_check(&snapshot, size)?;
        let stream =
            futures_util::stream::once(async move { Ok::<Vec<u8>, std::io::Error>(bytes) });
        let body = reqwest::Body::wrap_stream(stream);
        self.upload_request(&snapshot, name, mime, size, body).await
    }

    /// 兼容旧调用：返回 MediaRef.uri。新代码应直接使用 upload_media_file / upload_media_bytes。
    pub async fn upload_file(
        &self,
        login_id: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<String, AdapterError> {
        Ok(self
            .upload_media_bytes(login_id, name, mime, bytes)
            .await?
            .uri)
    }

    fn capability_guard_message(
        &self,
        snapshot: &ConnectionSnapshot,
        content: &str,
    ) -> Result<(), AdapterError> {
        let Some(cap) = &snapshot.capability else {
            return Ok(());
        };
        if !cap.supports_method("message.create") {
            return Err(AdapterError::new(
                acumen_contract::ErrorCategory::Unsupported,
                "message_create_unsupported",
                format!(
                    "adapter {} does not advertise message.create",
                    snapshot.adapter
                ),
            ));
        }
        let (_, segments, _) = parse_content(content);
        let items = segments.as_array().cloned().unwrap_or_default();
        let mut images = 0u32;
        let mut counted = 0usize;
        let mut has_text = false;
        for seg in &items {
            let raw = seg.get("type").and_then(Value::as_str).unwrap_or("text");
            if raw == "text" || raw == "unknown" || !crate::content::is_known_element(raw) {
                has_text = true;
                continue;
            }
            counted += 1;
            let normalized = match raw {
                "image" => "img",
                "face" | "mface" => "emoji",
                "record" => "audio",
                "link" | "url" => "a",
                "forward" => "message",
                other => other,
            };
            if normalized == "img" {
                images += 1;
            }
            if !cap.supports_element(normalized) && normalized != "text" {
                // 文本总是最终可表达（适配器可降级），其余元素按能力快照拒绝。
                return Err(AdapterError::new(
                    acumen_contract::ErrorCategory::Unsupported,
                    "unsupported_element",
                    format!(
                        "adapter {} does not support element {raw}",
                        snapshot.adapter
                    ),
                ));
            }
        }
        if has_text {
            counted += 1;
        }
        if counted > cap.limits.message_elements as usize {
            return Err(AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "too_many_elements",
                format!(
                    "message has {counted} elements; adapter limit {}",
                    cap.limits.message_elements
                ),
            ));
        }
        if let Some(max_images) = cap.limits.images_per_message
            && images > max_images
        {
            return Err(AdapterError::new(
                acumen_contract::ErrorCategory::InvalidTarget,
                "too_many_images",
                format!("message has {images} images; adapter limit {max_images}"),
            ));
        }
        Ok(())
    }

    pub async fn create_message(
        &self,
        req: MessageCreate<'_>,
    ) -> Result<Vec<String>, AdapterError> {
        let snapshot = self.snapshot_for(req.login_id)?;
        // Plain sends travel as literal text in the element-string `content` field; escape markup
        // characters so snippets such as `<img ...>` stay text instead of becoming real elements.
        let wire_text = if req.include_plain {
            escape_plain_text(req.text)
        } else {
            req.text.to_string()
        };
        self.capability_guard_message(&snapshot, &wire_text)?;
        let group_val: Option<String> =
            req.group_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    snapshot
                        .platform_profile
                        .as_ref()
                        .map(|p| p.bare_peer(acumen_contract::ConversationKind::Group, s))
                        .unwrap_or_else(|| s.strip_prefix("group:").unwrap_or(s).to_string())
                });
        let is_group = group_val.is_some()
            || (req.group_id.is_none()
                && req.user_id.is_none()
                && !req.channel_id.starts_with("private:"));
        let profile = snapshot.platform_profile.clone().unwrap_or_default();
        let (wire_channel, user_val, gid_val, message_type) = if let Some(gid) = group_val {
            let bare_gid = profile.bare_peer(acumen_contract::ConversationKind::Group, &gid);
            let bare_gid = bare_gid
                .strip_prefix("private:")
                .unwrap_or(&bare_gid)
                .to_string();
            (bare_gid.clone(), None, Some(bare_gid), "group")
        } else {
            let raw_peer = req
                .user_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(req.channel_id);
            let bare_user = match &snapshot.platform_profile {
                Some(p) => p.bare_peer(acumen_contract::ConversationKind::Private, raw_peer),
                None => acumen_contract::strip_private_prefix(raw_peer).to_string(),
            };
            if bare_user.is_empty() {
                return Err(AdapterError::new(
                    acumen_contract::ErrorCategory::InvalidTarget,
                    "bad_params",
                    "private channel missing peer id",
                ));
            }
            let wire = match &snapshot.platform_profile {
                Some(p) => p.wire_channel(acumen_contract::ConversationKind::Private, &bare_user),
                None => format!("private:{bare_user}"),
            };
            (wire, Some(bare_user), None, "private")
        };
        let mut body = json!({
            "channel_id": wire_channel,
            "content": wire_text,
            "message_type": message_type,
            "group_id": gid_val,
            "user_id": user_val,
            "reply_to": req.reply_to,
            "idempotency_key": req.idempotency_key,
        });
        if req.include_plain {
            body["message"] = json!([{"type": "text", "data": {"text": req.text}}]);
        }
        let expected_type: i64 = if is_group { 0 } else { 1 };
        let has_media = req.text.contains("<video")
            || req.text.contains("<audio")
            || req.text.contains("<file")
            || req.text.contains("<img");
        let timeout_secs = if has_media {
            std::env::var("ACUMEN_MSG_CREATE_MEDIA_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(180)
                .clamp(1, 900)
        } else {
            std::env::var("ACUMEN_MSG_CREATE_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(70)
                .clamp(1, 300)
        };
        let mut create_req = self
            .post_request(&snapshot, "message.create")
            .header("X-Satori-Contract", "1")
            .header("Accept", "application/vnd.satori-link+json")
            .json(&body)
            .timeout(Duration::from_secs(timeout_secs + 5));
        if !req.idempotency_key.is_empty() {
            // HTTP 头只能是可见 ASCII；非 ASCII/控制字符百分号编码，保持幂等键确定且可审计。
            let mut safe = String::with_capacity(req.idempotency_key.len());
            for byte in req.idempotency_key.bytes() {
                if (0x21..=0x7e).contains(&byte) {
                    safe.push(byte as char);
                } else {
                    safe.push_str(&format!("%{byte:02X}"));
                }
            }
            create_req = create_req.header("Idempotency-Key", safe);
        }
        let response =
            tokio::time::timeout(Duration::from_secs(timeout_secs), create_req.send()).await;
        let response = match response {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                let ambiguous = !e.is_connect();
                let mut err = if ambiguous {
                    AdapterError::unknown(format!("message.create failed: {e}"))
                } else {
                    AdapterError::new(
                        acumen_contract::ErrorCategory::TemporarilyUnavailable,
                        "connect_failed",
                        format!("message.create failed: {e}"),
                    )
                };
                err.message = format!("message.create failed: {e}");
                return Err(err);
            }
            Err(_) => {
                return Err(AdapterError::unknown("message.create timeout"));
            }
        };
        let status = response.status();
        let header_retry = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_retry_after_ms);
        let text_body = match tokio::time::timeout(Duration::from_secs(20), response.text()).await {
            Ok(Ok(t)) => t,
            _ => {
                return Err(AdapterError::unknown("message.create response lost"));
            }
        };
        if !status.is_success() {
            let mut err = classify_http_error(status.as_u16(), &text_body, header_retry);
            err.message = format!(
                "message.create HTTP {}: {}",
                status.as_u16(),
                text_body.chars().take(400).collect::<String>()
            );
            return Err(err);
        }
        let value: Value = if text_body.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text_body).unwrap_or(Value::Null)
        };
        // 契约响应 envelope：读取 payload 内 SendReceipt 语义（partial / unknown / failed / sent）。
        let receipt_value = value
            .get("payload")
            .filter(|p| p.get("status").and_then(Value::as_str).is_some())
            .or_else(|| {
                (value.get("kind").and_then(Value::as_str) == Some("response")
                    && value.get("status").and_then(Value::as_str).is_some())
                .then_some(&value)
            })
            .or_else(|| {
                value
                    .get("receipt")
                    .filter(|p| p.get("status").and_then(Value::as_str).is_some())
            });
        if let Some(payload) = receipt_value {
            let receipt: Option<SendReceipt> = serde_json::from_value(payload.clone()).ok();
            if let Some(receipt) = receipt {
                if let Err(e) = receipt.validate() {
                    return Err(AdapterError::new(
                        acumen_contract::ErrorCategory::PlatformError,
                        "invalid_receipt",
                        format!("adapter returned invalid SendReceipt: {e}"),
                    ));
                }
                let ids: Vec<String> = receipt
                    .message_ids
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect();
                match receipt.status.as_str() {
                    "sent" | "accepted" => return Ok(ids),
                    "unknown" => {
                        let mut err = if let Some(contract) = receipt.error.clone() {
                            AdapterError::from_contract(contract)
                        } else {
                            AdapterError::unknown("message.create outcome unknown")
                        };
                        err.ambiguous = true;
                        err.retry_class = RetryClass::UnknownOutcome;
                        err.sent_ids = ids;
                        if err.message.is_empty() {
                            err.message = "message.create outcome unknown".into();
                        }
                        return Err(err);
                    }
                    "partial" => {
                        let mut err = if let Some(contract) = receipt.error.clone() {
                            AdapterError::from_contract(contract)
                        } else {
                            AdapterError::new(
                                acumen_contract::ErrorCategory::PlatformError,
                                "partial",
                                format!(
                                    "message.create partial: {} of {} sent",
                                    receipt.sent_count, receipt.requested_count
                                ),
                            )
                        };
                        err.sent_ids = ids;
                        if err.message.is_empty() {
                            err.message = format!(
                                "message.create partial: {} of {} sent",
                                receipt.sent_count, receipt.requested_count
                            );
                        }
                        return Err(err);
                    }
                    "failed" => {
                        let mut err = if let Some(contract) = receipt.error.clone() {
                            AdapterError::from_contract(contract)
                        } else {
                            AdapterError::new(
                                acumen_contract::ErrorCategory::PlatformError,
                                "failed",
                                "message.create failed",
                            )
                        };
                        err.sent_ids = ids;
                        err.message = format!("message.create failed: {}", err.message);
                        return Err(err);
                    }
                    _ => {}
                }
            }
        }
        if let Some(error) = value.get("error").filter(|e| e.get("category").is_some())
            && let Ok(contract) =
                serde_json::from_value::<acumen_contract::ContractError>(error.clone())
        {
            let err = AdapterError::from_contract(contract);
            return Err(err);
        }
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
                if let Some(ct) = ch.get("type").and_then(Value::as_i64)
                    && ct != expected_type
                {
                    return Err(AdapterError::new(
                        acumen_contract::ErrorCategory::InvalidTarget,
                        "channel_type_mismatch",
                        format!(
                            "message.create 落点类型不符：期望 {message_type} (type={expected_type})，服务端返回 channel.type={ct}"
                        ),
                    ));
                }
                if let Some(cid) = ch.get("id").map(id_val).filter(|s| !s.is_empty())
                    && !wire_channel_matches(&cid, &wire_channel, is_group, &profile)
                {
                    return Err(AdapterError::new(
                        acumen_contract::ErrorCategory::InvalidTarget,
                        "channel_mismatch",
                        format!(
                            "message.create 落点会话不符：期望 {wire_channel}，服务端返回 {cid}"
                        ),
                    ));
                }
            }
        }
        Ok(items
            .iter()
            .map(|item| id_val(item.get("id").unwrap_or(&Value::Null)))
            .filter(|s| !s.is_empty())
            .collect())
    }

    pub async fn send_message(
        &self,
        login_id: &str,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        content: &str,
        reply_to: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Vec<String>, AdapterError> {
        self.create_message(MessageCreate {
            login_id,
            channel_id,
            group_id,
            user_id,
            text: content,
            reply_to,
            include_plain: false,
            idempotency_key,
        })
        .await
    }

    pub async fn send_plain(
        &self,
        login_id: &str,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Vec<String>, AdapterError> {
        self.create_message(MessageCreate {
            login_id,
            channel_id,
            group_id,
            user_id,
            text,
            reply_to,
            include_plain: true,
            idempotency_key,
        })
        .await
    }
}

fn wire_channel_matches(
    actual: &str,
    expected: &str,
    is_group: bool,
    profile: &PlatformProfile,
) -> bool {
    if actual == expected {
        return true;
    }
    let kind = if is_group {
        acumen_contract::ConversationKind::Group
    } else {
        acumen_contract::ConversationKind::Private
    };
    let a = profile.bare_peer(kind, actual);
    let e = profile.bare_peer(kind, expected);
    a == e
        && (is_group
            || actual.starts_with("private:")
            || profile.private_prefix.is_empty()
            || expected.starts_with("private:")
            || actual.starts_with(&profile.private_prefix)
            || expected.starts_with(&profile.private_prefix))
}

async fn run_bot(manager: Arc<AdapterHub>, cfg: AdapterConfig, sink: Arc<dyn EventSink>) {
    let endpoint = cfg.endpoint.clone();
    let mut backoff = 1u64;
    let mut session_state: HashMap<String, (String, u32)> = HashMap::new();
    let mut resume: Option<(String, u64)> = None;
    loop {
        match connect_once(
            &manager,
            &cfg,
            &endpoint,
            &sink,
            &mut session_state,
            &mut resume,
        )
        .await
        {
            Ok(()) => {
                manager.log(format!("satori {}: connection closed", cfg.id));
                backoff = 1;
            }
            Err(error) => {
                manager.log(format!("satori {} {}: {error}", cfg.id, endpoint));
            }
        }
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(8);
    }
}

async fn connect_once(
    manager: &Arc<AdapterHub>,
    cfg: &AdapterConfig,
    endpoint: &str,
    sink: &Arc<dyn EventSink>,
    session_state: &mut HashMap<String, (String, u32)>,
    resume: &mut Option<(String, u64)>,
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
    let (out_tx, mut out_rx) = mpsc::channel::<String>(32);
    let writer = tokio::spawn(async move {
        while let Some(text) = out_rx.recv().await {
            if ws_write.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });
    let mut identify_body = json!({});
    if !cfg.token.trim().is_empty() {
        identify_body["token"] = json!(cfg.token);
    }
    if let Some((sid, sn)) = resume.as_ref() {
        identify_body["resume_after"] = json!(sn);
        identify_body["session_id"] = json!(sid);
        if *sn > 0 {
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
                    Some(1) => {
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
    let body = ready.get("body").cloned().unwrap_or(Value::Null);
    let rb = ready_body(&body);
    let logins = rb
        .get("logins")
        .and_then(Value::as_array)
        .cloned()
        .ok_or("READY has no logins")?;
    if logins.is_empty() {
        return Err("READY logins empty".into());
    }
    let contract_session =
        SessionStamp::from_section(&body).or_else(|| SessionStamp::from_section(rb));
    let body_session_id = contract_session
        .as_ref()
        .map(|s| s.session_id.clone())
        .or_else(|| {
            body.pointer("/payload/session/id")
                .and_then(Value::as_str)
                .map(str::to_string)
        });
    let body_epoch = contract_session
        .as_ref()
        .map(|s| s.session_epoch)
        .unwrap_or_else(|| (now_secs() as u32).max(1));
    let resume_ack = body
        .pointer("/payload/resume")
        .or_else(|| body.get("resume"))
        .and_then(|r| r.get("accepted"))
        .and_then(Value::as_bool);
    if let Some((sid, _sn)) = resume.as_mut()
        && (resume_ack == Some(false) || body_session_id.as_deref().is_some_and(|id| id != sid))
        && let Some(new_sid) = body_session_id.clone()
    {
        *resume = Some((new_sid, 0));
    }
    let catalog = manager.catalog();
    let mut login_map: HashMap<String, SessionLogin> = HashMap::new();
    let connection_id = manager.next_connection_id.fetch_add(1, Ordering::Relaxed);
    manager.total_connects.fetch_add(1, Ordering::Relaxed);
    for (idx, login) in logins.iter().enumerate() {
        let platform_raw = login
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let adapter = login
            .get("adapter")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(cfg.id.as_str());
        let self_id = id_val(login.pointer("/user/id").unwrap_or(&Value::Null));
        if platform_raw.is_empty() || self_id.is_empty() {
            manager.log(format!(
                "satori {} login skipped: missing platform or self_id",
                cfg.id
            ));
            continue;
        }
        let declared_epoch = login
            .get("session_epoch")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .or_else(|| (body_epoch > 0).then_some(body_epoch))
            .unwrap_or(0);
        let login_id = match canonical_login_id(platform_raw, &self_id) {
            Ok(v) => v,
            Err(e) => {
                manager.log(format!("satori {} login rejected: {e}", cfg.id));
                continue;
            }
        };
        let session_id = body_session_id
            .clone()
            .unwrap_or_else(|| format!("conn-{connection_id}"));
        let (mut use_epoch, use_session_id) = (declared_epoch.max(1), session_id);
        if let Some((prev_sid, prev_epoch)) = session_state.get(&login_id) {
            if &use_session_id == prev_sid {
                if use_epoch < *prev_epoch {
                    use_epoch = *prev_epoch;
                }
            } else if use_epoch <= *prev_epoch {
                use_epoch = prev_epoch.saturating_add(1);
            }
        }
        // 同一 session id 必须对应单调 epoch；不同 session id 自动推进 epoch，旧会话事件将被总线丢弃。
        if let Some((prev_sid, prev_epoch)) = session_state.get(&login_id)
            && prev_sid == &use_session_id
            && *prev_epoch > use_epoch
        {
            use_epoch = *prev_epoch;
        }
        session_state.insert(login_id.clone(), (use_session_id.clone(), use_epoch));
        let session = SessionEpoch {
            id: use_session_id,
            epoch: use_epoch,
        };
        let identity = match AccountIdentity::new(platform_raw, adapter, &self_id, session) {
            Ok(id) => id,
            Err(e) => {
                manager.log(format!("satori {} login rejected: {e}", cfg.id));
                continue;
            }
        };
        let platform_profile = PlatformProfile::from_login(login)
            .or_else(|| catalog.profile_by_adapter(adapter))
            .or_else(|| catalog.profile(platform_raw))
            .unwrap_or_else(|| PlatformProfile {
                platform: identity.platform.clone(),
                adapter: identity.adapter.clone(),
                aliases: vec![identity.platform.clone()],
                private_prefix: "private:".into(),
                group_prefix: String::new(),
                avatar_template: None,
                self_chat: "self_id".into(),
                peer_reject_prefixes: Vec::new(),
                peer_reject_suffixes: Vec::new(),
                official_prefixes: Vec::new(),
                official_numeric_prefixes: Vec::new(),
            });
        manager.register_profile(platform_profile.clone());
        let profile_json = serde_json::to_value(&platform_profile).ok();
        let raw_caps = capability_from_ready(&body, rb, login);
        let needs_fetch = raw_caps
            .as_ref()
            .map(|v| v.get("digest").is_none() || v.get("version").is_none())
            .unwrap_or(true);
        let mut capability = raw_caps
            .as_ref()
            .and_then(|raw| normalize_capability(raw, profile_json.as_ref()));
        if needs_fetch
            && let Some(fetched) = manager
                .fetch_capability(
                    endpoint,
                    &cfg.token,
                    &identity.platform,
                    &identity.self_id,
                    profile_json.as_ref(),
                )
                .await
        {
            capability = Some(fetched);
        }
        if capability.is_none() {
            capability = manager.cached_capability(&identity.login_id);
        }
        if let Some(cap) = capability.clone() {
            manager.store_capability(&identity.login_id, cap);
        }
        let profile = profile_from_login(login, Some(&platform_profile));
        let online = login_status_online(login);
        let snapshot = ConnectionSnapshot {
            connection_id,
            login_id: identity.login_id.clone(),
            platform: identity.platform.clone(),
            adapter: identity.adapter.clone(),
            self_id: identity.self_id.clone(),
            endpoint: endpoint.to_string(),
            token: cfg.token.clone(),
            online,
            events_live: true,
            connected_at: now_secs(),
            last_pong: now_ms(),
            session_id: identity.session.id.clone(),
            session_epoch: identity.session.epoch,
            profile,
            platform_profile: Some(platform_profile.clone()),
            capability: capability.clone(),
            capabilities_stale: capability.is_none(),
        };
        let (tx, rx) = watch::channel(snapshot);
        manager
            .connections
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(identity.login_id.clone(), ConnectionHandle { rx });
        login_map.insert(
            identity.login_id.clone(),
            SessionLogin {
                identity,
                profile: profile_from_login(login, Some(&platform_profile)),
                platform_profile,
                snapshot_tx: tx,
            },
        );
        let _ = idx;
    }
    if login_map.is_empty() {
        return Err("READY contains no usable login".into());
    }
    let primary_login = login_map
        .keys()
        .next()
        .cloned()
        .ok_or("READY contains no usable login")?;
    for (login_id, info) in &login_map {
        let cap_desc = manager
            .lookup_connection(login_id)
            .and_then(|s| s.capability)
            .map(|c| {
                format!(
                    "caps={} limits(upload={} ttl={}ms streaming={})",
                    c.digest.as_deref().unwrap_or("-"),
                    c.limits.upload_bytes,
                    c.limits.effective_media_ttl_ms(),
                    c.limits.streaming()
                )
            })
            .unwrap_or_else(|| "caps=missing".into());
        manager.log(format!(
            "satori {} connected: {} ({}/{}) epoch={} session={} {}",
            cfg.id,
            login_id,
            info.identity.adapter,
            info.identity.platform,
            info.identity.session.epoch,
            info.identity.session.id,
            cap_desc
        ));
        // READY 里缺少头像（例如 satori-wx 的消息库稍后才打开）时，短延时补查一次
        // login.get；后续若模块再发 login-updated 也会继续合并，不会互相覆盖。
        let missing_avatar = manager
            .lookup_connection(login_id)
            .map(|s| s.profile.avatar.is_empty())
            .unwrap_or(false);
        if missing_avatar {
            let mgr = manager.clone();
            let lid = login_id.clone();
            let tx = info.snapshot_tx.clone();
            let pp = info.platform_profile.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(350)).await;
                if let Ok(value) = mgr.call_api(&lid, "login.get", json!({})).await {
                    let next = profile_from_login(&value, Some(&pp));
                    let online = login_status_online(&value);
                    tx.send_modify(|snap| {
                        merge_login_profile(snap, &next);
                        snap.online = online;
                    });
                }
            });
        }
    }
    let outcome = run_session(
        manager,
        cfg,
        &login_map,
        &primary_login,
        &mut ws_read,
        &out_tx,
        sink,
        resume,
    )
    .await;
    for (login_id, info) in &login_map {
        info.snapshot_tx.send_modify(|snap| {
            snap.events_live = false;
            snap.online = false;
        });
        let mut map = manager
            .connections
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if map
            .get(login_id)
            .map(|h| h.snapshot().connection_id == connection_id)
            .unwrap_or(false)
        {
            map.remove(login_id);
        }
    }
    writer.abort();
    outcome
}

type WsRead = futures_util::stream::SplitStream<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
>;

#[allow(clippy::too_many_arguments)]
async fn run_session(
    manager: &Arc<AdapterHub>,
    cfg: &AdapterConfig,
    logins: &HashMap<String, SessionLogin>,
    primary_login: &str,
    ws_read: &mut WsRead,
    out_tx: &mpsc::Sender<String>,
    sink: &Arc<dyn EventSink>,
    resume: &mut Option<(String, u64)>,
) -> Result<(), String> {
    let mut ping = tokio::time::interval(Duration::from_secs(20));
    let mut last_pong = now_ms();
    let primary = logins.get(primary_login).ok_or("primary login missing")?;
    let session_id = primary.identity.session.id.clone();
    let session_epoch = primary.identity.session.epoch;
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if now_ms().saturating_sub(last_pong) > 30_000 {
                    return Err("PONG timeout".into());
                }
                if out_tx.send(json!({"op": OP_PING, "body": {}}).to_string()).await.is_err() {
                    return Err("writer closed".into());
                }
            }
            frame = ws_read.next() => {
                match frame {
                    Some(Ok(Message::Text(text))) => {
                        last_pong = now_ms();
                        let Ok(packet) = serde_json::from_str::<Value>(&text) else { continue; };
                        match packet.get("op").and_then(Value::as_i64) {
                            Some(OP_EVENT) => {
                                let Some(body) = packet.get("body") else { continue; };
                                let ev_type = body.get("type").and_then(Value::as_str).unwrap_or("");
                                // 登录资料变化（satori-wx 在打开消息库后补发头像，或账号名变更）：
                                // 同步更新连接快照，WebUI 与控制台的账号头像/昵称会立刻跟上。
                                if matches!(ev_type, "login-updated" | "login-added" | "login-removed") {
                                    let login_obj = body.get("login").cloned().unwrap_or(Value::Null);
                                    let lp = login_obj.get("platform").and_then(Value::as_str).unwrap_or("");
                                    let ls = id_val(login_obj.pointer("/user/id").unwrap_or(&Value::Null));
                                    let lid = if !lp.is_empty() && !ls.is_empty() {
                                        canonical_login_id(lp, &ls).ok()
                                    } else {
                                        None
                                    };
                                    let target = lid
                                        .filter(|id| logins.contains_key(id))
                                        .or_else(|| {
                                            if logins.len() == 1 {
                                                logins.keys().next().cloned()
                                            } else {
                                                None
                                            }
                                        });
                                    if let Some(lid) = target
                                        && let Some(info) = logins.get(&lid)
                                    {
                                        info.snapshot_tx.send_modify(|snap| {
                                            apply_login_event_snapshot(
                                                snap,
                                                ev_type,
                                                &login_obj,
                                                &info.platform_profile,
                                            );
                                        });
                                        manager.log(format!(
                                            "satori {} {} applied for {}",
                                            cfg.id, ev_type, lid
                                        ));
                                    }
                                }
                                let ev_platform = body.pointer("/login/platform").and_then(Value::as_str).unwrap_or("");
                                let ev_self = id_val(body.pointer("/login/user/id").unwrap_or(&Value::Null));
                                let ev_login_id = if !ev_self.is_empty() && !ev_platform.is_empty() {
                                    canonical_login_id(ev_platform, &ev_self).unwrap_or_default()
                                } else {
                                    String::new()
                                };
                                let resolved_login = if ev_login_id.is_empty() {
                                    primary_login.to_string()
                                } else if logins.contains_key(&ev_login_id) {
                                    ev_login_id
                                } else {
                                    manager.rejected_identity_events.fetch_add(1, Ordering::Relaxed);
                                    manager.dropped_events.fetch_add(1, Ordering::Relaxed);
                                    manager.log(format!(
                                        "satori {} rejected event for unknown/cross login {}",
                                        cfg.id, ev_login_id
                                    ));
                                    continue;
                                };
                                let Some(info) = logins.get(&resolved_login) else { continue; };
                                let stamp = SessionStamp::new(
                                    session_id.clone(),
                                    session_epoch,
                                    body.get("sequence").and_then(Value::as_u64)
                                        .or_else(|| body.get("sn").and_then(Value::as_u64))
                                        .unwrap_or(0),
                                );
                                let event = match normalize_event(
                                    body,
                                    &info.identity,
                                    &stamp,
                                    Some(&info.platform_profile),
                                ) {
                                    Ok(ev) => ev,
                                    Err(e) => {
                                        manager.dropped_events.fetch_add(1, Ordering::Relaxed);
                                        manager.log(format!("satori {} event rejected: {e}", cfg.id));
                                        continue;
                                    }
                                };
                                let seq = event.sequence;
                                let ev_login = event.login_id.clone();
                                manager.total_events.fetch_add(1, Ordering::Relaxed);
                                manager.last_event_at.store(now_ms(), Ordering::Relaxed);
                                if seq > 0 {
                                    let update = resume
                                        .as_ref()
                                        .map(|(s, n)| s != &session_id || *n < seq)
                                        .unwrap_or(true);
                                    if update {
                                        *resume = Some((session_id.clone(), seq));
                                    }
                                } else if resume.is_none() {
                                    *resume = Some((session_id.clone(), 0));
                                }
                                let _ = ev_login;
                                if !sink.submit(event) {
                                    manager.dropped_events.fetch_add(1, Ordering::Relaxed);
                                    manager.log(format!("satori {} event dropped by sink", cfg.id));
                                }
                            }
                            Some(OP_PING) => {
                                last_pong = now_ms();
                                let _ = out_tx.send(json!({"op": OP_PONG, "body": {}}).to_string()).await;
                            }
                            Some(OP_PONG) => {
                                last_pong = now_ms();
                            }
                            Some(OP_READY) => {
                                let body = packet.get("body").cloned().unwrap_or(Value::Null);
                                let rb = ready_body(&body);
                                let ready_caps = body
                                    .pointer("/payload/capabilities")
                                    .cloned()
                                    .or_else(|| rb.get("capabilities").cloned())
                                    .or_else(|| body.get("capabilities").cloned());
                                if let Some(login_list) = rb.get("logins").and_then(Value::as_array)
                                    .or_else(|| body.get("logins").and_then(Value::as_array))
                                {
                                    for login in login_list {
                                        let platform = login.get("platform").and_then(Value::as_str).unwrap_or("");
                                        let self_id = id_val(login.pointer("/user/id").unwrap_or(&Value::Null));
                                        if let Ok(login_id) = canonical_login_id(platform, &self_id)
                                            && let Some(info) = logins.get(&login_id) {
                                                let next_profile = profile_from_login(login, Some(&info.platform_profile));
                                                let online = login_status_online(login);
                                                let next_avatar = next_profile.avatar.clone();
                                                let raw_cap = login
                                                    .get("capabilities")
                                                    .cloned()
                                                    .or_else(|| ready_caps.clone());
                                                let profile_json = serde_json::to_value(&info.platform_profile).ok();
                                                let normalized = raw_cap
                                                    .as_ref()
                                                    .and_then(|raw| normalize_capability(raw, profile_json.as_ref()));
                                                if let Some(cap) = normalized.clone() {
                                                    manager.store_capability(&login_id, cap);
                                                }
                                                info.snapshot_tx.send_modify(|snap| {
                                                    snap.online = online;
                                                    if !next_profile.name.is_empty()
                                                        || !next_profile.nick.is_empty()
                                                        || !next_avatar.is_empty()
                                                    {
                                                        merge_login_profile(snap, &next_profile);
                                                    }
                                                    if let Some(cap) = normalized.clone() {
                                                        snap.capability = Some(cap);
                                                        snap.capabilities_stale = false;
                                                    } else if let Some(cap) = manager.cached_capability(&login_id) {
                                                        snap.capability = Some(cap);
                                                        snap.capabilities_stale = true;
                                                    }
                                                });
                                            }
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

pub fn parse_content_pub(content: &str) -> (String, Value, Option<String>) {
    parse_content(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use acumen_contract::SessionEpoch;

    fn test_catalog() -> PlatformCatalog {
        let mut c = PlatformCatalog::new();
        for login in [
            json!({"platform":"red","adapter":"satori-qq","platform_profile":{"aliases":["qq","red"],"private_prefix":"private:","group_prefix":"","self_chat":"self_id"}}),
            json!({"platform":"wechat","adapter":"satori-wx","platform_profile":{"aliases":["wx","wechat"],"private_prefix":"","group_prefix":"","self_chat":"filehelper"}}),
        ] {
            c.register(PlatformProfile::from_login(&login).unwrap());
        }
        c
    }

    fn manager() -> Arc<AdapterHub> {
        let hub = AdapterHub::new(Arc::new(|_| {}));
        {
            let marker = "test";
            let _ = marker;
        }
        // 直接注入连接快照用于解析测试
        let make = |platform: &str, adapter: &str, login: &str, self_id: &str, online: bool| {
            let (tx, rx) = watch::channel(ConnectionSnapshot {
                connection_id: 1,
                login_id: login.to_string(),
                platform: platform.to_string(),
                adapter: adapter.to_string(),
                self_id: self_id.to_string(),
                endpoint: "http://127.0.0.1:1".into(),
                token: String::new(),
                online,
                events_live: online,
                connected_at: 1,
                last_pong: 1,
                session_id: "s1".into(),
                session_epoch: 1,
                profile: ConnectionProfile::default(),
                platform_profile: test_catalog().profile(platform),
                capability: None,
                capabilities_stale: false,
            });
            hub.connections
                .write()
                .unwrap()
                .insert(login.to_string(), ConnectionHandle { rx });
            std::mem::forget(tx);
        };
        make("red", "satori-qq", "red:1", "1", true);
        make("red", "satori-qq2", "red:2", "2", true);
        make("wechat", "satori-wx", "wechat:w1", "w1", false);
        hub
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
        assert_eq!(
            m.resolve_connection("red", "satori-qq", "")
                .unwrap()
                .login_id,
            "red:1"
        );
    }

    #[test]
    fn snapshot_keeps_live_session_online_when_platform_status_is_stale() {
        let m = AdapterHub::new(Arc::new(|_| {}));
        let (tx, rx) = watch::channel(ConnectionSnapshot {
            connection_id: 2,
            login_id: "red:9".into(),
            platform: "red".into(),
            adapter: "satori-qq".into(),
            self_id: "9".into(),
            endpoint: "http://127.0.0.1:1".into(),
            token: String::new(),
            online: false,
            events_live: true,
            connected_at: 1,
            last_pong: 1,
            session_id: "s9".into(),
            session_epoch: 2,
            profile: ConnectionProfile::default(),
            platform_profile: test_catalog().profile("red"),
            capability: None,
            capabilities_stale: false,
        });
        m.connections
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert("red:9".into(), ConnectionHandle { rx });
        std::mem::forget(tx);
        let snap = m.snapshot();
        let item = &snap["connections"][0];
        assert_eq!(item["online"], true);
        assert_eq!(item["connected"], true);
        assert_eq!(item["events_live"], true);
        assert_eq!(item["session_epoch"], 2);
    }

    #[test]
    fn capability_fixture_normalizes_and_caches_to_disk() {
        let raw: Value = serde_json::from_str(include_str!(
            "../../../contracts/satori-link/v1/fixtures/capability.json"
        ))
        .unwrap();
        let payload = raw.get("payload").unwrap().clone();
        let cap = normalize_capability(&payload, None).expect("fixture capability");
        assert_eq!(
            cap.digest.as_deref(),
            payload.get("digest").and_then(Value::as_str)
        );
        assert!(cap.supports_method("message.create"));
        assert!(cap.supports_action("media.info"));
        assert!(cap.limits.streaming() && cap.limits.range());
        assert_eq!(cap.limits.effective_media_ttl_ms(), 300_000);
        let hub = AdapterHub::new(Arc::new(|_| {}));
        let dir = std::env::temp_dir().join(format!("acumen-adapter-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        hub.configure_state(&dir);
        hub.store_capability("red:10001", cap.clone());
        let reloaded = AdapterHub::new(Arc::new(|_| {}));
        reloaded.configure_state(&dir);
        let cached = reloaded
            .cached_capability("red:10001")
            .expect("cached capability");
        assert_eq!(cached.digest, cap.digest);
        assert_eq!(cached.limits.upload_bytes, cap.limits.upload_bytes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upload_media_ref_prefers_structured_media_and_checks_owner_size() {
        let mut snap = ConnectionSnapshot {
            connection_id: 1,
            login_id: "wechat:wxid_bot".into(),
            platform: "wechat".into(),
            adapter: "satori-wx".into(),
            self_id: "wxid_bot".into(),
            endpoint: "http://127.0.0.1:1".into(),
            token: String::new(),
            online: true,
            events_live: true,
            connected_at: 1,
            last_pong: 1,
            session_id: "s".into(),
            session_epoch: 1,
            profile: ConnectionProfile::default(),
            platform_profile: test_catalog().profile("wechat"),
            capability: None,
            capabilities_stale: true,
        };
        let media = json!({
            "uri": "internal:wechat/wxid_bot/_tmp/abc-photo.jpg",
            "owner_login": "wechat:wxid_bot",
            "mime": "image/jpeg",
            "filename": "photo.jpg",
            "size_bytes": 2048,
            "sha256": "a".repeat(64),
            "max_bytes": 1073741824u64,
            "streaming": true,
            "range": true,
            "ttl_ms": 300000,
            "expires_at_ms": 1766742300456u64
        });
        let response = json!({
            "file": "internal:wechat/wxid_bot/_tmp/abc-photo.jpg",
            "file__media": media,
            "files": {"file": {"url": "internal:wechat/wxid_bot/_tmp/abc-photo.jpg", "media": media}}
        });
        let parsed = parse_upload_media(&response, &snap, "photo.jpg", "image/jpeg", 2048).unwrap();
        assert_eq!(parsed.owner_login, "wechat:wxid_bot");
        assert_eq!(parsed.sha256.as_deref(), Some("a".repeat(64).as_str()));
        assert!(parsed.streaming && parsed.range);
        // Old adapters returning just {"file": "..."} still produce a valid MediaRef.
        snap.capability = normalize_capability(
            &json!({
                "methods":["upload.create"],"events":[],"elements":["text"],"actions":[],
                "unsupported":[],"limits":{"upload_bytes":1048576,"inline_media_bytes":1024,
                "message_elements":8,"messages_per_request":1}
            }),
            None,
        );
        let fallback = parse_upload_media(
            &json!({"file":"internal:wechat/wxid_bot/_tmp/old.bin"}),
            &snap,
            "old.bin",
            "application/octet-stream",
            10,
        )
        .unwrap();
        assert_eq!(fallback.owner_login, "wechat:wxid_bot");
        assert_eq!(fallback.size_bytes, 10);
        assert!(fallback.expires_at_ms.is_some());
        // Wrong owner or mismatched size are rejected before they reach a receipt.
        let bad_owner = json!({"file":"internal:wechat/other/_tmp/x","file__media":{
            "uri":"internal:wechat/other/_tmp/x","owner_login":"wechat:other","mime":"image/png",
            "filename":"x","size_bytes":10,"streaming":true,"range":true}});
        assert!(parse_upload_media(&bad_owner, &snap, "x", "image/png", 10).is_err());
        let bad_size = json!({"file":"internal:wechat/wxid_bot/_tmp/x","file__media":{
            "uri":"internal:wechat/wxid_bot/_tmp/x","owner_login":"wechat:wxid_bot","mime":"image/png",
            "filename":"x","size_bytes":9,"streaming":true,"range":true}});
        assert!(parse_upload_media(&bad_size, &snap, "x", "image/png", 10).is_err());
    }

    #[test]
    fn identity_round_trip_helper() {
        let (p, id) = acumen_contract::parse_login_id("red:42").unwrap();
        assert_eq!((p.as_str(), id.as_str()), ("red", "42"));
        let ident = AccountIdentity::new(
            "red",
            "satori-qq",
            "42",
            SessionEpoch {
                id: "s".into(),
                epoch: 1,
            },
        )
        .unwrap();
        assert_eq!(ident.login_id, "red:42");
    }

    #[test]
    fn login_lifecycle_event_refreshes_wechat_profile_without_wiping_fields() {
        let catalog = test_catalog();
        let pp = catalog.profile("wechat").unwrap();
        let mut snap = ConnectionSnapshot {
            connection_id: 7,
            login_id: "wechat:wxid_bot".into(),
            platform: "wechat".into(),
            adapter: "satori-wx".into(),
            self_id: "wxid_bot".into(),
            endpoint: "http://127.0.0.1:5601".into(),
            token: String::new(),
            online: true,
            events_live: true,
            connected_at: 1,
            last_pong: 1,
            session_id: "s".into(),
            session_epoch: 1,
            profile: ConnectionProfile {
                name: "nawyjx".into(),
                nick: "nawyjx".into(),
                avatar: String::new(),
            },
            platform_profile: Some(pp.clone()),
            capability: None,
            capabilities_stale: true,
        };
        // satori-wx 在消息库打开后补发头像的 login-updated 事件。
        let updated = json!({
            "platform": "wechat", "adapter": "satori-wx", "status": "online",
            "user": {"id": "wxid_bot", "nick": "nawyjx", "name": "nawyjx",
                     "avatar": "https://wx.qlogo.cn/mmhead/ver_1/abc/96"},
            "platform_profile": {"platform": "wechat", "adapter": "satori-wx", "aliases": ["wx", "wechat"], "self_chat": "filehelper"}
        });
        apply_login_event_snapshot(&mut snap, "login-updated", &updated, &pp);
        assert_eq!(
            snap.profile.avatar,
            "https://wx.qlogo.cn/mmhead/ver_1/abc/96"
        );
        assert_eq!(snap.profile.name, "nawyjx");
        assert!(snap.online);
        // 仅改名的事件不会把已有头像清空。
        let renamed = json!({
            "platform": "wechat", "adapter": "satori-wx", "status": "online",
            "user": {"id": "wxid_bot", "name": "新昵称"}
        });
        apply_login_event_snapshot(&mut snap, "login-updated", &renamed, &pp);
        assert_eq!(snap.profile.name, "新昵称");
        assert_eq!(
            snap.profile.avatar,
            "https://wx.qlogo.cn/mmhead/ver_1/abc/96"
        );
        apply_login_event_snapshot(&mut snap, "login-removed", &Value::Null, &pp);
        assert!(!snap.online);
    }
}
