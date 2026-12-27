#![allow(dead_code)]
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
        Self {
            id: "satori".into(),
            enabled: true,
            protocol: "satori".into(),
            url: String::new(),
            token: String::new(),
            module: None,
        }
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
        self.allows_target("", group_id)
    }

    /// 群聊过滤：既兼容旧的裸群号，也接受界面写入的 `平台:group:群号` 目标串。
    pub fn allows_target(&self, platform: &str, group_id: &str) -> bool {
        let listed = |list: &[String]| {
            list.iter()
                .any(|id| scope_entry_matches(id, platform, true, &[group_id]))
        };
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
        if self
            .black
            .iter()
            .any(|b| scope_entry_matches(b, "", true, &ids))
        {
            return false;
        }
        self.white.is_empty()
            || self
                .white
                .iter()
                .any(|w| scope_entry_matches(w, "", true, &ids))
    }

    pub fn allows_scoped(&self, platform: &str, is_group: bool, ids: &[&str]) -> bool {
        if self
            .black
            .iter()
            .any(|b| scope_entry_matches(b, platform, is_group, ids))
        {
            return false;
        }
        !is_group
            || self.white.is_empty()
            || self
                .white
                .iter()
                .any(|w| scope_entry_matches(w, platform, is_group, ids))
    }
}

/// 会话范围条目匹配：统一使用契约层平台目录归一名与类型，不再维护平台别名硬编码。
pub fn scope_entry_matches(entry: &str, platform: &str, is_group: bool, ids: &[&str]) -> bool {
    static CATALOG: std::sync::OnceLock<acumen_contract::PlatformCatalog> =
        std::sync::OnceLock::new();
    let catalog = CATALOG.get_or_init(acumen_contract::PlatformCatalog::new);
    acumen_contract::scope_entry_matches(entry, platform, is_group, ids, catalog)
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
        Self {
            enabled: true,
            bind: "127.0.0.1".into(),
            port: 7802,
            token: String::new(),
            dev_assets: None,
        }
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
            auto: true,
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
        toml::from_str::<HostConfig>(&text)
            .map_err(|e| format!("config round-trip validation failed: {e}"))?;
        crate::util::atomic_write(path, text.as_bytes(), 0o600)
            .map_err(|e| format!("write config: {e}"))
    }

    pub fn plugin_table(&self, id: &str) -> toml::Table {
        self.plugins
            .get(id)
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_default()
    }

    pub fn plugin_enabled(&self, id: &str) -> bool {
        self.plugins
            .get(id)
            .and_then(|v| v.get("enabled"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(true)
    }

    pub fn set_plugin_config(&mut self, id: &str, table: toml::Table) {
        self.plugins
            .insert(id.to_string(), toml::Value::Table(table));
    }

    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        let mut table = self.plugin_table(id);
        table.insert("enabled".to_string(), toml::Value::Boolean(enabled));
        self.set_plugin_config(id, table);
    }
}

#[cfg(test)]
mod scope_matching_tests {
    use super::*;

    #[test]
    fn qualified_scope_entries_match_platform_and_kind() {
        assert!(scope_entry_matches("red:group:123", "red", true, &["123"]));
        assert!(!scope_entry_matches(
            "wechat:group:123",
            "red",
            true,
            &["123"]
        ));
        assert!(scope_entry_matches(
            "wechat:group:456@chatroom",
            "wechat",
            true,
            &["456@chatroom"]
        ));
        assert!(scope_entry_matches(
            "wechat:private:wxid_a",
            "wechat",
            false,
            &["wxid_a"]
        ));
        assert!(!scope_entry_matches(
            "wechat:private:wxid_a",
            "wechat",
            true,
            &["wxid_a"]
        ));
        // 历史裸 ID 仍兼容所有平台
        assert!(scope_entry_matches("123", "wechat", true, &["123"]));
        assert!(scope_entry_matches("group:123", "", true, &["123"]));
    }

    #[test]
    fn global_filter_accepts_qualified_targets() {
        let gf = GlobalFilter {
            enable_blacklist: true,
            blacklist: vec!["wechat:group:999@chatroom".into(), "123".into()],
            ..Default::default()
        };
        assert!(!gf.allows_target("wechat", "999@chatroom"));
        assert!(!gf.allows_target("red", "123"));
        assert!(gf.allows_target("red", "999@chatroom"));
        assert!(!gf.allows_target("wechat", "123"));
    }

    #[test]
    fn channel_policy_whitelist_only_applies_to_groups() {
        let policy = ChannelPolicy {
            white: vec!["wechat:group:999@chatroom".into()],
            black: vec!["red:group:123".into()],
        };
        assert!(policy.allows_scoped("wechat", true, &["999@chatroom"]));
        assert!(!policy.allows_scoped("wechat", true, &["888@chatroom"]));
        assert!(policy.allows_scoped("red", false, &["wxid_x"]));
        assert!(!policy.allows_scoped("red", true, &["123"]));
    }
}
