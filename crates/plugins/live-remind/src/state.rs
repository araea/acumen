use crate::config::Config;
use acumen_sdk::PluginContext;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub const TICK_SECONDS: u64 = 15;
pub const MIN_POLL_SECONDS: u64 = 30;

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct RoomState {
    pub confirmed: bool,
    pub pending: Option<bool>,
    pub at: i64,
    pub nickname: Option<String>,
    pub title: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Notice {
    pub id: String,
    pub rid: String,
    pub live: bool,
    pub text: String,
    pub groups: Vec<String>,
    pub phone: bool,
    pub sent_groups: Vec<String>,
    pub phone_done: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct State {
    pub last_poll: i64,
    pub seq: u64,
    pub rooms: BTreeMap<String, RoomState>,
    pub notices: Vec<Notice>,
}

pub async fn load_state(ctx: &PluginContext) -> State {
    match ctx.kv_get("state").await {
        Ok(Some(v)) => serde_json::from_value(v).unwrap_or_default(),
        _ => State::default(),
    }
}

pub async fn save_state(ctx: &PluginContext, state: &State) {
    if let Err(error) = ctx
        .kv_set("state", serde_json::to_value(state).unwrap_or(Value::Null))
        .await
    {
        ctx.log("error", &format!("live_remind save state failed: {error}"));
    }
}

pub fn unique_rids(cfg: &Config) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for target in &cfg.targets {
        for streamer in &target.streamers {
            let rid = streamer.rid.trim().to_string();
            if !rid.is_empty() && !out.contains(&rid) {
                out.push(rid);
            }
        }
    }
    out
}

pub async fn ensure_schedule(ctx: &PluginContext, cfg: &Config) {
    let Some(anchor) = cfg.targets.iter().find_map(|t| {
        let g = t.group.trim();
        if g.is_empty() {
            None
        } else {
            Some(g.to_string())
        }
    }) else {
        let _ = ctx.schedule_cancel("tick").await;
        return;
    };
    let hint = cfg.platform_hint();
    let target = match crate::config::live_target(&anchor, &hint) {
        Ok(t) => t,
        Err(error) => {
            ctx.log(
                "warn",
                &format!("live_remind target {anchor} invalid: {error}"),
            );
            return;
        }
    };
    match ctx
        .schedule_set_target("tick", TICK_SECONDS, &target, json!({"kind": "live_tick"}))
        .await
    {
        Ok(_) => ctx.log(
            "info",
            &format!(
                "live_remind schedule registered every {}s anchor {}",
                TICK_SECONDS, anchor
            ),
        ),
        Err(error) => ctx.log("warn", &format!("live_remind schedule failed: {error}")),
    }
}
