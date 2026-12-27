//! 适配器错误分类与重试语义。
//!
//! 优先消费 satori-link 错误对象的 `category` / `retry_class` / `retry_after_ms`；
//! 只有旧格式响应才回退到兼容推断。结果不明（outcome_unknown）绝不盲目重发。

use acumen_proto::satori_contract::{ContractError, ErrorCategory, RetryClass};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct AdapterError {
    pub category: ErrorCategory,
    pub code: String,
    pub message: String,
    pub retry_class: RetryClass,
    pub retry_after_ms: Option<u64>,
    pub diagnostic_ref: Option<String>,
    /// 请求可能已抵达平台（无法确认是否已派发）。
    pub ambiguous: bool,
    /// 可证明未派发时由宿主安全延迟重投的毫秒数。
    pub retry_unsent_ms: Option<u64>,
    /// 部分成功时已送达的消息 ID（契约 SendReceipt.partial）。
    pub sent_ids: Vec<String>,
}

impl AdapterError {
    pub fn new(category: ErrorCategory, code: &str, message: impl Into<String>) -> Self {
        let retry_class = match category {
            ErrorCategory::Unsupported
            | ErrorCategory::PermissionDenied
            | ErrorCategory::InvalidTarget
            | ErrorCategory::PlatformError => RetryClass::Never,
            ErrorCategory::OutcomeUnknown => RetryClass::UnknownOutcome,
            ErrorCategory::TemporarilyUnavailable | ErrorCategory::RateLimited => RetryClass::Safe,
        };
        Self {
            category,
            code: code.to_string(),
            message: message.into(),
            retry_class,
            retry_after_ms: None,
            diagnostic_ref: None,
            ambiguous: category == ErrorCategory::OutcomeUnknown,
            retry_unsent_ms: None,
            sent_ids: Vec::new(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCategory::InvalidTarget, "invalid_target", message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCategory::PermissionDenied,
            "permission_denied",
            message,
        )
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(
            ErrorCategory::TemporarilyUnavailable,
            "unavailable",
            message,
        )
    }

    pub fn unknown(message: impl Into<String>) -> Self {
        let mut err = Self::new(ErrorCategory::OutcomeUnknown, "outcome_unknown", message);
        err.retry_class = RetryClass::UnknownOutcome;
        err.ambiguous = true;
        err
    }

    pub fn platform(message: impl Into<String>, diagnostic_ref: impl Into<String>) -> Self {
        let mut err = Self::new(ErrorCategory::PlatformError, "platform_error", message);
        err.diagnostic_ref = Some(diagnostic_ref.into());
        err
    }

    pub fn with_retry_delay(mut self, ms: u64) -> Self {
        self.retry_class = RetryClass::SafeAfterDelay;
        self.retry_after_ms = Some(ms);
        self.retry_unsent_ms = Some(ms);
        self.ambiguous = false;
        self
    }

    pub fn from_contract(err: ContractError) -> Self {
        let retry_unsent_ms = match (err.category, err.retry_class) {
            (_, RetryClass::Never) | (_, RetryClass::UnknownOutcome) => None,
            (ErrorCategory::OutcomeUnknown, _) => None,
            (ErrorCategory::RateLimited, RetryClass::SafeAfterDelay) => {
                Some(err.retry_after_ms.unwrap_or(3000).clamp(500, 30_000))
            }
            (ErrorCategory::TemporarilyUnavailable, RetryClass::SafeAfterDelay) => {
                Some(err.retry_after_ms.unwrap_or(5000).clamp(500, 60_000))
            }
            (_, RetryClass::SafeAfterDelay) => {
                Some(err.retry_after_ms.unwrap_or(2000).clamp(500, 60_000))
            }
            (_, RetryClass::Safe) => Some(2000),
        };
        let ambiguous = err.category == ErrorCategory::OutcomeUnknown
            || err.retry_class == RetryClass::UnknownOutcome;
        Self {
            category: err.category,
            code: err.code.clone(),
            message: err.message.clone(),
            retry_class: err.retry_class,
            retry_after_ms: err.retry_after_ms,
            diagnostic_ref: err.diagnostic_ref.clone(),
            ambiguous,
            retry_unsent_ms,
            sent_ids: Vec::new(),
        }
    }

    pub fn to_contract(&self) -> ContractError {
        ContractError {
            contract: Some(acumen_proto::satori_contract::SATORI_CONTRACT.to_string()),
            category: self.category,
            code: self.code.clone(),
            message: self.message.clone(),
            retry_class: self.retry_class,
            retry_after_ms: self.retry_after_ms,
            platform_error: None,
            diagnostic_ref: self.diagnostic_ref.clone(),
        }
    }
}

pub fn parse_retry_after_ms(raw: &str) -> Option<u64> {
    let text = raw.trim().to_ascii_lowercase();
    if let Ok(secs) = text.parse::<f64>()
        && secs.is_finite()
        && secs >= 0.0
    {
        return Some((secs * 1000.0) as u64);
    }
    None
}

pub fn retry_after_from_body(body: &str) -> Option<u64> {
    let lower = body.to_ascii_lowercase();
    let pos = lower.find("retry after")?;
    let tail = &lower[pos + "retry after".len()..];
    let digits: String = tail
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits
        .parse::<u64>()
        .ok()
        .map(|secs| secs.saturating_mul(1000))
}

fn contract_error_hint(body: &str) -> Option<ContractError> {
    let trimmed = body.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    let category = match value.get("category").and_then(Value::as_str)? {
        "unsupported" => ErrorCategory::Unsupported,
        "temporarily_unavailable" => ErrorCategory::TemporarilyUnavailable,
        "rate_limited" => ErrorCategory::RateLimited,
        "outcome_unknown" => ErrorCategory::OutcomeUnknown,
        "permission_denied" => ErrorCategory::PermissionDenied,
        "invalid_target" => ErrorCategory::InvalidTarget,
        "platform_error" => ErrorCategory::PlatformError,
        _ => return None,
    };
    let retry_class = match value
        .get("retry_class")
        .and_then(Value::as_str)
        .unwrap_or("")
    {
        "never" => RetryClass::Never,
        "safe" => RetryClass::Safe,
        "safe_after_delay" => RetryClass::SafeAfterDelay,
        "unknown_outcome" => RetryClass::UnknownOutcome,
        _ => match category {
            ErrorCategory::OutcomeUnknown => RetryClass::UnknownOutcome,
            ErrorCategory::Unsupported
            | ErrorCategory::PermissionDenied
            | ErrorCategory::InvalidTarget
            | ErrorCategory::PlatformError => RetryClass::Never,
            ErrorCategory::TemporarilyUnavailable | ErrorCategory::RateLimited => RetryClass::Safe,
        },
    };
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("adapter error")
        .to_string();
    let code = value
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("adapter_error")
        .to_string();
    let retry_after_ms = value.get("retry_after_ms").and_then(Value::as_u64);
    let diagnostic_ref = value
        .get("diagnostic_ref")
        .and_then(Value::as_str)
        .map(str::to_string);
    Some(ContractError {
        contract: value
            .get("contract")
            .and_then(Value::as_str)
            .map(str::to_string),
        category,
        code,
        message,
        retry_class,
        retry_after_ms,
        platform_error: value.get("platform_error").cloned(),
        diagnostic_ref,
    })
}

/// 分类一条 HTTP 失败响应（message.create / upload.create 共用）。
pub fn classify_http_error(
    status: u16,
    body: &str,
    header_retry_after_ms: Option<u64>,
) -> AdapterError {
    let lower = body.to_ascii_lowercase();
    if let Some(contract) = contract_error_hint(body) {
        let error = AdapterError::from_contract(ContractError {
            retry_after_ms: contract.retry_after_ms.or(header_retry_after_ms),
            ..contract
        });
        return error;
    }
    let hinted = header_retry_after_ms.or_else(|| retry_after_from_body(body));
    if status == 429 {
        let ms = hinted.unwrap_or(3000).clamp(500, 30_000);
        return AdapterError::new(
            ErrorCategory::RateLimited,
            "rate_limit",
            format!("HTTP 429: {body}"),
        )
        .with_retry_delay(ms);
    }
    if status == 503 {
        let pre_dispatch = lower.contains("session_stabilizing")
            || lower.contains("session stabilizing")
            || lower.contains("kernel_offline")
            || lower.contains("kernel offline")
            || lower.contains("rate_limit")
            || lower.contains("outbound_queue")
            || lower.contains("busy")
            || lower.contains("media_transfer_failed");
        if pre_dispatch {
            let default_ms = if lower.contains("media_transfer_failed") {
                2000
            } else {
                5000
            };
            let mut err = AdapterError::new(
                ErrorCategory::TemporarilyUnavailable,
                "temporarily_unavailable",
                format!("HTTP 503: {body}"),
            )
            .with_retry_delay(hinted.unwrap_or(default_ms).clamp(500, 60_000));
            err.category = ErrorCategory::TemporarilyUnavailable;
            return err;
        }
        if lower.contains("send outcome unknown")
            || lower.contains("outcome unknown")
            || lower.contains("code=-2")
        {
            return AdapterError::unknown(format!("HTTP 503: {body}"));
        }
        return AdapterError {
            category: ErrorCategory::PlatformError,
            code: "platform_error".into(),
            message: format!("HTTP 503: {body}"),
            retry_class: RetryClass::Never,
            retry_after_ms: None,
            diagnostic_ref: Some("adapter://http503".into()),
            ambiguous: true,
            retry_unsent_ms: None,
            sent_ids: Vec::new(),
        };
    }
    if status >= 500 {
        let definite = status == 500
            && lower.contains("send failed (code=")
            && !lower.contains("outcome unknown")
            && !lower.contains("send outcome unknown")
            && !lower.contains("code=-2");
        if definite {
            return AdapterError::platform(
                format!("HTTP {status}: {body}"),
                format!("adapter://http{status}"),
            );
        }
        return AdapterError {
            category: ErrorCategory::PlatformError,
            code: "platform_error".into(),
            message: format!("HTTP {status}: {body}"),
            retry_class: RetryClass::Never,
            retry_after_ms: None,
            diagnostic_ref: Some(format!("adapter://http{status}")),
            ambiguous: true,
            retry_unsent_ms: None,
            sent_ids: Vec::new(),
        };
    }
    if status == 404 {
        return AdapterError::new(
            ErrorCategory::Unsupported,
            "not_found",
            format!("HTTP 404: {body}"),
        );
    }
    if status == 403 || status == 401 {
        return AdapterError::new(
            ErrorCategory::PermissionDenied,
            "permission_denied",
            format!("HTTP {status}: {body}"),
        );
    }
    if status == 400 {
        return AdapterError::new(
            ErrorCategory::InvalidTarget,
            "invalid_request",
            format!("HTTP 400: {body}"),
        );
    }
    let mut err = AdapterError::new(
        ErrorCategory::PlatformError,
        "platform_error",
        format!("HTTP {status}: {body}"),
    );
    err.diagnostic_ref = Some(format!("adapter://http{status}"));
    err.ambiguous = true;
    err
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contract_error_fields_drive_retry_and_ambiguity() {
        let err = classify_http_error(
            503,
            r#"{"contract":"satori-link/v1","code":"login_offline","category":"temporarily_unavailable","retry_class":"safe","message":"login offline"}"#,
            None,
        );
        assert_eq!(err.retry_unsent_ms, Some(2000));
        assert!(!err.ambiguous);

        let err = classify_http_error(
            429,
            r#"{"category":"rate_limited","retry_class":"safe_after_delay","retry_after_ms":1500,"code":"rate_limit","message":"later"}"#,
            Some(9000),
        );
        assert_eq!(err.retry_unsent_ms, Some(1500));

        let err = classify_http_error(
            503,
            r#"{"category":"outcome_unknown","retry_class":"unknown_outcome","code":"timeout","message":"unknown","diagnostic_ref":"diag://x"}"#,
            Some(5000),
        );
        assert!(err.ambiguous);
        assert_eq!(err.retry_unsent_ms, None);

        let err = classify_http_error(
            503,
            r#"{"category":"platform_error","retry_class":"never","code":"kernel","message":"failed","diagnostic_ref":"diag://x"}"#,
            Some(5000),
        );
        assert!(!err.ambiguous);
        assert_eq!(err.retry_unsent_ms, None);
    }

    #[test]
    fn legacy_pre_dispatch_rejections_remain_safe_to_retry() {
        let err = classify_http_error(503, "session stabilizing; retry after 9s", None);
        assert_eq!(err.retry_unsent_ms, Some(9000));
        assert!(!err.ambiguous);
        let err = classify_http_error(429, "rate_limit", None);
        assert_eq!(err.retry_unsent_ms, Some(3000));
        let err = classify_http_error(503, "gateway exploded", Some(1000));
        assert!(err.ambiguous);
        assert_eq!(err.retry_unsent_ms, None);
        let err = classify_http_error(500, "send failed (code=110): 不在群", None);
        assert!(!err.ambiguous);
    }

    #[test]
    fn retry_after_header_parsing() {
        assert_eq!(parse_retry_after_ms("2.5"), Some(2500));
        assert_eq!(parse_retry_after_ms("bad"), None);
        assert_eq!(retry_after_from_body("busy; retry after 4s"), Some(4000));
    }
}
