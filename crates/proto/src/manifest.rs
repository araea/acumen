use crate::semver::ProtocolRange;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::manifest_types::{SubscriptionDecl, PanelDecl, ResourceDecl, FileDecl};

pub const PACKAGE_MAGIC: &[u8; 8] = b"AC2PKG01";
pub const PACKAGE_FORMAT: u32 = 1;
pub const MAX_PACKAGE_UNPACKED: u64 = 256 * 1024 * 1024;

pub const PERMISSIONS: &[&str] = &[
    "send_message", "send_file", "recall_message", "group_action", "history_read", "history_write", "message_read", "kv", "schedule", "network", "matcher", "log", "resource", "broadcast", "service", "member_read", "notify", "screenshot", "satori_read",
];

fn default_true() -> bool { true }
fn is_zero_epoch(v: &u32) -> bool { *v == 0 }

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
}

impl Default for CommandDecl {
    fn default() -> Self {
        Self { name: String::new(), aliases: vec![], args: String::new(), note: String::new(), scope: "any".into(), prefix: true }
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
        Self { os: "android".into(), arch: "aarch64".into(), abi: "termux".into(), min_api: 24, page_sizes: vec![4096, 16384], dynamic_libs: vec![] }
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
        Self { id: String::new(), version: "*".into(), optional: false, fallback: String::new(), reason: String::new() }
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
}

impl Default for ConfigField {
    fn default() -> Self {
        Self { key: String::new(), label: String::new(), kind: "string".into(), default: Value::Null, description: String::new(), choices: vec![], min: None, max: None, required: false, scope: String::new(), advanced: false }
    }
}

impl ConfigField {
    pub fn is_secret(&self) -> bool { self.kind == "secret" }
}
