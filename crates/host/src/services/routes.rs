use super::*;
use crate::receipts::Target;
use acumen_sdk::TargetRef;

/// Host-owned target handles are the neutral plugin boundary. The adapter/platform fields remain
/// inside `Target` and never cross the plugin RPC response.
pub(crate) fn target_resolve(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "send_message")?;
    let grant = require_grant(app, worker, &params)?;
    let spec = params
        .get("spec")
        .or_else(|| params.get("target"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "target spec required"))?;
    let kind = params
        .get("kind")
        .or_else(|| params.get("target_type"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .unwrap_or(if grant.is_group_context() {
            "group"
        } else {
            "private"
        });
    let mut resolve_params = json!({"target": spec, "target_type": kind});
    if let Some(obj) = resolve_params.as_object_mut()
        && let Some(login_id) = params.get("login_id").and_then(Value::as_str)
    {
        obj.insert("login_id".into(), json!(login_id));
    }
    let target = crate::receipts::resolve_target(app, worker, &grant, &resolve_params)?;
    let handle = app.issue_route(
        &worker.feature,
        worker.worker_id,
        worker.generation,
        target.clone(),
    );
    let target_ref = TargetRef {
        handle,
        kind: if target.is_group() {
            "group"
        } else {
            "private"
        }
        .into(),
        label: Some(
            if target.is_group() {
                "group"
            } else {
                "private"
            }
            .into(),
        ),
    };
    serde_json::to_value(target_ref).map_err(|error| ProtoError::new("internal", error.to_string()))
}

fn route_target(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<Target, ProtoError> {
    let target_ref: TargetRef = serde_json::from_value(
        params
            .get("target_ref")
            .cloned()
            .ok_or_else(|| ProtoError::new("bad_params", "target_ref required"))?,
    )
    .map_err(|error| ProtoError::new("bad_params", format!("invalid target_ref: {error}")))?;
    if !target_ref.is_valid() {
        return Err(ProtoError::new("bad_params", "invalid target_ref"));
    }
    app.route_for_worker(
        &target_ref.handle,
        &worker.feature,
        worker.worker_id,
        worker.generation,
    )
    .ok_or_else(|| {
        ProtoError::new(
            "stale_target",
            "target ref expired or belongs to another worker",
        )
    })
}

pub(crate) async fn message_send(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    mut params: Value,
) -> Result<Value, ProtoError> {
    let token = params
        .get("token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let _grant = require_grant(app, worker, &params)?;
    let target = route_target(app, worker, &params)?;
    let obj = params
        .as_object_mut()
        .ok_or_else(|| ProtoError::new("bad_params", "message.send params must be an object"))?;
    obj.remove("target_ref");
    obj.insert("channel_id".into(), json!(target.channel));
    obj.insert(
        "target_type".into(),
        json!(if target.is_group() {
            "group"
        } else {
            "private"
        }),
    );
    if let Some(group) = target.group_id {
        obj.insert("group_id".into(), json!(group));
    }
    if let Some(user) = target.user_id {
        obj.insert("user_id".into(), json!(user));
    }
    obj.insert("platform".into(), json!(target.platform));
    if !target.login_id.is_empty() {
        obj.insert("login_id".into(), json!(target.login_id));
    }
    // Keep the original invocation grant for permission and scope checks. `send_message` performs
    // the second resolution and receipt transaction, so this path cannot bypass normal delivery.
    obj.insert("token".into(), json!(token));
    crate::receipts::send_message(app, worker, params).await
}

pub(crate) async fn media_upload(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    mut params: Value,
) -> Result<Value, ProtoError> {
    let target = route_target(app, worker, &params)?;
    let obj = params
        .as_object_mut()
        .ok_or_else(|| ProtoError::new("bad_params", "media.upload params must be an object"))?;
    obj.remove("target_ref");
    if !target.login_id.is_empty() {
        obj.insert("login_id".into(), json!(target.login_id));
    }
    obj.insert("platform".into(), json!(target.platform));
    upload_media(app, worker, params).await
}
