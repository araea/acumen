use super::*;

pub(crate) fn resource_open(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "resource id required"))?;
    let decl = worker
        .manifest
        .resources
        .iter()
        .find(|r| r.id == id)
        .ok_or_else(|| ProtoError::new("not_found", format!("undeclared resource {id}")))?;
    let path = worker.dir.join(&decl.path);
    let bytes =
        std::fs::read(&path).map_err(|e| ProtoError::new("io", format!("read resource: {e}")))?;
    if bytes.len() > 8 * 1024 * 1024 {
        return Err(ProtoError::new("too_large", "resource exceeds 8 MiB"));
    }
    if !decl.sha256.is_empty() && crate::util::sha256_hex(&bytes) != decl.sha256 {
        return Err(ProtoError::new(
            "tampered",
            "resource digest does not match manifest",
        ));
    }
    let handle = crate::util::random_hex(12);
    let size = bytes.len();
    app.resources.put(handle.clone(), Arc::new(bytes));
    Ok(json!({"handle": handle, "size": size}))
}

pub(crate) fn resource_read(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    let handle = params
        .get("handle")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "handle required"))?;
    let data = app
        .resources
        .get(handle)
        .ok_or_else(|| ProtoError::new("not_found", "resource handle is closed"))?;
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let len = params
        .get("len")
        .and_then(Value::as_u64)
        .unwrap_or(4096)
        .clamp(1, 65536) as usize;
    if offset > data.len() {
        return Err(ProtoError::new("bad_params", "offset out of range"));
    }
    let end = (offset + len).min(data.len());
    Ok(
        json!({"offset": offset, "len": end - offset, "eof": end >= data.len(), "data_hex": hex::encode(&data[offset..end])}),
    )
}

pub(crate) fn resource_close(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "resource")?;
    let _grant = require_grant(app, worker, &params)?;
    if let Some(handle) = params.get("handle").and_then(Value::as_str) {
        app.resources.remove(handle);
    }
    Ok(json!({"ok": true}))
}
