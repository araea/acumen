use acumen_sdk::Target as SendTarget;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 直播提醒目标：显式写成 `平台:group:群号`（或带 |login_id）；裸群号仅在配置里已有明确平台时补全。
pub fn live_target(group: &str, default_platform: &str) -> Result<SendTarget, String> {
    SendTarget::parse(group, default_platform, "group")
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
            enabled: false,
            poll_seconds: 60,
            phone_notifications: false,
            targets: Vec::new(),
            start_text: "开播了 {name}".into(),
            end_text: "下播了 {name}".into(),
            api_base: "https://live.douyin.com".into(),
        }
    }
}

impl Config {
    pub fn from_value(v: &Value) -> Self {
        // 逐字段解析：单个字段（如 targets）格式有误只忽略该项，绝不把整份配置回退成默认值。
        let mut cfg = Config::default();
        cfg.enabled = v
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(cfg.enabled);
        cfg.poll_seconds = v
            .get("poll_seconds")
            .and_then(Value::as_u64)
            .unwrap_or(cfg.poll_seconds);
        cfg.phone_notifications = v
            .get("phone_notifications")
            .and_then(Value::as_bool)
            .unwrap_or(cfg.phone_notifications);
        if let Some(items) = v.get("targets").and_then(Value::as_array) {
            let mut targets = Vec::new();
            for item in items {
                if let Some(group) = item.as_str() {
                    let g = group.trim();
                    if !g.is_empty() {
                        targets.push(Target {
                            group: g.to_string(),
                            streamers: Vec::new(),
                        });
                    }
                } else if let Ok(t) = serde_json::from_value::<Target>(item.clone()) {
                    targets.push(t);
                }
            }
            cfg.targets = targets;
        }
        if let Some(s) = v.get("start_text").and_then(Value::as_str) {
            cfg.start_text = s.to_string();
        }
        if let Some(s) = v.get("end_text").and_then(Value::as_str) {
            cfg.end_text = s.to_string();
        }
        if let Some(s) = v.get("api_base").and_then(Value::as_str) {
            cfg.api_base = s.to_string();
        }
        if cfg.start_text.trim().is_empty() {
            cfg.start_text = "开播了 {name}".into();
        }
        if cfg.end_text.trim().is_empty() {
            cfg.end_text = "下播了 {name}".into();
        }
        if cfg.api_base.trim().is_empty() {
            cfg.api_base = "https://live.douyin.com".into();
        }
        cfg.api_base = cfg.api_base.trim_end_matches('/').to_string();
        cfg
    }

    pub fn platform_hint(&self) -> String {
        self.targets
            .iter()
            .find_map(|target| {
                SendTarget::parse(target.group.trim(), "", "group")
                    .ok()
                    .map(|parsed| parsed.platform)
            })
            .unwrap_or_default()
    }

    pub fn rendered(&self, template: &str, name: &str, rid: &str) -> String {
        let display = if name.trim().is_empty() { rid } else { name };
        template.replace("{name}", display)
    }
}
