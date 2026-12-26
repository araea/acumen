mod answer;
mod cmd;
mod config;
mod gate;
mod match_rule;
mod model;
mod panel;
mod render;

pub use config::{Config, Limits};

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::Value;
use std::sync::OnceLock;

pub fn book_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

struct AutoReply;

#[async_trait::async_trait]
impl Plugin for AutoReply {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("autoreply manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let cfg = Config::from_value(&ctx.config());
        if let Some(cmd) = event.command.as_ref() {
            if cmd.name == "自动回复" || cmd.used == "答录" {
                if !cfg.enabled {
                    return EventResult::default();
                }
                let reply = cmd::run_manage(ctx, &event, &cfg, &cmd.args).await;
                if !reply.trim().is_empty() {
                    if let Err(error) = ctx.send_text(&reply).await {
                        ctx.log("error", &format!("autoreply command send failed: {error}"));
                    }
                }
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            if cmd.name == "问答" && cfg.menu && cmd.args.trim().is_empty() {
                if !cfg.enabled {
                    return EventResult::default();
                }
                let reply = cmd::run_menu(ctx, &event).await;
                if !reply.trim().is_empty() {
                    let _ = ctx.send_text(&reply).await;
                }
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
        }
        if answer::answer(ctx, &event, &cfg).await {
            EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            }
        } else {
            EventResult::default()
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        panel::view(ctx, panel, params).await
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        panel::action(ctx, panel, action, params).await
    }
}

fn main() {
    acumen_sdk::run(AutoReply);
}
