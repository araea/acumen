use super::*;

pub(crate) async fn self_config_update(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let patch = params.get("config").cloned().unwrap_or(Value::Null);
    if !patch.is_object() {
        return Err(ProtoError::new(
            "bad_params",
            "config patch must be an object",
        ));
    }
    let patch_text = patch.to_string();
    let report = app
        .update_plugin_config(&worker.feature, patch)
        .await
        .map_err(|e| ProtoError::new("config_failed", e))?;
    if !report.ok {
        let errs: Vec<String> = report
            .errors
            .iter()
            .map(|e| format!("{}: {}", e.key, e.message))
            .collect();
        return Err(ProtoError::new(
            "bad_config",
            format!("配置校验未通过：{}", errs.join("；")),
        ));
    }
    let detail = json!({"feature": worker.feature, "changed": report.changed_fields, "patch": crate::configapi::redact_toml_text(&patch_text.chars().take(600).collect::<String>())});
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            SqlVal::Int(crate::util::now_secs()),
            SqlVal::Text(format!("plugin:{}", worker.feature)),
            SqlVal::Text("plugin.self_config".into()),
            SqlVal::Text(detail.to_string()),
        ],
    );
    Ok(json!({"ok": true, "config": report.config, "changed_fields": report.changed_fields}))
}

/// acumen_command：把一条 acumen 插件指令当作授权范围内那位用户亲手发进当前会话，
/// 走完整流水线，并收集这一趟插件真正发出的内容（文本/图片/文件）作为回执。

pub(crate) async fn command_proxy(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "command_proxy")?;
    let grant = require_grant(app, worker, &params)?;
    let raw = params
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if raw.is_empty() {
        return Err(ProtoError::new("bad_params", "command required"));
    }
    if raw.chars().count() > 2000 {
        return Err(ProtoError::new("bad_params", "command too long"));
    }
    let as_user = params
        .get("as_user_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&grant.actor.user_id);
    let peer = crate::receipts::strip_private_prefix(&grant.channel_id).to_string();
    let private = grant.group_id.is_none();
    if as_user != grant.actor.user_id && !(private && as_user == peer) {
        return Err(ProtoError::new(
            "permission_denied",
            "as_user_id must be the current asker",
        ));
    }
    if grant.channel_id.is_empty() {
        return Err(ProtoError::new(
            "bad_params",
            "command_proxy needs a live conversation context",
        ));
    }
    let index = app.index();
    let mut text = raw.clone();
    if index.parse_command(&text).is_none() {
        let mut found = None;
        for prefix in &index.prefixes {
            if prefix.is_empty() {
                continue;
            }
            let candidate = format!("{prefix}{raw}");
            if index.parse_command(&candidate).is_some() {
                found = Some(candidate);
                break;
            }
        }
        text = found
            .ok_or_else(|| ProtoError::new("bad_params", format!("未识别的 acumen 指令：{raw}")))?;
    }
    let message_id = {
        let rows = if let Some(group) = grant.group_id.as_deref().filter(|s| !s.is_empty()) {
            app.db.query("SELECT message_id FROM messages WHERE group_id = ? AND message_id != '' ORDER BY timestamp DESC, id DESC LIMIT 1", &[SqlVal::Text(group.to_string())])
        } else {
            app.db.query("SELECT message_id FROM messages WHERE channel_id = ? AND message_id != '' ORDER BY timestamp DESC, id DESC LIMIT 1", &[SqlVal::Text(grant.channel_id.clone())])
        };
        rows.ok()
            .and_then(|r| {
                r.first()
                    .and_then(|row| row.first())
                    .map(|v| v.as_str().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| format!("acumen-command-{}", crate::util::now_ms()))
    };
    let mut raw_payload = json!({
        "id": message_id, "type": "message-created", "platform": grant.platform, "self_id": grant.self_id,
        "timestamp": crate::util::now_ms(),
        "message": {"id": message_id, "content": text, "channel": {"id": grant.channel_id, "type": if private { 1 } else { 0 }}},
        "channel": {"id": grant.channel_id, "type": if private { 1 } else { 0 }},
        "user": {"id": as_user},
    });
    if let Some(group) = grant.group_id.as_deref().filter(|s| !s.is_empty()) {
        raw_payload["guild"] = json!({"id": group});
        raw_payload["message"]["guild"] = json!({"id": group});
        if !grant.login_id.is_empty() {
            if let Ok(member) = app
                .satori
                .call_api(
                    &grant.login_id,
                    "guild.member.get",
                    json!({"guild_id": group, "user_id": as_user}),
                )
                .await
            {
                raw_payload["member"] = member;
                if let Some(roles) = raw_payload
                    .pointer("/member/roles")
                    .and_then(Value::as_array)
                    .cloned()
                {
                    raw_payload["message"]["member"] =
                        json!({"user": {"id": as_user}, "roles": roles});
                }
            }
        }
    }
    let event_id = format!("proxy:{}:{}", worker.feature, crate::util::random_hex(8));
    let reply_to = params
        .get("reply_to")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let event = crate::event::InboundEvent {
        topic: "message.created".into(),
        event_id: event_id.clone(),
        platform: grant.platform.clone(),
        adapter: grant.adapter.clone(),
        login_id: grant.login_id.clone(),
        self_id: grant.self_id.clone(),
        channel_id: grant.channel_id.clone(),
        group_id: grant.group_id.clone(),
        user_id: as_user.to_string(),
        message_id: message_id.clone(),
        text: text.clone(),
        reply_to: reply_to.clone(),
        segments: json!([{"type": "text", "data": {"text": text}}]),
        raw: raw_payload,
        timestamp: crate::util::now_secs(),
        received_at: crate::util::now_ms(),
        is_self: false,
        manual_self: false,
        actor: Some(acumen_sdk::Actor {
            user_id: as_user.to_string(),
            login_id: grant.login_id.clone(),
            platform: grant.platform.clone(),
            channel_id: grant.channel_id.clone(),
            group_id: grant.group_id.clone(),
            on_behalf_of: None,
            call_chain: vec![format!("proxy:{}", worker.feature)],
        }),
        call_chain: vec![format!("proxy:{}", worker.feature)],
        skip_features: vec![worker.feature.clone()],
        session_id: grant.session_id.clone(),
        session_epoch: grant.session_epoch,
        sequence: 0,
        echo_of: None,
        late_session: false,
        user_official: false,
    };
    let outcome =
        tokio::time::timeout(Duration::from_secs(30), app.clone().process_event(event)).await;
    let action = match outcome {
        Ok(result) => match result.action {
            acumen_sdk::EventAction::Continue => "continue",
            acumen_sdk::EventAction::Consume => "consume",
            acumen_sdk::EventAction::Stop => "stop",
        },
        Err(_) => {
            return Ok(
                json!({"ok": false, "error": "指令执行超时（插件可能仍在处理）", "sent": sent_records(app, &event_id)}),
            );
        }
    };
    let sent = sent_records(app, &event_id);
    Ok(json!({"ok": true, "action": action, "sent": sent}))
}

pub(crate) fn sent_records(app: &Arc<App>, event_id: &str) -> Vec<Value> {
    app.outbound_for_event(event_id)
        .into_iter()
        .map(|r| {
            json!({
                "kind": r.kind, "text": r.text, "message_ids": r.message_ids,
                "channel_id": r.channel_id, "group_id": r.group_id, "feature": r.feature,
            })
        })
        .collect()
}

/// 给智能体/管理工具用的插件管理接口：查看状态与配置（密钥脱敏）、启停、改配置、恢复默认。
/// 需要 package 声明 plugin_admin 权限；能否对谁开放由调用插件（如 oai 的 admins）判断。

pub(crate) async fn plugin_admin(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "plugin_admin")?;
    let _grant = require_grant(app, worker, &params)?;
    let action = params.get("action").and_then(Value::as_str).unwrap_or("");
    let state = app.state.read().unwrap_or_else(|e| e.into_inner()).clone();
    let config = app.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let find_pkg = |name: &str| -> Option<(String, crate::pkg::InstalledPackage)> {
        let key = name.trim().to_ascii_lowercase();
        for (id, pkg) in &state.packages {
            let feature = pkg
                .manifest
                .feature_ids()
                .into_iter()
                .next()
                .unwrap_or_default();
            if id.eq_ignore_ascii_case(&key)
                || feature.eq_ignore_ascii_case(&key)
                || pkg.manifest.id.eq_ignore_ascii_case(&key)
                || pkg.manifest.display_name.eq_ignore_ascii_case(name.trim())
            {
                return Some((feature, pkg.clone()));
            }
        }
        None
    };
    let feature_config = |feature: &str| -> Value {
        let table = config.plugin_table(feature);
        crate::index::toml_to_json(&toml::Value::Table(table))
    };
    match action {
        "list" => {
            let filter = params
                .get("filter")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let mut plugins = Vec::new();
            let mut entries: Vec<(String, crate::pkg::InstalledPackage)> = state
                .packages
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            for (_id, pkg) in entries {
                let feature = pkg
                    .manifest
                    .feature_ids()
                    .into_iter()
                    .next()
                    .unwrap_or_default();
                let enabled = config
                    .plugins
                    .get(&feature)
                    .and_then(|v| v.as_table())
                    .and_then(|t| t.get("enabled"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if filter == "on" && !enabled {
                    continue;
                }
                if filter == "off" && enabled {
                    continue;
                }
                if !filter.is_empty() && filter != "on" && filter != "off" {
                    let hay = format!(
                        "{} {} {} {}",
                        pkg.manifest.id, feature, pkg.manifest.display_name, pkg.manifest.summary
                    )
                    .to_lowercase();
                    if !hay.contains(&filter) {
                        continue;
                    }
                }
                plugins.push(json!({
                    "id": pkg.manifest.id, "feature": feature, "name": pkg.manifest.display_name,
                    "enabled": enabled, "version": pkg.manifest.version, "epoch": pkg.manifest.version_epoch,
                    "summary": pkg.manifest.summary,
                }));
            }
            Ok(json!({"ok": true, "plugins": plugins}))
        }
        "show" | "defaults" | "diff" => {
            let name = params.get("plugin").and_then(Value::as_str).unwrap_or("");
            let Some((feature, pkg)) = find_pkg(name) else {
                return Err(ProtoError::new("not_found", format!("未找到插件：{name}")));
            };
            let defaults = acumen_proto::schema_defaults(&pkg.manifest.config);
            let current = feature_config(&feature);
            let mut value = if action == "defaults" {
                defaults.clone()
            } else if action == "diff" {
                let cur = feature_config(&feature);
                let mut out = serde_json::Map::new();
                if let (Some(c), Some(d)) = (cur.as_object(), defaults.as_object()) {
                    for (k, dv) in d {
                        let cv = c.get(k).cloned().unwrap_or(Value::Null);
                        if &cv != dv {
                            out.insert(k.clone(), json!({"current": acumen_proto::redact_value(&pkg.manifest.config, &Value::Object([(k.clone(), cv)].into_iter().collect())).get(k), "default": dv}));
                        }
                    }
                }
                Value::Object(out)
            } else {
                current.clone()
            };
            if let Some(path) = params
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mut cur = value;
                for seg in path.split('.') {
                    let Some(next) = cur.get(seg).cloned() else {
                        return Err(ProtoError::new(
                            "not_found",
                            format!("配置路径不存在：{path}"),
                        ));
                    };
                    cur = next;
                }
                value = cur;
            }
            let shown = if action == "show" {
                acumen_proto::redact_value(&pkg.manifest.config, &value)
            } else {
                value
            };
            Ok(
                json!({"ok": true, "plugin": feature, "name": pkg.manifest.display_name, "config": shown}),
            )
        }
        "status" => {
            let enabled = config
                .plugins
                .iter()
                .filter(|(_, v)| {
                    v.as_table()
                        .and_then(|t| t.get("enabled"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true)
                })
                .count();
            Ok(
                json!({"ok": true, "version": env!("CARGO_PKG_VERSION"), "packages": state.packages.len(), "enabled": enabled,
                "uptime_seconds": crate::util::now_secs() - app.started_at as i64, "host_sha256": app.host_sha256}),
            )
        }
        "enable" | "disable" => {
            let on = action == "enable";
            let names = params
                .get("plugins")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let single = params
                .get("plugin")
                .and_then(Value::as_str)
                .map(|s| vec![json!(s)])
                .unwrap_or_default();
            let mut results = Vec::new();
            for item in names.iter().chain(single.iter()) {
                let Some(name) = item.as_str() else {
                    continue;
                };
                let Some((feature, _pkg)) = find_pkg(name) else {
                    results.push(json!({"plugin": name, "ok": false, "error": "未找到插件"}));
                    continue;
                };
                if !on && (feature == "oai" || feature == worker.feature) {
                    results.push(json!({"plugin": feature, "ok": false, "error": "不能通过智能体停用 oai 或自身"}));
                    continue;
                }
                match app.set_feature_enabled(&feature, on).await {
                    Ok(()) => results.push(json!({"plugin": feature, "ok": true, "enabled": on})),
                    Err(e) => results.push(json!({"plugin": feature, "ok": false, "error": e})),
                }
            }
            Ok(
                json!({"ok": results.iter().all(|r| r.get("ok").and_then(Value::as_bool) == Some(true)), "results": results}),
            )
        }
        "set" => {
            let name = params.get("plugin").and_then(Value::as_str).unwrap_or("");
            let Some((feature, pkg)) = find_pkg(name) else {
                return Err(ProtoError::new("not_found", format!("未找到插件：{name}")));
            };
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if path.is_empty() {
                return Err(ProtoError::new("bad_params", "set 需要 path"));
            }
            let low = path.to_ascii_lowercase();
            if (feature == "oai"
                && (low.starts_with("providers")
                    || low.starts_with("search.backends")
                    || low.starts_with("api_key")
                    || low.starts_with("deepseek")))
                || acumen_proto::secret_like_key(low.rsplit('.').next().unwrap_or(&low))
            {
                return Err(ProtoError::new(
                    "permission_denied",
                    "凭据、供应商与搜索后端配置不通过该入口修改",
                ));
            }
            let raw_value = params.get("value").cloned().unwrap_or(Value::Null);
            let top = path.split('.').next().unwrap_or(path);
            let string_field = pkg.manifest.config.iter().any(|f| {
                f.key == top && matches!(f.kind.as_str(), "string" | "secret" | "text" | "enum")
            });
            let value = match raw_value {
                Value::String(text) => {
                    if string_field {
                        Value::String(text)
                    } else {
                        serde_json::from_str(&text).unwrap_or(Value::String(text))
                    }
                }
                other => other,
            };
            let mut incoming = Value::Object(serde_json::Map::new());
            let segs: Vec<&str> = path.split('.').collect();
            let mut leaf = value;
            // 逐层反向套成对象；数组下标形式如 list.0 暂不支持，直接整体替换顶层即可。
            for seg in segs.iter().rev() {
                let mut map = serde_json::Map::new();
                map.insert((*seg).to_string(), leaf);
                leaf = Value::Object(map);
            }
            incoming = leaf;
            let report = app
                .update_plugin_config(&feature, incoming)
                .await
                .map_err(|e| ProtoError::new("config_failed", e))?;
            Ok(
                json!({"ok": report.ok, "plugin": feature, "path": path, "errors": report.errors, "warnings": report.warnings}),
            )
        }
        "reset" => {
            let name = params.get("plugin").and_then(Value::as_str).unwrap_or("");
            let Some((feature, pkg)) = find_pkg(name) else {
                return Err(ProtoError::new("not_found", format!("未找到插件：{name}")));
            };
            let path = params
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if path.is_empty() && matches!(feature.as_str(), "oai" | "ambient") {
                return Err(ProtoError::new(
                    "bad_params",
                    "该插件不能整份复位，请指明要复位哪一项（path）",
                ));
            }
            let defaults = acumen_proto::schema_defaults(&pkg.manifest.config);
            let incoming = if path.is_empty() {
                let mut m = defaults.as_object().cloned().unwrap_or_default();
                m.retain(|k, _| !acumen_proto::secret_like_key(k));
                Value::Object(m)
            } else {
                let top = path.split('.').next().unwrap_or(path);
                match defaults.get(top) {
                    Some(v) => {
                        let mut map = serde_json::Map::new();
                        map.insert(path.to_string(), v.clone());
                        Value::Object(map)
                    }
                    None => return Err(ProtoError::new("bad_params", "该配置项没有默认值")),
                }
            };
            let report = app
                .update_plugin_config(&feature, incoming)
                .await
                .map_err(|e| ProtoError::new("config_failed", e))?;
            Ok(json!({"ok": report.ok, "plugin": feature, "path": path, "errors": report.errors}))
        }
        "restart" => {
            Ok(json!({"ok": false, "error": "重启请通过本机控制台或 CLI 操作（acumen restart）"}))
        }
        other => Err(ProtoError::new(
            "bad_params",
            format!("未知插件管理动作：{other}"),
        )),
    }
}

pub(crate) fn log_service(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    let _grant = require_grant(app, worker, &params)?;
    let level = params
        .get("level")
        .and_then(Value::as_str)
        .unwrap_or("info");
    let message = params.get("message").and_then(Value::as_str).unwrap_or("");
    append_log(
        &app.instance.logs_dir(),
        &worker.feature,
        &format!("{level}: {message}"),
    );
    Ok(json!({"ok": true}))
}
