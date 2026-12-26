//! 规模与路由验收用的通用探针插件：清单从安装包的 manifest.json 读取，
//! 同一个二进制可套不同清单打包成任意数量的独立功能包。
use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::Value;
use std::io::Write;
use std::time::Duration;

struct Probe;

fn config_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn config_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}

#[async_trait::async_trait]
impl Plugin for Probe {
    fn manifest(&self) -> Manifest {
        // 优先读宿主传入的 ACUMEN_PACKAGE_DIR，兼容旧名 ACUMEN2_PACKAGE_DIR。
        let dir = std::env::var("ACUMEN_PACKAGE_DIR")
            .or_else(|_| std::env::var("ACUMEN2_PACKAGE_DIR"))
            .ok()
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::env::current_exe()
                    .expect("current exe")
                    .parent()
                    .and_then(|p| p.parent())
                    .expect("package dir")
                    .to_path_buf()
            });
        let text =
            std::fs::read_to_string(dir.join("manifest.json")).expect("read package manifest");
        serde_json::from_str(&text).expect("parse package manifest")
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        let sleep_ms = config_u64(&cfg, "sleep_ms", 0);
        if sleep_ms > 0 {
            tokio::time::sleep(Duration::from_millis(sleep_ms)).await;
        }
        if config_bool(&cfg, "trace", false) {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("trace.log")
            {
                let line = format!(
                    "{} {} {}\n",
                    event.topic,
                    event.event_id,
                    event
                        .command
                        .as_ref()
                        .map(|c| c.name.as_str())
                        .unwrap_or("-")
                );
                let _ = file.write_all(line.as_bytes());
            }
        }
        let rewrite_from = cfg
            .get("rewrite_from")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !rewrite_from.is_empty() && event.text.contains(rewrite_from) {
            let to = cfg.get("rewrite_to").and_then(Value::as_str).unwrap_or("");
            if !to.is_empty() {
                return EventResult {
                    action: EventAction::Continue,
                    rewrite_text: Some(to.to_string()),
                };
            }
        }
        if let Some(cmd) = event.command.as_ref() {
            if config_bool(&cfg, "queries", false) && cmd.args.trim() == "queries" {
                let history = ctx
                    .history_query(serde_json::json!({"limit": 200}))
                    .await
                    .unwrap_or_else(|e| serde_json::json!({"error": e.to_string()}));
                let stats = ctx
                    .stats_query(serde_json::json!({"limit": 50}))
                    .await
                    .unwrap_or_else(|e| serde_json::json!({"error": e.to_string()}));
                let activity = ctx
                    .call("activity_query", serde_json::json!({}))
                    .await
                    .unwrap_or_else(|e| serde_json::json!({"error": e.to_string()}));
                let corpus = ctx
                    .call("text_corpus", serde_json::json!({"limit": 200}))
                    .await
                    .unwrap_or_else(|e| serde_json::json!({"error": e.to_string()}));
                let out = serde_json::json!({"history": history, "stats": stats, "activity": activity, "corpus": corpus});
                let _ = ctx
                    .send_text(&serde_json::to_string(&out).unwrap_or_default())
                    .await;
                return EventResult {
                    action: EventAction::Consume,
                    rewrite_text: None,
                };
            }
            if config_bool(&cfg, "reply", true) {
                let text = cmd.args.trim();
                if !text.is_empty() {
                    let _ = ctx.send_text(text).await;
                }
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        EventResult::default()
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        let cfg = ctx.config();
        if config_bool(&cfg, "trace", false) {
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("notify.log")
            {
                let line = format!(
                    "{} {}\n",
                    event,
                    data.get("receipt_id")
                        .and_then(Value::as_str)
                        .unwrap_or("-")
                );
                let _ = file.write_all(line.as_bytes());
            }
        }
    }
}

fn main() {
    acumen_sdk::run(Probe);
}
