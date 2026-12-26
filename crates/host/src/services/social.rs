use super::*;

pub(crate) fn sticker_gate(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: &Value,
) -> Result<(), ProtoError> {
    require_perm(worker, "send_file")?;
    let _ = require_grant(app, worker, params)?;
    Ok(())
}

pub(crate) fn sticker_id(params: &Value) -> Result<u32, ProtoError> {
    let raw = params.get("id").and_then(|v| {
        v.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
            v.as_str()
                .and_then(|s| s.trim().trim_start_matches('#').parse::<u32>().ok())
        })
    });
    raw.ok_or_else(|| ProtoError::new("bad_params", "sticker id required"))
}

pub(crate) fn sticker_list(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    Ok(crate::social::list_json(&app.instance))
}

pub(crate) async fn sticker_import(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let rel = params
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if rel.is_empty() {
        return Err(ProtoError::new("bad_params", "path required"));
    }
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    let _ = std::fs::create_dir_all(&plugin_data);
    let meta = crate::social::ImportMeta {
        label: params
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        source: params
            .get("source")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&worker.feature)
            .to_string(),
        group: params
            .get("group")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        from_user: params
            .get("from_user")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        replace_label: params
            .get("replace_label")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let max = params.get("max").and_then(Value::as_u64).unwrap_or(0) as usize;
    let (entry, duplicate) =
        crate::social::import_from_plugin_path(&app.instance, &plugin_data, rel, meta, max)
            .await
            .map_err(|e| {
                ProtoError::new(
                    match e {
                        crate::social::SocialError::Bad(_) => "bad_params",
                        crate::social::SocialError::NotFound(_) => "not_found",
                        crate::social::SocialError::Internal(_) => "io",
                    },
                    e.to_string(),
                )
            })?;
    Ok(json!({"ok": true, "duplicate": duplicate, "sticker": entry.public()}))
}

pub(crate) async fn sticker_export(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    let _ = std::fs::create_dir_all(&plugin_data);
    crate::social::export_to_plugin(&app.instance, id, &plugin_data).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })
}

pub(crate) fn sticker_stage(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    crate::social::stage_for_plugin(&app.instance, id, &plugin_data).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })
}

pub(crate) fn sticker_auto_label(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let label = params.get("label").and_then(Value::as_str).unwrap_or("");
    let digest = params.get("digest").and_then(Value::as_str).unwrap_or("");
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (entry, changed) = crate::social::apply_auto_label(&app.instance, id, digest, label, force)
        .map_err(|e| {
            ProtoError::new(
                match e {
                    crate::social::SocialError::Bad(_) => "bad_params",
                    crate::social::SocialError::NotFound(_) => "not_found",
                    crate::social::SocialError::Internal(_) => "io",
                },
                e.to_string(),
            )
        })?;
    Ok(json!({ "ok": true, "changed": changed, "sticker": entry.public() }))
}

pub(crate) fn sticker_update(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    let label = params.get("label").and_then(Value::as_str).unwrap_or("");
    let entry = crate::social::update_label(&app.instance, id, label).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })?;
    Ok(json!({"ok": true, "sticker": entry.public()}))
}

pub(crate) fn sticker_delete(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    sticker_gate(app, worker, &params)?;
    let id = sticker_id(&params)?;
    crate::social::delete(&app.instance, id).map_err(|e| {
        ProtoError::new(
            match e {
                crate::social::SocialError::Bad(_) => "bad_params",
                crate::social::SocialError::NotFound(_) => "not_found",
                crate::social::SocialError::Internal(_) => "io",
            },
            e.to_string(),
        )
    })
}
