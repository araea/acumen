//! Satori 适配器客户端边界：连接生命周期、平台描述、事件归一与发送实现。

pub mod content;
pub mod event;
pub mod http;
pub mod hub;

pub use content::{escape_plain_text, is_known_element, parse_content};
pub use event::{InboundEvent, echo_media_fingerprint, normalize_event};
pub use hub::{
    AdapterConfig, AdapterHub, ConnectionHandle, ConnectionProfile, ConnectionSnapshot, EventSink,
    MessageCreate, normalize_capability,
};

use acumen_contract::AdapterError;

pub type SatoriError = AdapterError;

pub use acumen_contract::PlatformCatalog;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
