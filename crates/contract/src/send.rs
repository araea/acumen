//! 发送语义：幂等键、确认/未知回执状态与审计动作。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendStatus {
    Pending,
    /// 适配器/回声/历史对账明确确认送达。
    Confirmed,
    /// 请求可能已抵达平台，但无法确认；禁止盲目重发。
    Unknown,
    Failed,
    Partial,
    Unverified,
}

impl SendStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            SendStatus::Pending => "pending",
            // 保持插件 wire 兼容：已确认送达沿用既有 sent 状态，同时由 DTO 的
            // `confirmed=true` / `state=confirmed` 显式表达。
            SendStatus::Confirmed => "sent",
            SendStatus::Unknown => "unknown",
            SendStatus::Failed => "failed",
            SendStatus::Partial => "partial",
            SendStatus::Unverified => "unverified",
        }
    }

    pub fn state(self) -> &'static str {
        match self {
            SendStatus::Pending => "pending",
            SendStatus::Confirmed => "confirmed",
            SendStatus::Unknown => "unknown",
            SendStatus::Failed => "failed",
            SendStatus::Partial => "partial",
            SendStatus::Unverified => "unverified",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "pending" | "queued" | "in_flight" => Some(SendStatus::Pending),
            "sent" | "confirmed" | "delivered" => Some(SendStatus::Confirmed),
            "unknown" => Some(SendStatus::Unknown),
            "failed" | "rejected" => Some(SendStatus::Failed),
            "partial" => Some(SendStatus::Partial),
            "unverified" => Some(SendStatus::Unverified),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, SendStatus::Confirmed | SendStatus::Failed)
    }

    pub fn is_resolved(self) -> bool {
        matches!(self, SendStatus::Confirmed)
    }

    pub fn is_unresolved(self) -> bool {
        matches!(
            self,
            SendStatus::Pending | SendStatus::Unknown | SendStatus::Unverified
        )
    }

    pub fn may_auto_retry(self) -> bool {
        matches!(self, SendStatus::Failed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptAuditAction {
    Created,
    Dispatched,
    RetryScheduled,
    RetryAttempted,
    Confirmed,
    ConfirmedByEcho,
    ConfirmedByReconcile,
    Unknown,
    Failed,
    Partial,
    Dismissed,
    ReconcileAttempt,
}

impl ReceiptAuditAction {
    pub fn as_str(self) -> &'static str {
        match self {
            ReceiptAuditAction::Created => "created",
            ReceiptAuditAction::Dispatched => "dispatched",
            ReceiptAuditAction::RetryScheduled => "retry_scheduled",
            ReceiptAuditAction::RetryAttempted => "retry_attempted",
            ReceiptAuditAction::Confirmed => "confirmed",
            ReceiptAuditAction::ConfirmedByEcho => "confirmed_by_echo",
            ReceiptAuditAction::ConfirmedByReconcile => "confirmed_by_reconcile",
            ReceiptAuditAction::Unknown => "unknown",
            ReceiptAuditAction::Failed => "failed",
            ReceiptAuditAction::Partial => "partial",
            ReceiptAuditAction::Dismissed => "dismissed",
            ReceiptAuditAction::ReconcileAttempt => "reconcile_attempt",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_parses_legacy_and_contract_spelling() {
        assert_eq!(SendStatus::parse("sent"), Some(SendStatus::Confirmed));
        assert_eq!(SendStatus::parse("confirmed"), Some(SendStatus::Confirmed));
        assert_eq!(SendStatus::Confirmed.as_str(), "sent");
        assert_eq!(SendStatus::Confirmed.state(), "confirmed");
        assert!(SendStatus::Unknown.is_unresolved());
        assert!(!SendStatus::Unknown.may_auto_retry());
        assert!(SendStatus::Failed.may_auto_retry());
    }
}
