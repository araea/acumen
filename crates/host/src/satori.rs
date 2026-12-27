//! 宿主侧 Satori 适配器边界封装：连接配置、日志与事件总线接线。
//!
//! 连接生命周期、平台描述、事件归一与发送实现都在 `acumen-adapter` crate；
//! 本模块不再包含任何平台猜测或协议细节。
#![allow(clippy::result_large_err, clippy::too_many_arguments, dead_code)]

use crate::app::App;
use crate::config::BotConfig;
use acumen_adapter::{AdapterConfig, AdapterHub, ConnectionSnapshot, EventSink, InboundEvent};
use acumen_auth::Grant;
use acumen_contract::AdapterError;
use serde_json::Value;
use std::sync::Arc;

pub use acumen_adapter::parse_content;
pub type SatoriError = AdapterError;
pub type Connection = ConnectionSnapshot;
pub use acumen_contract::{Capability, MediaRef};

pub struct SatoriManager {
    hub: Arc<AdapterHub>,
}

impl SatoriManager {
    pub fn new() -> Self {
        Self {
            hub: AdapterHub::new(Arc::new(|line| eprintln!("{line}"))),
        }
    }

    pub fn with_log(log: Arc<dyn Fn(String) + Send + Sync>) -> Self {
        Self {
            hub: AdapterHub::new(log),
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

    fn adapter_configs(app: &App) -> Vec<AdapterConfig> {
        app.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .bots
            .iter()
            .filter(|bot: &&BotConfig| {
                bot.enabled && bot.protocol == "satori" && !bot.url.trim().is_empty()
            })
            .map(|bot| AdapterConfig {
                id: bot.id.clone(),
                endpoint: bot.url.clone(),
                token: bot.token.clone(),
            })
            .collect()
    }

    fn sink(app: &Arc<App>) -> Arc<dyn EventSink> {
        let app = app.clone();
        Arc::new(move |event: InboundEvent| app.submit_event(event))
    }

    pub fn start(self: &Arc<Self>, app: &Arc<App>) {
        let configs = Self::adapter_configs(app);
        self.hub.start(configs, Self::sink(app));
    }

    pub fn restart(self: &Arc<Self>, app: &Arc<App>) {
        let configs = Self::adapter_configs(app);
        self.hub.restart(configs, Self::sink(app));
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
