#![allow(dead_code)]
use super::*;

pub(crate) fn row_str(row: &[SqlVal], i: usize) -> &str {
    acumen_outbox::row_str(row, i)
}

pub(crate) fn row_int(row: &[SqlVal], i: usize) -> i64 {
    acumen_outbox::row_int(row, i)
}

pub fn by_id(app: &App, receipt_id: &str) -> Option<Value> {
    app.outbox.by_id(receipt_id)
}

pub fn by_idem(app: &App, idem_key: &str) -> Option<Value> {
    app.outbox.by_idem(idem_key)
}

pub fn by_op_scoped(app: &App, feature: &str, op_id: &str) -> Option<Value> {
    app.outbox.by_op_scoped(feature, op_id)
}

pub fn list_filtered(
    app: &App,
    status: Option<&str>,
    limit: usize,
    include_dismissed: bool,
) -> Vec<Value> {
    app.outbox.list_filtered(&ReceiptQuery {
        status: status.map(str::to_string),
        limit,
        include_dismissed,
    })
}

pub fn failed_counts(app: &App) -> (usize, usize) {
    app.outbox.failed_counts()
}

pub fn unresolved_count(app: &App) -> usize {
    app.outbox.unresolved_count()
}

pub fn dismiss_receipt(app: &App, receipt_id: &str) -> Result<Value, String> {
    app.outbox.dismiss_receipt(receipt_id)
}

pub fn dismiss_all_failed(app: &App) -> Result<usize, String> {
    app.outbox.dismiss_all_scope("failed")
}

pub fn dismiss_all_scope(app: &App, scope: &str) -> Result<usize, String> {
    app.outbox.dismiss_all_scope(scope)
}

pub fn unresolved(app: &App, limit: usize) -> Vec<Value> {
    app.outbox.unresolved(limit)
}

pub fn audit_trail(app: &App, receipt_id: &str, limit: usize) -> Vec<Value> {
    app.outbox.audit_trail(receipt_id, limit)
}
