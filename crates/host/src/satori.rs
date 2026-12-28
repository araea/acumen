//! 宿主侧 Satori 适配器边界封装：连接配置、日志与事件总线接线。
//!
//! 连接生命周期、平台描述、事件归一与发送实现都在 `acumen-adapter` crate；
//! 本模块不再包含任何平台猜测或协议细节。
#![allow(clippy::result_large_err, clippy::too_many_arguments, dead_code)]

use crate::app::App;
use crate::config::BotConfig;
use crate::satori_module::{ModuleSnapshot, ModuleState, known_module, probe_all};
use acumen_adapter::{AdapterConfig, AdapterHub, ConnectionSnapshot, EventSink, InboundEvent};
use acumen_auth::Grant;
use acumen_contract::AdapterError;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub use acumen_adapter::parse_content;
pub type SatoriError = AdapterError;
pub type Connection = ConnectionSnapshot;
pub use acumen_contract::{Capability, MediaRef};

pub struct SatoriManager {
    hub: Arc<AdapterHub>,
    resolved: RwLock<Vec<AdapterConfig>>,
    module_snapshots: RwLock<Vec<ModuleSnapshot>>,
    module_error: RwLock<Option<String>>,
    watcher_started: AtomicBool,
    wake: tokio::sync::Notify,
}

impl SatoriManager {
    pub fn new() -> Self {
        Self::with_log(Arc::new(|line| eprintln!("{line}")))
    }

    pub fn with_log(log: Arc<dyn Fn(String) + Send + Sync>) -> Self {
        Self {
            hub: AdapterHub::new(log),
            resolved: RwLock::new(Vec::new()),
            module_snapshots: RwLock::new(Vec::new()),
            module_error: RwLock::new(None),
            watcher_started: AtomicBool::new(false),
            wake: tokio::sync::Notify::new(),
        }
    }

    pub fn hub(&self) -> &Arc<AdapterHub> {
        &self.hub
    }

    pub fn configure_state(&self, dir: &std::path::Path) {
        self.hub.configure_state(dir);
    }

    pub fn catalog(&self) -> acumen_contract::PlatformCatalog {
        self.hub.catalog()
    }

    pub fn capability(&self, login_id: &str) -> Option<Capability> {
        self.hub.cached_capability(login_id)
    }

    pub fn capability_for_platform(&self, platform: &str) -> Option<Capability> {
        self.hub.capabilities_for_platform(platform)
    }

    pub fn capability_for(
        &self,
        platform: &str,
        adapter: &str,
        login_id: &str,
    ) -> Option<Capability> {
        if !login_id.is_empty() {
            return self.capability(login_id);
        }
        if let Ok(conn) = self.hub.resolve_connection(platform, adapter, "")
            && let Some(cap) = conn.capability
        {
            return Some(cap);
        }
        self.capability_for_platform(platform)
    }

    pub fn http(&self) -> &reqwest::Client {
        self.hub.http_client()
    }

    fn bots(app: &App) -> Vec<BotConfig> {
        app.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .bots
            .clone()
    }

    fn needs_module_probe(bots: &[BotConfig]) -> bool {
        bots.iter().any(|bot| {
            bot.protocol == "satori"
                && bot
                    .module
                    .as_deref()
                    .is_some_and(|m| known_module(m).is_some())
        })
    }

    pub fn module_snapshots(&self) -> Vec<ModuleSnapshot> {
        self.module_snapshots
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn module_probe_error(&self) -> Option<String> {
        self.module_error
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn module_snapshot(&self, id: &str) -> Option<ModuleSnapshot> {
        self.module_snapshots()
            .into_iter()
            .find(|snap| snap.id == id)
    }

    async fn compute_configs(
        app: &App,
    ) -> (Vec<AdapterConfig>, Vec<ModuleSnapshot>, Option<String>) {
        let bots = Self::bots(app);
        let (modules, error) = if Self::needs_module_probe(&bots) {
            probe_all().await
        } else {
            (HashMap::<String, ModuleState>::new(), None)
        };
        let mut snapshots = Vec::new();
        if Self::needs_module_probe(&bots) {
            for spec in &crate::satori_module::SPECS {
                let state = modules
                    .get(spec.id)
                    .cloned()
                    .unwrap_or_else(|| ModuleState {
                        readable: false,
                        ..Default::default()
                    });
                snapshots.push(state.snapshot(spec, error.as_deref()));
            }
        }
        let mut configs = Vec::new();
        for bot in &bots {
            if !bot.enabled || bot.protocol != "satori" {
                continue;
            }
            let url = bot.url.trim();
            if url.is_empty() {
                let Some(module_id) = bot
                    .module
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                else {
                    continue;
                };
                let Some(spec) = known_module(module_id) else {
                    continue;
                };
                let Some(state) = modules.get(spec.id) else {
                    continue;
                };
                if !state.available() {
                    continue;
                }
                let endpoint = state.endpoint(spec);
                let token = if !bot.token.trim().is_empty() {
                    bot.token.trim().to_string()
                } else {
                    state.token.clone().unwrap_or_default()
                };
                configs.push(AdapterConfig {
                    id: bot.id.clone(),
                    endpoint,
                    token,
                });
            } else {
                configs.push(AdapterConfig {
                    id: bot.id.clone(),
                    endpoint: url.trim_end_matches('/').to_string(),
                    token: bot.token.trim().to_string(),
                });
            }
        }
        (configs, snapshots, error)
    }

    async fn resolve_and_store(self: &Arc<Self>, app: &Arc<App>) -> Vec<AdapterConfig> {
        let (configs, snapshots, error) = Self::compute_configs(app).await;
        *self.resolved.write().unwrap_or_else(|e| e.into_inner()) = configs.clone();
        *self
            .module_snapshots
            .write()
            .unwrap_or_else(|e| e.into_inner()) = snapshots;
        *self.module_error.write().unwrap_or_else(|e| e.into_inner()) = error;
        configs
    }

    fn sink(app: &Arc<App>) -> Arc<dyn EventSink> {
        let app = app.clone();
        Arc::new(move |event: InboundEvent| app.submit_event(event))
    }

    pub async fn start(self: &Arc<Self>, app: &Arc<App>) {
        let configs = self.resolve_and_store(app).await;
        self.hub.start(configs, Self::sink(app));
        self.ensure_watcher(app);
    }

    pub async fn restart(self: &Arc<Self>, app: &Arc<App>) {
        let configs = self.resolve_and_store(app).await;
        self.hub.restart(configs, Self::sink(app));
        self.ensure_watcher(app);
        self.wake.notify_one();
    }

    /// 模块热联动：只在本机模块账号离线时按退避重新读取端口/令牌；已在线时不打扰 su，
    /// 模块重启或令牌变化导致掉线后会立即发现新值并只重启有变化的连接。
    fn ensure_watcher(self: &Arc<Self>, app: &Arc<App>) {
        if self.watcher_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let manager = self.clone();
        let app = app.clone();
        tokio::spawn(async move {
            let mut delay = 2u64;
            loop {
                if app.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
                    _ = manager.wake.notified() => { delay = 2; continue; }
                }
                if app.shutdown.load(Ordering::Relaxed) {
                    break;
                }
                let bots = Self::bots(&app);
                let module_bots: Vec<BotConfig> = bots
                    .into_iter()
                    .filter(|bot| {
                        bot.enabled
                            && bot.protocol == "satori"
                            && bot.url.trim().is_empty()
                            && bot
                                .module
                                .as_deref()
                                .is_some_and(|m| known_module(m).is_some())
                    })
                    .collect();
                if module_bots.is_empty() {
                    delay = 15;
                    continue;
                }
                let current = manager
                    .resolved
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let conns = manager.hub.connections();
                let needs_resolve = module_bots.iter().any(|bot| {
                    let endpoint = current
                        .iter()
                        .find(|cfg| cfg.id == bot.id)
                        .map(|cfg| cfg.endpoint.trim_end_matches('/').to_string());
                    match endpoint {
                        None => true,
                        Some(endpoint) => !conns.iter().any(|conn| {
                            conn.available() && conn.endpoint.trim_end_matches('/') == endpoint
                        }),
                    }
                });
                if !needs_resolve {
                    delay = 20;
                    continue;
                }
                let (next, snapshots, error) = Self::compute_configs(&app).await;
                let changed = next.len() != current.len()
                    || next.iter().zip(current.iter()).any(|(a, b)| {
                        a.id != b.id || a.endpoint != b.endpoint || a.token != b.token
                    });
                *manager.resolved.write().unwrap_or_else(|e| e.into_inner()) = next.clone();
                *manager
                    .module_snapshots
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = snapshots;
                *manager
                    .module_error
                    .write()
                    .unwrap_or_else(|e| e.into_inner()) = error;
                if changed {
                    manager.hub.restart(next, Self::sink(&app));
                    delay = 2;
                } else {
                    delay = (delay * 2).min(30);
                }
            }
        });
    }

    pub fn module_status_json(&self) -> Value {
        json!({
            "modules": self.module_snapshots(),
            "error": self.module_probe_error(),
        })
    }

    pub fn snapshot(&self) -> Value {
        self.hub.snapshot()
    }

    pub fn connections(&self) -> Vec<ConnectionSnapshot> {
        self.hub.connections()
    }

    pub fn lookup_connection(&self, login_id: &str) -> Option<ConnectionSnapshot> {
        self.hub.lookup_connection(login_id)
    }

    pub fn resolve_connection(
        &self,
        platform: &str,
        adapter: &str,
        login_id: &str,
    ) -> Result<ConnectionSnapshot, (&'static str, String)> {
        self.hub.resolve_connection(platform, adapter, login_id)
    }

    pub async fn call_api(
        &self,
        login_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, SatoriError> {
        self.hub.call_api(login_id, method, params).await
    }

    pub async fn call_api_timeout(
        &self,
        login_id: &str,
        method: &str,
        params: Value,
        timeout_secs: u64,
    ) -> Result<Value, SatoriError> {
        self.hub
            .call_api_timeout(login_id, method, params, timeout_secs)
            .await
    }

    pub async fn list_messages_page(
        &self,
        login_id: &str,
        channel_id: &str,
        limit: u32,
        next: Option<&str>,
        timeout_secs: u64,
    ) -> Result<(Vec<Value>, Option<String>), SatoriError> {
        self.hub
            .list_messages_page(login_id, channel_id, limit, next, timeout_secs)
            .await
    }

    pub async fn get_message(
        &self,
        login_id: &str,
        channel_id: &str,
        message_id: &str,
    ) -> Result<Option<Value>, SatoriError> {
        self.hub.get_message(login_id, channel_id, message_id).await
    }

    pub async fn upload_file(
        &self,
        login_id: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<String, SatoriError> {
        self.hub.upload_file(login_id, name, mime, bytes).await
    }

    pub async fn upload_media_file(
        &self,
        login_id: &str,
        path: &std::path::Path,
        name: &str,
        mime: &str,
    ) -> Result<MediaRef, SatoriError> {
        self.hub.upload_media_file(login_id, path, name, mime).await
    }

    pub async fn upload_media_bytes(
        &self,
        login_id: &str,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<MediaRef, SatoriError> {
        self.hub
            .upload_media_bytes(login_id, name, mime, bytes)
            .await
    }

    pub async fn send(
        &self,
        grant: &Grant,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Vec<String>, SatoriError> {
        self.hub
            .send_plain(
                &grant.login_id,
                channel_id,
                group_id,
                user_id,
                text,
                reply_to,
                idempotency_key,
            )
            .await
    }

    pub async fn send_content(
        &self,
        login_id: &str,
        channel_id: &str,
        group_id: Option<&str>,
        user_id: Option<&str>,
        content: &str,
        reply_to: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Vec<String>, SatoriError> {
        self.hub
            .send_message(
                login_id,
                channel_id,
                group_id,
                user_id,
                content,
                reply_to,
                idempotency_key,
            )
            .await
    }
}
