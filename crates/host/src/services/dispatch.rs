use super::*;

pub(crate) async fn matcher_wait(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let grant = require_grant(app, worker, &params)?;
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(30_000);
    app.matcher
        .wait_for(worker, &grant, &params, timeout_ms)
        .await
}

pub(crate) async fn service_call(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "service")?;
    let grant = require_grant(app, worker, &params)?;
    let service = params
        .get("service")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "service required"))?;
    let method = params
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "method required"))?;
    let inner = params.get("params").cloned().unwrap_or_else(|| json!({}));
    let use_decl = worker
        .manifest
        .uses
        .iter()
        .find(|u| u.name == service)
        .ok_or_else(|| {
            ProtoError::new(
                "service_not_declared",
                format!("package does not declare use of service {service}"),
            )
        })?;
    let index = app.index();
    let provider = index
        .features
        .values()
        .filter(|f| f.enabled && f.manifest.provides.iter().any(|p| p == service))
        .min_by(|a, b| a.feature.cmp(&b.feature))
        .cloned();
    let Some(provider) = provider else {
        let fallback = if use_decl.optional {
            use_decl.fallback.clone()
        } else {
            String::new()
        };
        return Err(ProtoError::new(
            "dependency_unavailable",
            if fallback.is_empty() {
                format!("service {service} is unavailable")
            } else {
                format!("service {service} is unavailable; fallback: {fallback}")
            },
        ));
    };
    if provider.feature == worker.feature {
        return Err(ProtoError::new(
            "cycle",
            "service cannot call its own provider",
        ));
    }
    let frontier = format!("service:{service}.{method}");
    let mut chain = grant.actor.call_chain.clone();
    if chain
        .iter()
        .any(|c| c.contains(&format!("service:{service}")))
    {
        return Err(ProtoError::new("cycle", "service call cycle detected"));
    }
    chain.push(frontier);
    let provider_worker = app.supervisor.ensure(app, &provider.feature).await?;
    let mut actor = grant.actor.clone();
    actor.call_chain = chain;
    actor.on_behalf_of = Some(format!("{}:{}", worker.feature, grant.actor.user_id));
    let token = app.create_grant(Grant {
        feature: provider.feature.clone(),
        package_id: provider_worker.package_id.clone(),
        worker_id: provider_worker.worker_id,
        generation: provider_worker.generation,
        login_id: grant.login_id.clone(),
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        self_id: grant.self_id.clone(),
        channel_id: grant.channel_id.clone(),
        group_id: grant.group_id.clone(),
        actor,
        event_id: grant.event_id.clone(),
        topic: "service".into(),
        trigger_message_id: grant.trigger_message_id.clone(),
        allowed_targets: Vec::new(),
        created_at: crate::util::now_secs() as u64,
        job_id: grant.job_id.clone(),
        deadline_at_ms: grant.deadline_at_ms,
        session_id: grant.session_id.clone(),
        session_epoch: grant.session_epoch,
    });
    let timeout_ms = params
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .clamp(100, 180_000);
    let result = provider_worker
        .call(
            "service_call",
            json!({"token": token, "service": service, "method": method, "params": inner}),
            timeout_ms,
        )
        .await;
    app.revoke_grant(&token);
    result
}

pub(crate) fn matcher_submit(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let grant = require_grant(app, worker, &params)?;
    let _ = app;
    app.matcher.submit(worker, &grant, &params)
}

pub(crate) fn matcher_cancel(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "matcher")?;
    let _grant = require_grant(app, worker, &params)?;
    let wait_id = params
        .get("wait_id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "wait_id required"))?;
    let removed = app.matcher.cancel(&worker.feature, wait_id);
    Ok(json!({"ok": true, "removed": removed}))
}
