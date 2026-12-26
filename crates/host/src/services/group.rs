use super::*;

pub(crate) async fn recall_message(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "recall_message")?;
    let grant = require_grant(app, worker, &params)?;
    let message_id = params
        .get("message_id")
        .and_then(Value::as_str)
        .unwrap_or("");
    if message_id.is_empty() {
        return Err(ProtoError::new("bad_params", "message_id required"));
    }
    if let Some(cap) = app.satori.capability(&grant.login_id) {
        if !cap.supports_method("message.delete") || cap.is_unsupported("message.delete") {
            return Err(ProtoError::new(
                "unsupported",
                "adapter does not advertise message.delete",
            ));
        }
    }
    let result = app.satori.call_api(&grant.login_id, "message.delete", json!({
        "message_id": message_id, "channel_id": grant.channel_id, "group_id": grant.group_id,
    })).await;
    match result {
        Ok(value) => {
            let detail =
                json!({"action": "recall", "message_id": message_id, "actor": grant.actor})
                    .to_string();
            let _ = app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    SqlVal::Int(crate::util::now_secs()),
                    SqlVal::Text(grant.actor.user_id.clone()),
                    SqlVal::Text("recall".into()),
                    SqlVal::Text(detail),
                ],
            );
            crate::eventlog::action(
                app,
                &grant,
                grant.group_id.as_deref().unwrap_or(""),
                "action.recall",
                "",
                "",
                json!({"message_id": message_id}),
            );
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}

pub(crate) async fn group_action(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "group_action")?;
    let grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let group_id = params.get("group_id").and_then(Value::as_str).unwrap_or("");
    let allowed = grant.group_id.as_deref() == Some(group_id)
        || grant.allowed_targets.iter().any(|t| t == group_id)
        || worker.manifest.requires_permission("broadcast");
    if group_id.is_empty() || !allowed {
        return Err(ProtoError::new(
            "cross_group_denied",
            "action target is outside this invocation grant",
        ));
    }
    let user_id = params.get("user_id").and_then(Value::as_str).unwrap_or("");
    if user_id.is_empty() {
        return Err(ProtoError::new("bad_params", "user_id required"));
    }
    let op_id = params
        .get("op_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if !op_id.is_empty() {
        let key = format!("action:{op_id}");
        if let Ok(rows) = app
            .db
            .query("SELECT value FROM meta WHERE key = ?", &[SqlVal::Text(key)])
        {
            if let Some(v) = rows
                .first()
                .and_then(|r| r.first())
                .map(|v| v.as_str().to_string())
            {
                return Ok(serde_json::from_str(&v)
                    .unwrap_or_else(|_| json!({"ok": true, "replayed": true})));
            }
        }
    }
    let (method, body, event_topic, event_meta) = match action {
        "kick" => {
            let permanent = params
                .get("permanent")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            (
                "guild.member.kick",
                json!({"guild_id": group_id, "user_id": user_id, "permanent": permanent}),
                "action.kick",
                json!({"permanent": permanent}),
            )
        }
        "mute" => {
            let minutes = params
                .get("minutes")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .min(43200);
            (
                "guild.member.mute",
                json!({"guild_id": group_id, "user_id": user_id, "duration": minutes * 60 * 1000}),
                "action.mute",
                json!({"duration_ms": minutes * 60 * 1000}),
            )
        }
        other => {
            return Err(ProtoError::new(
                "bad_params",
                format!("unsupported group action {other}"),
            ));
        }
    };
    if let Some(cap) = app.satori.capability(&grant.login_id) {
        if !cap.supports_method(method) || cap.is_unsupported(method) {
            return Err(ProtoError::new(
                "unsupported",
                format!("adapter does not advertise {method}"),
            ));
        }
    }
    match app.satori.call_api(&grant.login_id, method, body).await {
        Ok(value) => {
            crate::eventlog::action(app, &grant, group_id, event_topic, user_id, "", event_meta);
            let detail = json!({"action": action, "group_id": group_id, "user_id": user_id, "actor": grant.actor, "result": value}).to_string();
            let _ = app.db.execute(
                "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
                &[
                    SqlVal::Int(crate::util::now_secs()),
                    SqlVal::Text(grant.actor.user_id.clone()),
                    SqlVal::Text(action.to_string()),
                    SqlVal::Text(detail),
                ],
            );
            if !op_id.is_empty() {
                let saved = json!({"ok": true, "result": value}).to_string();
                let _ = app.db.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES(?, ?)",
                    &[SqlVal::Text(format!("action:{op_id}")), SqlVal::Text(saved)],
                );
            }
            Ok(json!({"ok": true, "result": value}))
        }
        Err(error) => Err(ProtoError::new(
            if error.ambiguous {
                "action_unknown"
            } else {
                "action_failed"
            },
            error.message,
        )),
    }
}
