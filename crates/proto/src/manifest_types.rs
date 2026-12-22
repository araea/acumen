use crate::manifest::Manifest;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SubscriptionDecl {
    pub hook: String,
    pub topics: Vec<String>,
    pub priority: i32,
    pub filter: SubscriptionFilter,
    pub description: String,
}

impl Default for SubscriptionDecl {
    fn default() -> Self {
        Self { hook: "pipeline".into(), topics: vec!["message.created".into()], priority: 50, filter: SubscriptionFilter::default(), description: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct SubscriptionFilter {
    pub groups_only: bool,
    pub direct_only: bool,
    pub text_prefix_command: bool,
    pub min_chars: Option<usize>,
    pub links_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PanelDecl {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub resource: Option<String>,
    pub actions: Vec<PanelAction>,
    pub description: String,
}

impl Default for PanelDecl {
    fn default() -> Self {
        Self { id: String::new(), title: String::new(), kind: "declarative".into(), resource: None, actions: vec![], description: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PanelAction {
    pub id: String,
    pub label: String,
    pub method: String,
    pub confirm: String,
    pub dangerous: bool,
}

impl Default for PanelAction {
    fn default() -> Self {
        Self { id: String::new(), label: String::new(), method: String::new(), confirm: String::new(), dangerous: false }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ResourceDecl {
    pub id: String,
    pub path: String,
    pub kind: String,
    pub sha256: String,
    pub size: u64,
}

impl Default for ResourceDecl {
    fn default() -> Self {
        Self { id: String::new(), path: String::new(), kind: "asset".into(), sha256: String::new(), size: 0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FileDecl {
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub mode: u32,
}

impl Default for FileDecl {
    fn default() -> Self {
        Self { path: String::new(), sha256: String::new(), size: 0, mode: 0o644 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ServiceUse {
    pub name: String,
    pub optional: bool,
    pub fallback: String,
}

impl Default for ServiceUse {
    fn default() -> Self {
        Self { name: String::new(), optional: false, fallback: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageSignature {
    pub algorithm: String,
    pub key_id: String,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackageHeader {
    pub format: u32,
    pub manifest: Manifest,
    pub signature: PackageSignature,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TrustBundle {
    pub trust_version: u32,
    pub tuf: Value,
    pub publishers: std::collections::BTreeMap<String, PublisherKey>,
    pub signature: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PublisherKey {
    pub role: String,
    pub public: String,
    pub note: String,
}
