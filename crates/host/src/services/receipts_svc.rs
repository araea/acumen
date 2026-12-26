use super::*;

pub(crate) fn receipt_grant(worker: &Arc<Worker>) -> Result<(), ProtoError> {
    if worker.manifest.requires_permission("send_message")
        || worker.manifest.requires_permission("send_file")
    {
        Ok(())
    } else {
        Err(ProtoError::new(
            "permission_denied",
            "package did not declare send_message or send_file",
        ))
    }
}

pub(crate) fn find_receipt_for_plugin(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<Option<Value>, ProtoError> {
    if let Some(id) = params
        .get("receipt_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let found = crate::receipts::by_id(app, id);
        return Ok(found.filter(|v| {
            v.get("feature").and_then(Value::as_str).is_none()
                || found_matches_feature(app, v, &worker.feature)
        }));
    }
    if let Some(op_id) = params
        .get("op_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Ok(crate::receipts::by_op_scoped(app, &worker.feature, op_id));
    }
    Ok(None)
}

pub(crate) fn found_matches_feature(app: &Arc<App>, receipt: &Value, feature: &str) -> bool {
    let id = receipt
        .get("receipt_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if id.is_empty() {
        return false;
    }
    let rows = app
        .db
        .query(
            "SELECT feature FROM receipts WHERE receipt_id = ? LIMIT 1",
            &[SqlVal::Text(id.to_string())],
        )
        .unwrap_or_default();
    rows.first()
        .and_then(|r| r.first())
        .is_some_and(|f| f.as_str() == feature)
}

pub(crate) fn receipt_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    receipt_grant(worker)?;
    let _grant = require_grant(app, worker, &params)?;
    let receipt = find_receipt_for_plugin(app, worker, &params)?;
    Ok(json!({"receipt": receipt}))
}

pub(crate) async fn receipt_reconcile(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    receipt_grant(worker)?;
    let _grant = require_grant(app, worker, &params)?;
    let Some(receipt) = find_receipt_for_plugin(app, worker, &params)? else {
        return Err(ProtoError::new("not_found", "receipt not found"));
    };
    let id = receipt
        .get("receipt_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let updated = crate::receipts::reconcile(app, &id)
        .await
        .map_err(|e| ProtoError::new("reconcile", e))?;
    Ok(json!({"receipt": updated}))
}
