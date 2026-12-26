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

    /// 宿主热更新插件配置后调用（可选）：用于重新登记定时任务等。
    async fn on_config_changed(&self, _ctx: &PluginContext, _config: Value) {}

    /// 后台任务（宿主已明确接收并持久化）；返回 { "ok": true, "result": ... } 或错误。
    async fn on_job(&self, _ctx: &PluginContext, _job: JobEnvelope) -> Result<Value, ProtoError> {
        Err(ProtoError::new(
            "unsupported",
            "background jobs not supported",
        ))
    }

    async fn on_panel_action(
        &self,
        _ctx: &PluginContext,
        _panel: &str,
        _action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        Err(ProtoError::new(
            "unsupported",
            "panel actions not supported",
        ))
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
        Err(ProtoError::new(
            "unsupported",
            format!("service {service}.{method} not supported"),
        ))
    }
}
