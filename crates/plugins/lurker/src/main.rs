mod cmd;
mod core;
mod panel;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Value, json};

struct Lurker;

#[async_trait::async_trait]
impl Plugin for Lurker {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("lurker manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        core::register_existing_ticks(ctx).await;
        cmd::recover_interrupted(ctx).await;
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = core::load_config(ctx);
        if !cfg.enabled {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            core::register_existing_ticks(ctx).await;
            core::watch_tick(ctx).await;
            cmd::notify_interrupted(ctx, &cfg).await;
            let msgs = cmd::auto_run(
                ctx,
                &cfg,
                false,
                None,
                Some(&event.login_id),
                Some(&event.platform),
            )
            .await;
            if !msgs.is_empty() {
                ctx.log("info", &format!("lurker auto: {}", msgs.join("; ")));
            }
            let escalated = cmd::escalate_due(ctx, &cfg).await;
            if !escalated.is_empty() {
                ctx.log(
                    "info",
                    &format!("lurker escalate: {}", escalated.join("; ")),
                );
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        if !event.login_id.is_empty() {
            core::ensure_tick(ctx, &event.login_id, &event.platform).await;
        }
        if event.command.is_none() {
            if cmd::answer_plain(ctx, &event, &event.text).await {
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            return EventResult::default();
        }
        let Some(command) = event.command.as_ref() else {
            return EventResult::default();
        };
        if command.name != "潜水" && command.used != "潜水清理" {
            return EventResult::default();
        }
        let prefix = command
            .prefix
            .clone()
            .or_else(|| {
                ctx.instance_info()
                    .get("prefixes")
                    .and_then(Value::as_array)
                    .and_then(|a| a.first())
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "!".into());
        let replies = cmd::run(ctx, &event, &cfg, &command.args, &prefix).await;
        for reply in replies {
            if !reply.trim().is_empty() {
                if let Err(error) = ctx.send_text(&reply).await {
                    ctx.log("error", &format!("lurker reply failed: {error}"));
                    break;
                }
            }
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_job(
        &self,
        ctx: &PluginContext,
        job: acumen_sdk::JobEnvelope,
    ) -> Result<Value, ProtoError> {
        if job.kind == "kick_run" {
            return cmd::run_kick_job(ctx, &job).await;
        }
        Ok(json!({"skipped": true, "kind": job.kind}))
    }

    async fn on_config_changed(&self, ctx: &PluginContext, _config: Value) {
        core::register_existing_ticks(ctx).await;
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
    acumen_sdk::run(Lurker);
}
