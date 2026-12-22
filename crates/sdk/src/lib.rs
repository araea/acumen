pub mod host;
pub mod runtime;
pub mod types;

use acumen_proto::{Manifest, ProtoError};
use serde_json::Value;

pub use host::{HostClient, PluginContext};
pub use runtime::run;
pub use types::*;

#[async_trait::async_trait]
pub trait Plugin: Send + Sync + 'static {
    fn manifest(&self) -> Manifest;

    async fn on_init(&self, _ctx: &PluginContext) -> Result<(), ProtoError> {
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult;

    async fn on_notify(&self, _ctx: &PluginContext, _event: &str, _data: Value) {}

    async fn on_panel_action(
        &self,
        _ctx: &PluginContext,
        _panel: &str,
        _action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Err(ProtoError::new("unsupported", "panel actions not supported"))
    }

    async fn on_panel_view(
        &self,
        _ctx: &PluginContext,
        _panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Ok(serde_json::json!({}))
    }

    async fn on_service(
        &self,
        _ctx: &PluginContext,
        service: &str,
        method: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Err(ProtoError::new("unsupported", format!("service {service}.{method} not supported")))
    }
}
