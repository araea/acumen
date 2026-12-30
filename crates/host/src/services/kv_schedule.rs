use super::*;

pub(crate) fn kv_get(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    let rows = app
        .db
        .query(
            "SELECT value FROM kv WHERE feature = ? AND key = ?",
            &[
                SqlVal::Text(worker.feature.clone()),
                SqlVal::Text(key.to_string()),
            ],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    let value = rows
        .first()
        .and_then(|r| r.first())
        .map(|v| serde_json::from_str::<Value>(v.as_str()).unwrap_or(Value::Null))
        .unwrap_or(Value::Null);
    Ok(json!({"value": value}))
}

pub(crate) fn kv_set(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    if key.len() > 200 {
        return Err(ProtoError::new("bad_params", "key too long"));
    }
    let value = params.get("value").cloned().unwrap_or(Value::Null);
    let encoded =
        serde_json::to_string(&value).map_err(|e| ProtoError::new("bad_params", e.to_string()))?;
    if encoded.len() > 512 * 1024 {
        return Err(ProtoError::new("bad_params", "value too large"));
    }
    app.db.execute(
        "INSERT INTO kv(feature, plugin_id, key, value, updated_at) VALUES(?,?,?,?,?) ON CONFLICT(feature, key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        &[SqlVal::Text(worker.feature.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(key.to_string()), SqlVal::Text(encoded), SqlVal::Int(crate::util::now_secs())],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

pub(crate) fn kv_del(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "kv")?;
    let _grant = require_grant(app, worker, &params)?;
    let key = params
        .get("key")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "key required"))?;
    app.db
        .execute(
            "DELETE FROM kv WHERE feature = ? AND key = ?",
            &[
                SqlVal::Text(worker.feature.clone()),
                SqlVal::Text(key.to_string()),
            ],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}

pub(crate) fn schedule_set(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 80)
        .ok_or_else(|| ProtoError::new("bad_params", "schedule id required"))?;
    let every = params
        .get("every_seconds")
        .and_then(Value::as_u64)
        .ok_or_else(|| ProtoError::new("bad_params", "every_seconds required"))?;
    if every < 5 {
        return Err(ProtoError::new("bad_params", "every_seconds must be >= 5"));
    }
    if params
        .get("channel_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .is_none()
        && grant.channel_id.is_empty()
    {
        return Err(ProtoError::new(
            "bad_params",
            "channel_id required for schedule",
        ));
    }
    let requested_login = params
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_platform = params
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_adapter = params
        .get("adapter")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // 调度任务必须绑定明确的发送账号/平台；事件上下文的定时任务沿用当前登录。
    let (task_login, task_platform, task_adapter, task_self) =
        match (requested_login, requested_platform) {
            (Some(login), platform) => {
                let conn = app.satori.lookup_connection(&login).ok_or_else(|| {
                    ProtoError::new("not_connected", format!("login {login} is not connected"))
                })?;
                if let Some(platform) = platform.as_deref().filter(|p| *p != conn.platform) {
                    return Err(ProtoError::new(
                        "bad_params",
                        format!(
                            "login {login} belongs to platform {}, not {platform}",
                            conn.platform
                        ),
                    ));
                }
                if let Some(adapter) = requested_adapter.as_deref().filter(|a| *a != conn.adapter) {
                    return Err(ProtoError::new(
                        "bad_params",
                        format!("login {login} uses adapter {}, not {adapter}", conn.adapter),
                    ));
                }
                if !grant.login_id.is_empty()
                    && login != grant.login_id
                    && !worker.manifest.requires_permission("broadcast")
                {
                    return Err(ProtoError::new(
                        "cross_scope_denied",
                        "schedule login outside grant",
                    ));
                }
                (
                    login,
                    conn.platform.clone(),
                    conn.adapter.clone(),
                    conn.self_id.clone(),
                )
            }
            (None, Some(platform)) => {
                if !grant.login_id.is_empty()
                    && grant.platform != platform
                    && !worker.manifest.requires_permission("broadcast")
                {
                    return Err(ProtoError::new(
                        "cross_scope_denied",
                        "schedule platform outside grant",
                    ));
                }
                if platform.len() > 64
                    || !platform
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return Err(ProtoError::new("bad_params", "invalid target platform"));
                }
                let adapter = requested_adapter.unwrap_or_default();
                // 已知平台时若只有一个同平台账号，可顺便绑定 login_id；未连接或尚未启动时只保存 platform。
                let live: Vec<String> = app
                    .satori
                    .connections()
                    .into_iter()
                    .filter(|c| {
                        c.platform == platform && (adapter.is_empty() || c.adapter == adapter)
                    })
                    .map(|c| c.login_id)
                    .collect();
                let (login_id, self_id) = match live.as_slice() {
                    [one] => match app.satori.lookup_connection(one) {
                        Some(conn) => (one.clone(), conn.self_id.clone()),
                        None => (one.clone(), String::new()),
                    },
                    _ => (String::new(), String::new()),
                };
                (login_id, platform, adapter, self_id)
            }
            (None, None) => {
                if grant.login_id.is_empty() && grant.platform.is_empty() {
                    return Err(ProtoError::new(
                        "target_platform_required",
                        "schedule requires explicit platform or login_id in background context",
                    ));
                }
                (
                    grant.login_id.clone(),
                    grant.platform.clone(),
                    grant.adapter.clone(),
                    grant.self_id.clone(),
                )
            }
        };
    let mut target_grant = grant.clone();
    target_grant.platform = task_platform.clone();
    target_grant.adapter = task_adapter.clone();
    if !task_login.is_empty() {
        target_grant.login_id = task_login.clone();
    }
    if task_platform != grant.platform {
        target_grant.channel_id = String::new();
    }
    let target = crate::receipts::resolve_target(app, worker, &target_grant, &params)?;
    if target.channel.is_empty() {
        return Err(ProtoError::new(
            "bad_params",
            "channel_id required for schedule",
        ));
    }
    let channel = target.channel.clone();
    let group_id = target.group_id.clone();
    let mut payload = params.get("payload").cloned().unwrap_or_else(|| json!({}));
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("__group_id".into(), json!(group_id));
        obj.insert("__platform".into(), json!(task_platform));
        obj.insert("__adapter".into(), json!(task_adapter));
        obj.insert("__self_id".into(), json!(task_self));
    }
    let payload_text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    let full_id = format!("{}:{}", worker.feature, id);
    let next_run = crate::util::now_secs() + every as i64;
    let now = crate::util::now_secs();
    app.db.execute(
        "INSERT INTO tasks(id, plugin_id, feature, generation, login_id, platform, adapter, channel_id, payload, every_seconds, next_run, active, created_at, updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,1,?,?) ON CONFLICT(id) DO UPDATE SET generation=excluded.generation, login_id=excluded.login_id, platform=excluded.platform, adapter=excluded.adapter, channel_id=excluded.channel_id, payload=excluded.payload, every_seconds=excluded.every_seconds, next_run=excluded.next_run, active=1, updated_at=excluded.updated_at",
        &[SqlVal::Text(full_id.clone()), SqlVal::Text(worker.package_id.clone()), SqlVal::Text(worker.feature.clone()), SqlVal::Int(worker.generation as i64), SqlVal::Text(task_login), SqlVal::Text(task_platform), SqlVal::Text(task_adapter), SqlVal::Text(channel), SqlVal::Text(payload_text), SqlVal::Int(every as i64), SqlVal::Int(next_run), SqlVal::Int(now), SqlVal::Int(now)],
    ).map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"id": id, "next_run": next_run}))
}

pub(crate) fn schedule_once(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ProtoError::new("bad_params", "timer id required"))?;
    if id.len() > 80 {
        return Err(ProtoError::new(
            "bad_params",
            format!("timer id too long ({} > 80 bytes)", id.len()),
        ));
    }
    let id = id.to_string();
    let delay_ms = params
        .get("delay_ms")
        .and_then(Value::as_u64)
        .filter(|v| (1..=60_000).contains(v))
        .ok_or_else(|| ProtoError::new("bad_params", "delay_ms must be 1..=60000"))?;
    let payload = params.get("payload").cloned().unwrap_or_else(|| json!({}));
    let target = crate::receipts::resolve_target(app, worker, &grant, &params)?;
    let channel = target.channel.clone();
    let group_id = target.group_id.clone();
    let feature = worker.feature.clone();
    let stamp = crate::util::now_ms() as i64;
    let event_id = format!("timer:{feature}:{id}:{stamp}");
    let event = crate::event::InboundEvent {
        topic: "timer.fired".into(),
        event_id,
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(),
        channel_id: channel,
        group_id,
        user_id: grant.actor.user_id.clone(),
        message_id: format!("timer:{id}"),
        text: String::new(),
        reply_to: None,
        segments: Value::Null,
        raw: payload,
        timestamp: crate::util::now_secs(),
        received_at: crate::util::now_ms(),
        is_self: false,
        manual_self: false,
        actor: Some(grant.actor.clone()),
        call_chain: Vec::new(),
        skip_features: Vec::new(),
        session_id: grant.session_id.clone(),
        session_epoch: grant.session_epoch,
        sequence: 0,
        echo_of: None,
        late_session: false,
        user_official: false,
    };
    let app2 = app.clone();
    let task_id = id.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        if app2.shutdown.load(Ordering::Relaxed) {
            return;
        }
        if let Err(error) = app2
            .invoke_feature(
                &feature,
                "pipeline",
                &event,
                None,
                crate::pipeline::event_timeout_ms(),
            )
            .await
        {
            app2.log_line(&format!("timer {task_id} for {feature} failed: {error}"));
        }
    });
    Ok(json!({"ok": true, "id": id, "fire_at_ms": stamp + delay_ms as i64}))
}

pub(crate) fn schedule_cancel(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "schedule")?;
    let _grant = require_grant(app, worker, &params)?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtoError::new("bad_params", "schedule id required"))?;
    let full_id = format!("{}:{}", worker.feature, id);
    app.db
        .execute(
            "DELETE FROM tasks WHERE id = ? AND feature = ?",
            &[SqlVal::Text(full_id), SqlVal::Text(worker.feature.clone())],
        )
        .map_err(|e| ProtoError::new("db", e))?;
    Ok(json!({"ok": true}))
}
