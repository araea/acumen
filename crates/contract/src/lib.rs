//! Acumen 宿主领域契约。
//!
//! 这里不依赖 HTTP、存储或进程模型，是宿主、适配器、插件服务和控制台共享的
//! 机器可读边界：统一账号身份、平台描述、会话目标、发送语义、事件来源和错误分类。

pub mod error;
pub mod identity;
pub mod platform;
pub mod send;
pub mod target;

pub use acumen_proto::satori_contract::{
    Capability, CapabilityLimits, CapabilitySummary, ContractError, ContractLayer, ErrorCategory, RetryClass,
    MediaRef, SendReceipt, SessionEpoch, capability_digest_value, validate_envelope,
};
pub use error::AdapterError;
pub use identity::{AccountIdentity, SessionStamp, canonical_login_id, parse_login_id};
pub use platform::{PlatformCatalog, PlatformProfile};
pub use send::{ReceiptAuditAction, SendStatus};
pub use target::{
    ConversationKind, ConversationRef, TargetSpec, conversation_identity, parse_target_spec,
    scope_entry_matches, strip_group_prefix, strip_private_prefix,
};
