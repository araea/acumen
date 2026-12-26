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
    /// 观察订阅：返回值被宿主忽略，投递到该功能的有界异步队列，不阻塞其他插件。
    /// 同一功能若同时命中同步订阅，则只按同步投递一次（去重）。
    pub observe: bool,
}

impl Default for SubscriptionDecl {
    fn default() -> Self {
        Self {
            hook: "pipeline".into(),
            topics: vec!["message.created".into()],
            priority: 50,
            filter: SubscriptionFilter::default(),
            description: String::new(),
            observe: false,
        }
    }
}

/// 订阅过滤与宿主路由条件。全部条件由宿主在调用插件前廉价判定（无正则、不唤醒插件进程）。
/// 旧清单缺少新字段时按 false/空处理，仍然接收事件（向后兼容）。
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct SubscriptionFilter {
    pub groups_only: bool,
    pub direct_only: bool,
    pub text_prefix_command: bool,
    pub min_chars: Option<usize>,
    pub links_only: bool,
    /// 只投递宿主解析出命令且归属本功能的 message.created（纯命令插件的标准声明）。
    pub command_only: bool,
    /// 只投递带引用回复的消息。
    pub reply_only: bool,
    /// 只投递 @ 本账号的消息。
    pub mentions_self: bool,
    /// 消息需包含任一媒体类型：image / video / audio / file / forward。
    pub media_any: Vec<String>,
    /// 消息文本（ASCII 不区分大小写）需包含任一关键词。
    pub keywords_any: Vec<String>,
    /// 消息文本（ASCII 不区分大小写）包含任一排除词时不投递。
    pub exclude_keywords: Vec<String>,
    /// 限定平台 / 登录账号，空表示不限。
    pub platforms: Vec<String>,
    pub logins: Vec<String>,
    /// 从本功能配置里读取群列表键名（如 "groups"），群消息只在该列表或 "*" 命中时投递。
    pub config_groups_key: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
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
    /// 专用面板是否完整托管插件配置；为 true 时控制台只保留面板入口，不再重复渲染配置表单。
    #[serde(default, skip_serializing_if = "is_false")]
    pub manages_config: bool,
}

impl Default for PanelDecl {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            kind: "declarative".into(),
            resource: None,
            actions: vec![],
            description: String::new(),
            manages_config: false,
        }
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
        Self {
            id: String::new(),
            label: String::new(),
            method: String::new(),
            confirm: String::new(),
            dangerous: false,
        }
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
        Self {
            id: String::new(),
            path: String::new(),
            kind: "asset".into(),
            sha256: String::new(),
            size: 0,
        }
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
        Self {
            path: String::new(),
            sha256: String::new(),
            size: 0,
            mode: 0o644,
        }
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
        Self {
            name: String::new(),
            optional: false,
            fallback: String::new(),
        }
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
