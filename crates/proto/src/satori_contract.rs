//! Stable, platform-neutral Satori link v1 types shared by host and mock-satori.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

pub const SATORI_CONTRACT: &str = "satori-link/v1";
pub const TIME_UNIT: &str = "unix_ms";
pub const SIZE_UNIT: &str = "bytes";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractLayer {
    Standard,
    Internal,
    Platform,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryClass {
    Never,
    Safe,
    SafeAfterDelay,
    UnknownOutcome,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    Unsupported,
    TemporarilyUnavailable,
    RateLimited,
    OutcomeUnknown,
    PermissionDenied,
    InvalidTarget,
    PlatformError,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionEpoch {
    pub id: String,
    pub epoch: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractError {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    pub category: ErrorCategory,
    pub code: String,
    pub message: String,
    pub retry_class: RetryClass,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_error: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic_ref: Option<String>,
}
impl ContractError {
    pub fn validate(&self) -> Result<(), String> {
        if self.code.is_empty() || self.message.is_empty() {
            return Err("error code and message are required".into());
        }
        match self.category {
            ErrorCategory::Unsupported
            | ErrorCategory::PermissionDenied
            | ErrorCategory::InvalidTarget
                if self.retry_class != RetryClass::Never =>
            {
                return Err("non-retryable error marked retryable".into());
            }
            ErrorCategory::OutcomeUnknown if self.retry_class != RetryClass::UnknownOutcome => {
                return Err("outcome_unknown requires unknown_outcome".into());
            }
            ErrorCategory::TemporarilyUnavailable | ErrorCategory::RateLimited
                if !matches!(
                    self.retry_class,
                    RetryClass::Safe | RetryClass::SafeAfterDelay
                ) =>
            {
                return Err("temporary error is not retryable".into());
            }
            ErrorCategory::PlatformError
                if self.diagnostic_ref.as_deref().unwrap_or("").is_empty() =>
            {
                return Err("platform_error requires diagnostic_ref".into());
            }
            _ => {}
        }
        if self.retry_class == RetryClass::SafeAfterDelay && self.retry_after_ms.is_none() {
            return Err("delayed retry requires retry_after_ms".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaRef {
    pub uri: String,
    pub owner_login: String,
    pub mime: String,
    pub filename: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub max_bytes: Option<u64>,
    pub streaming: bool,
    pub range: bool,
    #[serde(default)]
    pub ttl_ms: Option<u64>,
    #[serde(default)]
    pub expires_at_ms: Option<u64>,
}
impl MediaRef {
    pub fn validate(&self) -> Result<(), String> {
        if self.uri.is_empty()
            || self.owner_login.is_empty()
            || self.mime.is_empty()
            || self.filename.is_empty()
        {
            return Err("media uri/owner_login/mime/filename are required".into());
        }
        if !self.owner_login.contains(':') {
            return Err("media owner_login must be platform:self_id".into());
        }
        if let Some(h) = &self.sha256 {
            if h.len() != 64 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("invalid media sha256".into());
            }
        }
        if let Some(max) = self.max_bytes {
            if self.size_bytes > max {
                return Err("media size exceeds max_bytes".into());
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    #[serde(rename = "type")]
    pub target_type: String,
    pub id: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub user_id: Option<String>,
}
impl Target {
    pub fn validate(&self) -> Result<(), String> {
        if !matches!(
            self.target_type.as_str(),
            "private" | "group" | "channel" | "user"
        ) || self.id.is_empty()
        {
            return Err("invalid target".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityLimits {
    pub upload_bytes: u64,
    pub inline_media_bytes: u64,
    #[serde(default)]
    pub inline_image_bytes: Option<u64>,
    pub message_elements: u32,
    pub messages_per_request: u32,
    #[serde(default)]
    pub images_per_message: Option<u32>,
    #[serde(default)]
    pub send_timeout_ms: Option<u64>,
    #[serde(default)]
    pub media_max_bytes: Option<u64>,
    #[serde(default)]
    pub media_ttl_ms: Option<u64>,
    #[serde(default)]
    pub media_received_ttl_ms: Option<u64>,
    #[serde(default)]
    pub media_streaming: Option<bool>,
    #[serde(default)]
    pub media_range: Option<bool>,
    #[serde(default)]
    pub replay_events: Option<u32>,
    #[serde(default)]
    pub heartbeat_ms: Option<u64>,
}
impl CapabilityLimits {
    pub fn effective_media_max_bytes(&self) -> u64 {
        self.media_max_bytes
            .unwrap_or(self.upload_bytes)
            .min(self.upload_bytes)
    }
    pub fn effective_media_ttl_ms(&self) -> u64 {
        self.media_ttl_ms.unwrap_or(300_000)
    }
    pub fn streaming(&self) -> bool {
        self.media_streaming.unwrap_or(true)
    }
    pub fn range(&self) -> bool {
        self.media_range.unwrap_or(true)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub version: Option<u64>,
    #[serde(default)]
    pub updated_at_ms: Option<u64>,
    pub methods: Vec<String>,
    pub events: Vec<String>,
    pub elements: Vec<String>,
    pub actions: Vec<String>,
    pub unsupported: Vec<String>,
    pub limits: CapabilityLimits,
    #[serde(default)]
    pub platform_profile: Option<Value>,
    #[serde(default)]
    pub platform_extension: Option<Value>,
}
impl Capability {
    pub fn validate(&self) -> Result<(), String> {
        let supported: BTreeSet<_> = self.methods.iter().collect();
        if self.unsupported.iter().any(|x| supported.contains(x)) {
            return Err("method is both supported and unsupported".into());
        }
        if self.limits.upload_bytes == 0 || self.limits.message_elements == 0 {
            return Err("capability limits must be positive".into());
        }
        if let Some(d) = &self.digest {
            if d.len() != 64 || !d.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err("invalid capability digest".into());
            }
        }
        Ok(())
    }
    pub fn supports_method(&self, method: &str) -> bool {
        self.methods.iter().any(|m| m == method)
    }
    pub fn supports_event(&self, event: &str) -> bool {
        self.events.iter().any(|e| e == event)
    }
    pub fn supports_element(&self, element: &str) -> bool {
        self.elements.iter().any(|e| e == element)
    }
    pub fn supports_action(&self, action: &str) -> bool {
        self.actions
            .iter()
            .any(|a| a == action || a.trim_start_matches("internal/") == action.trim_start_matches("internal/"))
    }
    pub fn is_unsupported(&self, name: &str) -> bool {
        self.unsupported.iter().any(|u| u == name)
    }
    pub fn summary(&self) -> CapabilitySummary {
        CapabilitySummary {
            digest: self
                .digest
                .clone()
                .unwrap_or_else(|| self.compute_digest()),
            version: self.version.unwrap_or(1),
            updated_at_ms: self.updated_at_ms.unwrap_or(0),
        }
    }
    pub fn compute_digest(&self) -> String {
        let value = serde_json::to_value(self).unwrap_or(Value::Null);
        capability_digest_value(&value)
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilitySummary {
    pub digest: String,
    pub version: u64,
    pub updated_at_ms: u64,
}
/// SHA-256 over the key-sorted compact JSON of a capability snapshot without its digest field.
pub fn capability_digest_value(capability: &Value) -> String {
    use sha2::{Digest, Sha256};
    let mut body = capability.clone();
    if let Some(obj) = body.as_object_mut() {
        obj.remove("digest");
        // Serialize through a BTreeMap-normalized value so key order is deterministic.
        let normalized = normalize_json(&body);
        let raw = serde_json::to_vec(&normalized).unwrap_or_default();
        return hex::encode(Sha256::digest(&raw));
    }
    String::new()
}
fn normalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                if let Some(v) = map.get(key) {
                    out.insert(key.clone(), normalize_json(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(normalize_json).collect()),
        other => other.clone(),
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendReceipt {
    pub receipt_id: String,
    pub idempotency_key: String,
    pub status: String,
    pub requested_count: u32,
    pub sent_count: u32,
    pub message_ids: Vec<String>,
    #[serde(default)]
    pub session: Option<SessionEpoch>,
    #[serde(default)]
    pub sequence: Option<u64>,
    #[serde(default)]
    pub error: Option<ContractError>,
    pub retry_class: RetryClass,
    #[serde(default)]
    pub diagnostic_ref: Option<String>,
    #[serde(default)]
    pub messages: Option<Vec<Value>>,
}
impl SendReceipt {
    pub fn validate(&self) -> Result<(), String> {
        if self.receipt_id.is_empty()
            || self.idempotency_key.is_empty()
            || self.requested_count == 0
            || self.sent_count > self.requested_count
        {
            return Err("invalid receipt counts or ids".into());
        }
        if !matches!(
            self.status.as_str(),
            "accepted" | "sent" | "partial" | "failed" | "unknown"
        ) {
            return Err("invalid receipt status".into());
        }
        if self.status == "partial" && self.error.is_none() {
            return Err("partial receipt needs error".into());
        }
        if self.status == "unknown"
            && (self.retry_class != RetryClass::UnknownOutcome
                || self.error.as_ref().map(|e| e.category) != Some(ErrorCategory::OutcomeUnknown))
        {
            return Err("unknown receipt needs outcome_unknown".into());
        }
        if matches!(self.status.as_str(), "sent" | "accepted") && self.retry_class != RetryClass::Never {
            return Err("sent/accepted receipt must use retry_class=never".into());
        }
        if self.status == "failed" && self.error.is_none() {
            return Err("failed receipt needs error".into());
        }
        if let Some(e) = &self.error {
            e.validate()?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    pub contract: String,
    pub kind: String,
    pub layer: ContractLayer,
    pub session: SessionEpoch,
    pub sequence: u64,
    pub timestamp_ms: u64,
    #[serde(default)]
    pub event_id: Option<String>,
    #[serde(default)]
    pub idempotency_key: Option<String>,
    pub payload: Value,
    #[serde(default)]
    pub error: Option<ContractError>,
    #[serde(default)]
    pub diagnostic_ref: Option<String>,
}
impl Envelope {
    pub fn validate(&self) -> Result<(), String> {
        if self.contract != SATORI_CONTRACT || self.session.id.is_empty() || self.session.epoch == 0
        {
            return Err("invalid contract session".into());
        }
        if self.kind == "event" && self.event_id.as_deref().unwrap_or("").is_empty() {
            return Err("event requires event_id".into());
        }
        if let Some(e) = &self.error {
            e.validate()?;
        }
        if self.kind == "capability" {
            let c: Capability =
                serde_json::from_value(self.payload.clone()).map_err(|e| e.to_string())?;
            c.validate()?;
        }
        Ok(())
    }
}
pub fn validate_envelope(value: &Value) -> Result<Envelope, String> {
    let e: Envelope =
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid envelope: {e}"))?;
    e.validate()?;
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture_text(name: &str) -> &'static str {
        match name {
            "capability" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/capability.json")
            }
            "event-media" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/event-media.json")
            }
            "event-message" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/event-message.json")
            }
            "pagination" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/pagination.json")
            }
            "ready-qq" => include_str!("../../../contracts/satori-link/v1/fixtures/ready-qq.json"),
            "ready-wechat" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/ready-wechat.json")
            }
            "response-partial" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/response-partial.json")
            }
            "response-unknown" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/response-unknown.json")
            }
            "error-categories" => {
                include_str!("../../../contracts/satori-link/v1/fixtures/error-categories.json")
            }
            _ => unreachable!(),
        }
    }
    fn fixture(name: &str) -> Value {
        serde_json::from_str(fixture_text(name)).unwrap()
    }
    #[test]
    fn shared_fixtures_have_valid_envelopes() {
        for name in [
            "capability",
            "event-media",
            "event-message",
            "pagination",
            "ready-qq",
            "ready-wechat",
            "response-partial",
            "response-unknown",
        ] {
            assert!(validate_envelope(&fixture(name)).is_ok(), "{name}");
        }
    }
    #[test]
    fn error_category_fixtures_cover_all_categories_and_validate() {
        let raw = fixture("error-categories");
        let errors: Vec<ContractError> = serde_json::from_value(raw).unwrap();
        assert_eq!(errors.len(), 7);
        let mut categories: Vec<ErrorCategory> = errors.iter().map(|e| e.category).collect();
        categories.sort_by_key(|c| format!("{c:?}"));
        categories.dedup();
        assert_eq!(categories.len(), 7);
        for error in &errors {
            assert!(error.validate().is_ok(), "{error:?}");
        }
        let unsupported = errors
            .iter()
            .find(|e| e.category == ErrorCategory::Unsupported)
            .unwrap();
        assert_eq!(unsupported.retry_class, RetryClass::Never);
        let limited = errors
            .iter()
            .find(|e| e.category == ErrorCategory::RateLimited)
            .unwrap();
        assert_eq!(limited.retry_class, RetryClass::SafeAfterDelay);
        assert!(limited.retry_after_ms.is_some());
        let platform = errors
            .iter()
            .find(|e| e.category == ErrorCategory::PlatformError)
            .unwrap();
        assert!(
            platform
                .diagnostic_ref
                .as_deref()
                .is_some_and(|r| !r.is_empty())
        );
    }
    #[test]
    fn receipt_fixtures_validate_partial_and_unknown_semantics() {
        for (name, status, retry) in [
            ("response-partial", "partial", RetryClass::Never),
            ("response-unknown", "unknown", RetryClass::UnknownOutcome),
        ] {
            let payload = fixture(name)["payload"].clone();
            let receipt: SendReceipt = serde_json::from_value(payload).unwrap();
            assert_eq!(receipt.status, status);
            assert_eq!(receipt.retry_class, retry);
            assert!(receipt.validate().is_ok(), "{name}");
        }
    }
    #[test]
    fn media_ref_units_are_bytes_and_mime() {
        let media = &fixture("event-media")["payload"]["message"]["elements"][0]["media"];
        let parsed: MediaRef = serde_json::from_value(media.clone()).unwrap();
        assert!(parsed.size_bytes > 0);
        assert!(parsed.mime.contains('/'));
        assert_eq!(parsed.owner_login, "wechat:wxid_bot");
        assert!(parsed.streaming && parsed.range);
        assert!(parsed.sha256.is_some());
        assert!(parsed.validate().is_ok());
    }
    #[test]
    fn capability_digest_is_stable_and_fixture_matches() {
        let payload = fixture("capability")["payload"].clone();
        let cap: Capability = serde_json::from_value(payload.clone()).unwrap();
        let digest = capability_digest_value(&payload);
        assert_eq!(cap.digest.as_deref(), Some(digest.as_str()), "fixture digest");
        assert_eq!(cap.compute_digest(), digest);
        assert!(cap.validate().is_ok());
        assert!(cap.limits.streaming() && cap.limits.range());
    }
    #[test]
    fn unknown_error_cannot_be_retried_as_sent() {
        let e = ContractError {
            contract: None,
            category: ErrorCategory::OutcomeUnknown,
            code: "timeout".into(),
            message: "unknown".into(),
            retry_class: RetryClass::UnknownOutcome,
            retry_after_ms: None,
            platform_error: None,
            diagnostic_ref: Some("diag://x".into()),
        };
        assert!(e.validate().is_ok());
    }
    #[test]
    fn delayed_retry_requires_retry_after() {
        let mut e = ContractError {
            contract: None,
            category: ErrorCategory::TemporarilyUnavailable,
            code: "stabilizing".into(),
            message: "not dispatched".into(),
            retry_class: RetryClass::SafeAfterDelay,
            retry_after_ms: None,
            platform_error: None,
            diagnostic_ref: None,
        };
        assert!(e.validate().is_err());
        e.retry_after_ms = Some(1500);
        assert!(e.validate().is_ok());
    }
    #[test]
    fn non_retryable_categories_are_never_retried() {
        for category in [
            ErrorCategory::Unsupported,
            ErrorCategory::PermissionDenied,
            ErrorCategory::InvalidTarget,
        ] {
            let e = ContractError {
                contract: None,
                category,
                code: "x".into(),
                message: "x".into(),
                retry_class: RetryClass::Safe,
                retry_after_ms: None,
                platform_error: None,
                diagnostic_ref: Some("diag://x".into()),
            };
            assert!(e.validate().is_err(), "{category:?}");
        }
    }
}
