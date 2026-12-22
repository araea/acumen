mod config;
mod panel;
mod probe;
mod state;
mod tick;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::Value;

struct LiveRemind;

#[async_trait::async_trait]
impl Plugin for LiveRemind {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("live_remind manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let cfg = state::effective_config(ctx).await;
        state::ensure_schedule(ctx, &cfg).await;
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic == "schedule.tick" {
            let cfg = state::effective_config(ctx).await;
            let result = tick::run_tick(ctx, &cfg, false).await;
            ctx.log("info", &format!("live_remind tick: {result}"));
            return EventResult { action: EventAction::Consume, rewrite_text: None };
        }
        EventResult::default()
    }

    async fn on_panel_view(&self, ctx: &PluginContext, panel: &str, params: Value) -> Result<Value, ProtoError> {
        panel::view(ctx, panel, params).await
    }

    async fn on_panel_action(&self, ctx: &PluginContext, panel: &str, action: &str, params: Value) -> Result<Value, ProtoError> {
        panel::action(ctx, panel, action, params).await
    }
}

fn main() {
    acumen_sdk::run(LiveRemind);
}
