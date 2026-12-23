use serde::{Deserialize, Serialize};
use acumen_sdk::Target as SendTarget;
use serde_json::Value;

/// 直播提醒目标：显式平台+群（旧配置默认 QQ 群 red）。
pub fn live_target(group: &str) -> SendTarget {
    SendTarget::parse(group, "red", "group")
        .unwrap_or_else(|_| SendTarget { platform: "red".into(), login_id: String::new(), kind: "group".into(), channel_id: group.to_string() })
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Streamer {
    pub name: String,
    pub rid: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Target {
    pub group: String,
    pub streamers: Vec<Streamer>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub poll_seconds: u64,
    pub phone_notifications: bool,
    pub targets: Vec<Target>,
    pub start_text: String,
    pub end_text: String,
    pub api_base: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false, poll_seconds: 60, phone_notifications: false, targets: Vec::new(),
            start_text: "开播了 {name}".into(), end_text: "下播了 {name}".into(),
            api_base: "https://live.douyin.com".into(),
        }
    }
}

impl Config {
    pub fn from_value(v: &Value) -> Self {
        let mut cfg: Config = serde_json::from_value(v.clone()).unwrap_or_default();
        if cfg.start_text.trim().is_empty() { cfg.start_text = "开播了 {name}".into(); }
        if cfg.end_text.trim().is_empty() { cfg.end_text = "下播了 {name}".into(); }
        if cfg.api_base.trim().is_empty() { cfg.api_base = "https://live.douyin.com".into(); }
        cfg.api_base = cfg.api_base.trim_end_matches('/').to_string();
        cfg
    }

    pub fn rendered(&self, template: &str, name: &str, rid: &str) -> String {
        let display = if name.trim().is_empty() { rid } else { name };
        template.replace("{name}", display)
    }
}
