#![recursion_limit = "256"]

mod card;
mod commands;
mod config;
mod directory;
mod engine;
mod merge_pdf;
mod pack;
mod panel;
mod paper;
mod paper_index;
mod pdf;
mod report;
mod site;
mod state;
mod status;
mod util;
mod watermark;
mod wechat;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext};
use config::Config;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicI64, Ordering};

static SCHEDULED_EVERY: AtomicI64 = AtomicI64::new(0);

struct Gles;

async fn schedule_watch(ctx: &PluginContext, cfg: &Config) -> Result<(), ProtoError> {
    let targets = cfg.all_targets();
    let Some(target) = targets.first() else {
        let _ = ctx.schedule_cancel("watch").await;
        return Ok(());
    };
    let (channel, group, _user) = wechat::parse_target(target);
    if channel.is_empty() {
        return Ok(());
    }
    let every = cfg.poll_seconds.clamp(5, 600) as u64;
    let login_id = wechat::resolve_wechat_login(ctx).await.ok().flatten();
    let mut params = json!({
        "id": "watch",
        "every_seconds": every,
        "channel_id": channel,
        "group_id": group,
        "platform": "wechat",
        "payload": {"phase": "watch"},
    });
    if let Some(login_id) = login_id {
        params["login_id"] = json!(login_id);
    }
    if let Err(error) = ctx.call_timeout("schedule_set", params, 8000).await {
        ctx.log(
            "error",
            &format!("gles schedule watch failed: {}", error.message),
        );
        return Err(error);
    }
    SCHEDULED_EVERY.store(every as i64, Ordering::Relaxed);
    Ok(())
}

async fn maybe_reschedule(ctx: &PluginContext, cfg: &Config) {
    let want = cfg.poll_seconds.clamp(5, 600);
    if SCHEDULED_EVERY.load(Ordering::Relaxed) != want {
        let _ = schedule_watch(ctx, cfg).await;
    }
}

async fn has_live_wechat(ctx: &PluginContext) -> bool {
    match wechat::resolve_wechat_login(ctx).await {
        Ok(Some(_)) => true,
        _ => false,
    }
}

#[async_trait::async_trait]
impl Plugin for Gles {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("gles manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled || cfg.all_targets().is_empty() || cfg.access_token.trim().is_empty() {
            let _ = ctx.schedule_cancel("watch").await;
            SCHEDULED_EVERY.store(0, Ordering::Relaxed);
            return Ok(());
        }
        schedule_watch(ctx, &cfg).await?;
        Ok(())
    }

    async fn on_config_changed(&self, ctx: &PluginContext, _config: Value) {
        let cfg = Config::from_value(&ctx.config());
        SCHEDULED_EVERY.store(0, Ordering::Relaxed);
        if !cfg.enabled || cfg.all_targets().is_empty() || cfg.access_token.trim().is_empty() {
            let _ = ctx.schedule_cancel("watch").await;
        } else if let Err(error) = schedule_watch(ctx, &cfg).await {
            ctx.log(
                "warn",
                &format!("gles reschedule failed: {}", error.message),
            );
        }
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = Config::from_value(&ctx.config());
        if !cfg.enabled {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            maybe_reschedule(ctx, &cfg).await;
            if cfg.all_targets().is_empty() {
                return EventResult::default();
            }
            let opts = json!({"op_key": "tick", "deadline_ms": 300_000, "max_attempts": 1});
            if let Err(error) = ctx.submit_job("tick", json!({}), opts).await {
                if error.code != "overloaded" {
                    ctx.log(
                        "warn",
                        &format!("gles tick job submit failed: {}", error.message),
                    );
                }
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        let Some(command) = event.command.as_ref() else {
            return EventResult::default();
        };
        let is_gles = matches!(
            command.name.as_str(),
            "排序统计"
                | "排序汇总"
                | "排序状态"
                | "排序自检"
                | "排序绑定"
                | "排序认领"
                | "排序打印"
                | "排序合并"
                | "排序打包"
        );
        if !is_gles {
            return EventResult::default();
        }
        if event.platform != "wechat" && has_live_wechat(ctx).await {
            return EventResult::default();
        }
        let is_bind = matches!(command.name.as_str(), "排序绑定" | "排序认领");
        if !is_bind && !cfg.commands_anywhere() {
            let session = event
                .group_id
                .clone()
                .filter(|s| !s.is_empty())
                .or_else(|| Some(event.user_id.clone()).filter(|s| !s.is_empty()))
                .unwrap_or_else(|| event.channel_id.clone());
            let allowed = cfg.routes().iter().any(|route| {
                let target = route
                    .target
                    .trim()
                    .strip_prefix("group:")
                    .or_else(|| route.target.trim().strip_prefix("user:"))
                    .unwrap_or(route.target.trim());
                target == session
            });
            if !allowed {
                ctx.log(
                    "info",
                    &format!("gles command ignored: session {session} not in routes"),
                );
                return EventResult::default();
            }
        }
        let payload = json!({
            "name": command.name,
            "args": command.args,
            "used": command.used,
            "prefix": command.prefix,
            "channel_id": event.channel_id,
            "group_id": event.group_id,
            "user_id": event.user_id,
            "message_id": event.message_id,
            "event_id": event.event_id,
            "actor": event.actor,
            "platform": event.platform,
        });
        let seed = if event.message_id.is_empty() {
            event.event_id.clone()
        } else {
            format!("{}:{}", event.message_id, event.event_id)
        };
        let opts = json!({
            "dedupe_key": format!("cmd:{}", util::md5_hex(seed.as_bytes())),
            "deadline_ms": 900_000,
            "max_attempts": 1,
            "priority": 5,
        });
        if let Err(error) = ctx.submit_job("command", payload, opts).await {
            ctx.log(
                "warn",
                &format!("gles command job submit failed: {}", error.message),
            );
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {
        let cfg = Config::from_value(&ctx.config());
        match job.kind.as_str() {
            "tick" => {
                if !cfg.enabled || cfg.all_targets().is_empty() {
                    return Ok(json!({"ok": true, "skipped": "disabled"}));
                }
                match engine::tick(ctx, &cfg, false).await {
                    Ok(report) => Ok(report.to_value()),
                    Err(error) => Ok(json!({"ok": false, "errors": [error]})),
                }
            }
            "drain" => Ok(engine::run_drain_job(ctx).await),
            "command" => commands::run_command_job(ctx, &job.payload).await,
            other => Err(ProtoError::new(
                "unsupported",
                format!("unknown gles job kind {other}"),
            )),
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "gles_console" && panel != "gles_panel" {
            return Ok(json!({}));
        }
        let cfg = Config::from_value(&ctx.config());
        Ok(panel::overview(ctx, &cfg).await)
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        let cfg = Config::from_value(&ctx.config());
        panel::action(ctx, panel, action, params, &cfg).await
    }
}

fn main() {
    acumen_sdk::run(Gles);
}
