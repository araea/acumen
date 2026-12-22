use crate::plugins::ChannelConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use toml::Value;

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct AppConfig {
    /// 全局指令前缀（支持多个，如 ["/", "#"]）
    pub command_prefix: Vec<String>,

    /// 全局浏览器路径配置 (默认为空，即自动查找)
    pub browser_path: Option<String>,

    /// 全局频道过滤配置
    pub global_filter: GlobalFilterConfig,

    /// Bot 连接配置
    pub bots: Vec<BotConfig>,

    /// 各插件的群聊范围：键是插件名，值是白名单与黑名单。
    ///
    /// 与 [`global_filter`](Self::global_filter) 是两道独立、先后生效的门：全局先决定
    /// 「这台机器人收哪些群」，这里再决定「哪个插件在哪些群干活」。不写某一段就是
    /// 对所有群生效；判定口径与 [`ChannelConfig`] 一致（黑名单优先、白名单非空时只放行名单内）。
    ///
    /// 放在顶层而不是每个插件自己的表里，是因为想给一批插件配同一个群时，只有一处可改；
    /// 控制台的「设置 → 群聊范围」读写的也正是这一段。
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub channels: HashMap<String, ChannelConfig>,

    /// 插件配置
    #[serde(flatten)]
    pub plugins: HashMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct GlobalFilterConfig {
    pub enable_blacklist: bool,
    pub blacklist: Vec<String>,
    pub enable_whitelist: bool,
    pub whitelist: Vec<String>,
}

impl GlobalFilterConfig {
    /// 这个群是否放行。所有入口（收到的事件、定时推送、资讯推送）共用这一处判断，
    /// 口径只有一份：
    ///
    /// - 启用白名单：只放行名单内的群，空名单即全部拒绝，**不再看黑名单**；
    /// - 否则启用黑名单：名单内的群拒绝，其余放行；
    /// - 两个开关都关：全部放行。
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

impl AppConfig {
    /// 这个插件的群聊范围；没配过就是两张空名单（对所有群生效）。
    pub fn channel(&self, plugin: &str) -> Option<&ChannelConfig> {
        self.channels.get(plugin)
    }

    /// 几个 ID 里任意一个命中名单就算放行：QQ 频道的群号与子频道号不是一个时，
    /// 问的人把两样都递进来，名单里写哪个都认。
    pub fn channel_allows_any<'a>(
        &self,
        plugin: &str,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> bool {
        self.channel(plugin)
            .is_none_or(|policy| policy.allows_any(ids))
    }

    /// 私聊是否放行：没有群号，不受白名单约束；黑名单可以点名对方（频道 ID 或账号）。
    pub fn channel_allows_direct(&self, plugin: &str, ids: &[&str]) -> bool {
        self.channel(plugin)
            .is_none_or(|policy| policy.allows_direct(ids))
    }

    /// 卡片与截图用的浏览器：配置里写了就用它；没写时认 Termux 的 chromium-browser
    /// （安装时装的就是它），再没有才交给截图库自己去找。
    pub fn browser(&self) -> Option<String> {
        if let Some(path) = self
            .browser_path
            .as_deref()
            .filter(|p| !p.trim().is_empty())
        {
            return Some(path.to_string());
        }
        let prefix =
            std::env::var("PREFIX").unwrap_or_else(|_| "/data/data/com.termux/files/usr".into());
        let termux = format!("{prefix}/bin/chromium-browser");
        std::path::Path::new(&termux).exists().then_some(termux)
    }

    /// 原子写回配置文件，权限 0600（里面有口令与密钥）。
    pub async fn save(&self, path: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let toml_string = toml::to_string_pretty(self)?;
        crate::storage::write_atomic_private_async(path.into(), toml_string.into_bytes()).await?;
        Ok(())
    }
}

/// 把旧版写在各插件表里的 `[插件.channel]` 搬进顶层的 `[channels.插件]`。
///
/// 名单的含义、写法都没变，只是从每个插件自己的表挪到了同一张表里——想给一批插件
/// 配同一个群时，只有一处可看的。搬完把插件表里那一段删掉：新版的配置类型已经不认它，
/// 留着只会让 `/ctl show` 多出一段没人读的旧键。顶层已经写了同一个插件时以顶层为准。
/// 返回是否搬动了东西（搬了就落盘）。
pub fn migrate_channels(config: &mut AppConfig) -> bool {
    let mut moved = false;
    let mut adopted: Vec<(String, ChannelConfig)> = Vec::new();
    for (name, value) in &mut config.plugins {
        let Some(table) = value.as_table_mut() else {
            continue;
        };
        let Some(channel) = table.get("channel").cloned() else {
            continue;
        };
        // 先转换、校验，成功后才从原表删除；读不通时保留原字段，不能静默丢配置。
        let policy = match ChannelConfig::deserialize(channel) {
            Ok(policy) => policy,
            Err(error) => {
                crate::warn!(
                    target: "Config",
                    "旧版 [{name}.channel] 读不通，保留原字段待人工核对: {error}"
                );
                continue;
            }
        };
        table.remove("channel");
        moved = true;
        if config.channels.contains_key(name) {
            continue;
        }
        if !(policy.white.is_empty() && policy.black.is_empty()) {
            adopted.push((name.clone(), policy));
        }
    }
    for (name, policy) in adopted {
        config.channels.insert(name, policy);
    }
    moved
}

/// Normalize before registering plugins or filling defaults. The new table wins as a whole,
/// so an explicit [gles] with enabled=false can never revive the old collector.
pub fn migrate_gles(config: &mut AppConfig) -> bool {
    let old = config.plugins.remove("kanban_remind");
    let channel = config.channels.remove("kanban_remind");
    let mut changed = old.is_some() || channel.is_some();
    if let Some(old) = old {
        config.plugins.entry("gles".into()).or_insert(old);
    }
    if let Some(table) = config.plugins.get_mut("gles").and_then(Value::as_table_mut) {
        // 只丢掉旧版采集器的键。以前这里是一张「只保留白名单」的表：每次启动都会
        // 把 `subscriptions`、`summary_*`、`command_scope` 这些后来加的键也一并抹掉
        // （然后被 `fill_missing` 补回默认值），用户改过的推送目标与控制台没看到的
        // 筛选条件就是这么消失的。升级只清旧键，认不出的键一律留着。
        let before = table.len();
        table.retain(|k, _| {
            !matches!(
                k,
                "ledger_enabled"
                    | "trial_mode"
                    | "poll_seconds"
                    | "lookback_hours"
                    | "wifi_ssid"
                    | "wifi_bssid"
                    | "wifi_interface"
                    | "profile"
                    | "wms"
                    | "gateway"
            )
        });
        changed |= before != table.len();
    }
    changed
}

#[cfg(test)]
#[test]
fn gles_migration_adopts_legacy_or_prefers_the_whole_new_table() {
    let legacy = "[kanban_remind]\nenabled=true\npoll_seconds=180\nledger_enabled=true\n";
    let mut old: AppConfig = toml::from_str(legacy).unwrap();
    assert!(migrate_gles(&mut old));
    assert!(old.plugins["gles"].get("poll_seconds").is_none());
    assert!(!old.plugins.contains_key("kanban_remind"));
    assert!(!migrate_gles(&mut old));
    let mut both: AppConfig = toml::from_str(&format!("{legacy}[gles]\nenabled=false\n")).unwrap();
    assert!(migrate_gles(&mut both));
    assert_eq!(both.plugins.len(), 1);
    assert_eq!(both.plugins["gles"]["enabled"].as_bool(), Some(false));
    assert!(both.plugins["gles"].get("ledger_enabled").is_none());
    // 新版的订阅、卡片与指令范围不是旧采集器的键，迁移不该把它们抹掉。
    let mut current: AppConfig = toml::from_str(
        "[gles]\nsummary_scale = 3.0\ncommand_scope = \"routes\"\n[[gles.subscriptions]]\ntarget = \"wxid_x\"\n",
    )
    .unwrap();
    assert!(!migrate_gles(&mut current));
    assert_eq!(
        current.plugins["gles"]["summary_scale"].as_float(),
        Some(3.0)
    );
    assert_eq!(
        current.plugins["gles"]["command_scope"].as_str(),
        Some("routes")
    );
    assert_eq!(
        current.plugins["gles"]["subscriptions"][0]["target"].as_str(),
        Some("wxid_x")
    );
}

#[test]
fn channel_migration_keeps_unparseable_field_and_original_value() {
    let mut config: AppConfig = toml::from_str(
        "[echo.channel]\nwhite = true\n[other.channel]\nwhite = [\"100\"]\n",
    )
    .unwrap();
    assert!(migrate_channels(&mut config));
    // 解析失败的旧字段原样保留
    assert_eq!(config.plugins["echo"]["channel"]["white"].as_bool(), Some(true));
    // 解析成功的已搬到顶层并从插件表移除
    assert!(config.plugins["other"].get("channel").is_none());
    assert_eq!(config.channels["other"].white, vec!["100".to_string()]);
    assert!(!migrate_channels(&mut config));
}

fn default_prefix() -> Vec<String> {
    vec!["/".to_string()]
}

/// 默认连本机的两个 Satori 模块：端口与令牌跟着模块自己的设置走，没装的那个自动跳过。
fn default_bots() -> Vec<BotConfig> {
    ["satori_qq", "satori_wx"]
        .into_iter()
        .map(|module| BotConfig {
            module: Some(module.to_string()),
            ..BotConfig::default()
        })
        .collect()
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct BotConfig {
    /// 是否启用此 Bot
    pub enabled: bool,

    /// 协议类型 (例如 "satori")
    pub protocol: String,

    /// 跟随本机的 Satori 模块（`satori_qq` / `satori_wx`）：没写 `url`、`access_token` 时
    /// 用模块设置里的端口与令牌，每次连接前现读，模块里改了令牌这边不用跟着改。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
}

impl Default for BotConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            protocol: "satori".to_string(),
            module: None,
            url: None,
            access_token: None,
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            command_prefix: default_prefix(),
            browser_path: None,
            global_filter: GlobalFilterConfig::default(),
            bots: default_bots(),
            channels: HashMap::new(),
            plugins: HashMap::new(),
        }
    }
}

/// 辅助函数：构建默认配置 Value，并确保包含 enabled 字段
/// 把默认配置里缺的字段补进现有配置，逐层深入；只补空缺，从不覆盖已有取值。
///
/// 升级带来的新字段要能被 `/ctl` 看到和改到，而 `/ctl` 的路径解析走不进一个不存在的
/// 键。只补最外层的话，`[ambient]` 这种带子表的插件配置里新增的开关就永远停在
/// 「配置路径不存在」——运行时靠 serde 默认值照常工作，管理员却一辈子改不了它。
///
/// 返回是否真的补了东西，调用方据此决定要不要落盘。
pub fn fill_missing(existing: &mut toml::value::Table, defaults: Value, label: &str) -> bool {
    let Value::Table(defaults) = defaults else {
        return false;
    };
    let mut changed = false;
    for (key, value) in defaults {
        match existing.get_mut(&key) {
            None => {
                crate::info!("配置补全：{label}.{key}");
                existing.insert(key, value);
                changed = true;
            }
            // 两边都是表才往下走；一边是表一边是标量，说明管理员改过类型，别动它。
            Some(Value::Table(nested)) => {
                changed |= fill_missing(nested, value, &format!("{label}.{key}"));
            }
            Some(_) => {}
        }
    }
    changed
}

pub fn build_config<T: Serialize>(data: T) -> Value {
    let mut val = Value::try_from(data).unwrap_or(Value::Table(Default::default()));
    if let Value::Table(ref mut map) = val
        && !map.contains_key("enabled")
    {
        map.insert("enabled".to_string(), Value::Boolean(true));
    }
    val
}

#[cfg(test)]
mod tests {
    use super::GlobalFilterConfig;

    fn filter(
        enable_white: bool,
        white: &[&str],
        enable_black: bool,
        black: &[&str],
    ) -> GlobalFilterConfig {
        let owned = |list: &[&str]| list.iter().map(ToString::to_string).collect();
        GlobalFilterConfig {
            enable_whitelist: enable_white,
            whitelist: owned(white),
            enable_blacklist: enable_black,
            blacklist: owned(black),
        }
    }

    #[test]
    fn both_switches_off_lets_every_group_through_even_if_listed() {
        // 名单写着、开关关着：不生效。定时推送曾经只看名单不看开关。
        let filter = filter(false, &["1"], false, &["2"]);
        assert!(filter.allows("1") && filter.allows("2") && filter.allows("3"));
    }

    #[test]
    fn blacklist_only_applies_while_enabled() {
        let off = filter(false, &[], false, &["2"]);
        assert!(off.allows("2"), "黑名单没启用就不该拦人");
        let on = filter(false, &[], true, &["2"]);
        assert!(!on.allows("2") && on.allows("3"));
    }

    #[test]
    fn whitelist_admits_only_listed_groups_and_an_empty_one_admits_none() {
        let some = filter(true, &["1"], false, &[]);
        assert!(some.allows("1") && !some.allows("2"));
        let empty = filter(true, &[], false, &[]);
        assert!(!empty.allows("1"), "空白名单禁止所有群");
    }

    /// 旧版写在插件表里的 channel 搬到顶层，含义不变；空名单不留空段。
    #[test]
    fn old_per_plugin_channels_move_to_the_shared_table() {
        let mut config: super::AppConfig = toml::from_str(
            r#"
[song]
enabled = true
[song.channel]
white = ["123456", "234567"]
[echo]
enabled = true
[echo.channel]
white = []
black = []
"#,
        )
        .unwrap();
        assert!(super::migrate_channels(&mut config));
        assert_eq!(config.channel("song").unwrap().white, ["123456", "234567"]);
        assert!(config.channel("echo").is_none(), "两张都空的段落不搬");
        assert!(config.plugins["song"].get("channel").is_none(), "旧键删掉");
        assert!(
            !super::migrate_channels(&mut config),
            "搬过一次就不再有动静"
        );
    }

    #[test]
    fn enabled_whitelist_overrides_the_blacklist() {
        // 白名单开着时不查黑名单：同时写在两边的群照样放行。
        let both = filter(true, &["1"], true, &["1"]);
        assert!(both.allows("1"));
    }
}
