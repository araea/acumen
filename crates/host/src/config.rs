use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    pub instance_name: String,
    pub command_prefix: Vec<String>,
    pub bots: Vec<BotConfig>,
    pub global_filter: GlobalFilter,
    pub channels: HashMap<String, ChannelPolicy>,
    pub plugins: toml::Table,
    pub console: ConsoleConfig,
    pub update: UpdateConfig,
    #[serde(flatten)]
    pub extra: toml::Table,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            instance_name: "知微".into(),
            command_prefix: vec!["/".into()],
            bots: vec![],
            global_filter: GlobalFilter::default(),
            channels: HashMap::new(),
            plugins: toml::Table::new(),
            console: ConsoleConfig::default(),
            update: UpdateConfig::default(),
            extra: toml::Table::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BotConfig {
    pub id: String,
    pub enabled: bool,
    pub protocol: String,
    pub url: String,
    pub token: String,
    pub module: Option<String>,
}

impl Default for BotConfig {
    fn default() -> Self {
        Self { id: "satori".into(), enabled: true, protocol: "satori".into(), url: String::new(), token: String::new(), module: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct GlobalFilter {
    pub enable_blacklist: bool,
    pub blacklist: Vec<String>,
    pub enable_whitelist: bool,
    pub whitelist: Vec<String>,
}

impl GlobalFilter {
    pub fn allows(&self, group_id: &str) -> bool {
        let listed = |list: &[String]| list.iter().any(|id| id == group_id);
        if self.enable_whitelist {
            listed(&self.whitelist)
        } else if self.enable_blacklist {
            !listed(&self.blacklist)
        } else {
            true
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChannelPolicy {
    pub white: Vec<String>,
    pub black: Vec<String>,
}

impl ChannelPolicy {
    pub fn allows_any<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> bool {
        let ids: Vec<&str> = ids.into_iter().collect();
        if self.black.iter().any(|b| ids.contains(&b.as_str())) {
            return false;
        }
        self.white.is_empty() || self.white.iter().any(|w| ids.contains(&w.as_str()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConsoleConfig {
    pub enabled: bool,
    pub bind: String,
    pub port: u16,
    pub token: String,
    pub dev_assets: Option<String>,
}

impl Default for ConsoleConfig {
    fn default() -> Self {
        Self { enabled: true, bind: "127.0.0.1".into(), port: 7802, token: String::new(), dev_assets: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateConfig {
    pub repositories: Vec<String>,
    pub channel: String,
    pub auto: bool,
    pub window_start: String,
    pub window_end: String,
    pub jitter_seconds: u64,
    pub check_interval_minutes: u64,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            repositories: vec![],
            channel: "stable".into(),
            auto: false,
            window_start: "03:00".into(),
            window_end: "05:00".into(),
            jitter_seconds: 900,
            check_interval_minutes: 360,
        }
    }
}

impl HostConfig {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("read config: {e}"))?;
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        toml::from_str::<HostConfig>(&text).map_err(|e| format!("parse config: {e}"))
    }

    pub fn save(&self, path: &std::path::Path) -> Result<(), String> {
        let text = toml::to_string_pretty(self).map_err(|e| format!("serialize config: {e}"))?;
        toml::from_str::<HostConfig>(&text).map_err(|e| format!("config round-trip validation failed: {e}"))?;
        crate::util::atomic_write(path, text.as_bytes(), 0o600).map_err(|e| format!("write config: {e}"))
    }

    pub fn plugin_table(&self, id: &str) -> toml::Table {
        self.plugins.get(id).and_then(toml::Value::as_table).cloned().unwrap_or_default()
    }

    pub fn plugin_enabled(&self, id: &str) -> bool {
        self.plugins
            .get(id)
            .and_then(|v| v.get("enabled"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_plugin_config(&mut self, id: &str, table: toml::Table) {
        self.plugins.insert(id.to_string(), toml::Value::Table(table));
    }

    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        let mut table = self.plugin_table(id);
        table.insert("enabled".to_string(), toml::Value::Boolean(enabled));
        self.set_plugin_config(id, table);
    }
}
