use crate::manifest_types::{FileDecl, PanelDecl, ResourceDecl, SubscriptionDecl};
use crate::semver::ProtocolRange;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PACKAGE_MAGIC: &[u8; 8] = b"AC2PKG01";
pub const PACKAGE_FORMAT: u32 = 1;
pub const MAX_PACKAGE_UNPACKED: u64 = 256 * 1024 * 1024;

pub const PERMISSIONS: &[&str] = &[
    "send_message",
    "send_file",
    "recall_message",
    "group_action",
    "history_read",
    "history_write",
    "message_read",
    "kv",
    "schedule",
    "network",
    "matcher",
    "log",
    "resource",
    "broadcast",
    "service",
    "member_read",
    "notify",
    "screenshot",
    "satori_read",
    "command_proxy",
    "plugin_admin",
    "exec_command",
    "db_query",
    "system_update",
];

fn default_true() -> bool {
    true
}
fn is_zero_epoch(v: &u32) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Manifest {
    pub manifest_version: u32,
    pub id: String,
    pub version: String,
    /// Monotonic line reset marker: higher epoch wins even if semver is lower.
    #[serde(skip_serializing_if = "is_zero_epoch")]
    pub version_epoch: u32,
    pub display_name: String,
    pub summary: String,
    pub tagline: String,
    pub section: String,
    pub rank: u8,
    pub keywords: Vec<String>,
    pub commands: Vec<CommandDecl>,
    pub help_text: String,
    pub protocol: ProtocolRange,
    pub platform: PlatformReq,
    pub permissions: Vec<String>,
    pub features: Vec<String>,
    pub provides: Vec<String>,
    pub uses: Vec<crate::manifest_types::ServiceUse>,
    pub requires: Vec<Requirement>,
    pub config: Vec<ConfigField>,
    pub subscriptions: Vec<SubscriptionDecl>,
    pub panels: Vec<PanelDecl>,
    pub resources: Vec<ResourceDecl>,
    pub files: Vec<FileDecl>,
    pub entry: String,
    pub config_version: u32,
    pub state_schema: u32,
    pub release_notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CommandDecl {
    pub name: String,
    pub aliases: Vec<String>,
    pub args: String,
    pub note: String,
    pub scope: String,
    #[serde(default = "default_true")]
    pub prefix: bool,
    /// 可选：2-4 条真实调用示例（含前缀说明由前端拼），为空时不序列化以保证旧包验签规范化不变。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
    /// 可选：参数与注意事项的精炼补充（不倾倒原始 help_text），为空时不序列化。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl Default for CommandDecl {
    fn default() -> Self {
        Self {
            name: String::new(),
            aliases: vec![],
            args: String::new(),
            note: String::new(),
            scope: "any".into(),
            prefix: true,
            examples: Vec::new(),
            detail: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PlatformReq {
    pub os: String,
    pub arch: String,
    pub abi: String,
    pub min_api: u32,
    pub page_sizes: Vec<u32>,
    pub dynamic_libs: Vec<String>,
}

impl Default for PlatformReq {
    fn default() -> Self {
        Self {
            os: "android".into(),
            arch: "aarch64".into(),
            abi: "termux".into(),
            min_api: 24,
            page_sizes: vec![4096, 16384],
            dynamic_libs: vec![],
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Requirement {
    pub id: String,
    pub version: String,
    pub optional: bool,
    pub fallback: String,
    pub reason: String,
}

impl Default for Requirement {
    fn default() -> Self {
        Self {
            id: String::new(),
            version: "*".into(),
            optional: false,
            fallback: String::new(),
            reason: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ConfigField {
    pub key: String,
    pub label: String,
    pub kind: String,
    pub default: Value,
    pub description: String,
    pub choices: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub required: bool,
    pub scope: String,
    pub advanced: bool,
    /// 可选专属控件提示：targets / groups / users / chips / urls / kv / time / duration 等；空则用 kind 推断。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub widget: String,
    /// 可选业务分节名（如「推送目标」「定时排期」「卡片版式」），空则按 advanced 分「常用/高级」。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section: String,
    /// 可选联动条件：{"key":"aihot_enabled","equals":true}；不满足时前端不隐藏字段，只降级并显示不生效提示。
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub depends: Value,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placeholder: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// 可选 enum 候选中文标签映射：{"selected":"精选","all":"全部"}。
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub choice_labels: Value,
    /// 可选配置同步来源 `"<插件>.<配置键>"`：控制台字段旁显示一键同步按钮，由宿主读取源配置真实值并直接保存到本字段（不回显密钥）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sync_from: String,
    /// 可选双向联动组：多个插件中同组密钥字段互为镜像，控制台可按来源/目标状态一键拉取或推送，宿主只在密钥字段间执行并审计。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sync_group: String,
}

impl Default for ConfigField {
    fn default() -> Self {
        Self {
            key: String::new(),
            label: String::new(),
            kind: "string".into(),
            default: Value::Null,
            description: String::new(),
            choices: vec![],
            min: None,
            max: None,
            required: false,
            scope: String::new(),
            advanced: false,
            widget: String::new(),
            section: String::new(),
            depends: Value::Null,
            placeholder: String::new(),
            unit: String::new(),
            choice_labels: Value::Null,
            sync_from: String::new(),
            sync_group: String::new(),
        }
    }
}

impl ConfigField {
    pub fn is_secret(&self) -> bool {
        self.kind == "secret"
    }
}

#[cfg(test)]
mod optional_metadata_tests {
    use super::*;

    #[test]
    fn optional_ui_metadata_omitted_when_default() {
        let legacy_json =
            r#"{"key":"x","label":"X","kind":"bool","default":true,"description":"d"}"#;
        let f: ConfigField = serde_json::from_str(legacy_json).unwrap();
        let ser = serde_json::to_value(&f).unwrap();
        for k in [
            "widget",
            "section",
            "depends",
            "placeholder",
            "unit",
            "choice_labels",
            "sync_from",
            "sync_group",
        ] {
            assert!(
                ser.get(k).is_none(),
                "default field {k} must be skipped in canonical serialization"
            );
        }
        let cmd_json = r#"{"name":"a","note":"n","scope":"any","prefix":true}"#;
        let c: CommandDecl = serde_json::from_str(cmd_json).unwrap();
        let cser = serde_json::to_value(&c).unwrap();
        assert!(cser.get("examples").is_none() && cser.get("detail").is_none());
        let panel_legacy = r#"{"id":"p","title":"P","kind":"resource","resource":"res/p.html"}"#;
        let p: PanelDecl = serde_json::from_str(panel_legacy).unwrap();
        assert!(!p.manages_config);
        assert!(
            serde_json::to_value(&p)
                .unwrap()
                .get("manages_config")
                .is_none()
        );
        let p_full: PanelDecl = serde_json::from_str(r#"{"id":"p","title":"P","kind":"resource","resource":"res/p.html","manages_config":true}"#).unwrap();
        assert!(p_full.manages_config);
        assert_eq!(
            serde_json::to_value(&p_full).unwrap().get("manages_config"),
            Some(&serde_json::Value::Bool(true))
        );
    }
}
