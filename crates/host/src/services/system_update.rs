use super::*;
use crate::pkg::{InstalledPackage, InstalledState};
use crate::update::{entry_added_permissions, entry_is_newer_for, entry_needs_confirmation};
use acumen_proto::Semver;
use serde_json::{Value, json};
use std::sync::OnceLock;

fn update_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn is_not_found_error(error: &str) -> bool {
    error.contains("404")
        || error.contains("No such file")
        || error.contains("os error 2")
        || error.contains("not found")
}

fn find_pkg(state: &InstalledState, name: &str) -> Option<InstalledPackage> {
    let key = name.trim();
    if key.is_empty() {
        return None;
    }
    let lower = key.to_lowercase();
    if let Some(pkg) = state.packages.get(key) {
        return Some(pkg.clone());
    }
    let matches = |pkg: &InstalledPackage| {
        pkg.manifest.id.eq_ignore_ascii_case(&lower)
            || pkg.manifest.display_name.eq_ignore_ascii_case(key)
            || pkg
                .manifest
                .feature_ids()
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&lower))
    };
    state
        .packages
        .iter()
        .find_map(|(_, pkg)| matches(pkg).then(|| pkg.clone()))
}

/// 把用户输入的插件 id / 功能名 / 展示名解析成目录里的包 id。
fn resolve_plugin_id(app: &Arc<App>, needle: &str) -> String {
    let state = app.state.read().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(pkg) = find_pkg(&state, needle) {
        return pkg.id;
    }
    let entries = crate::update::catalog(app).unwrap_or_default();
    let plain = needle.trim().to_lowercase();
    if let Some(entry) = entries.iter().find(|entry| {
        let id = entry.get("id").and_then(Value::as_str).unwrap_or("");
        let name = entry
            .get("display_name")
            .and_then(Value::as_str)
            .unwrap_or("");
        id.eq_ignore_ascii_case(&plain) || name.to_lowercase() == plain
    }) && let Some(id) = entry.get("id").and_then(Value::as_str)
    {
        return id.to_string();
    }
    let partial: Vec<&str> = entries
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id").and_then(Value::as_str)?;
            let name = entry
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("");
            (name.to_lowercase().contains(&plain)).then_some(id)
        })
        .collect();
    if partial.len() == 1 {
        return partial[0].to_string();
    }
    needle.trim().to_string()
}

fn entry_for_pkg<'a>(entries: &'a [Value], pkg: &InstalledPackage) -> Option<&'a Value> {
    let features = pkg.manifest.feature_ids();
    entries.iter().find(|entry| {
        let id = entry.get("id").and_then(Value::as_str).unwrap_or("");
        if id.is_empty() {
            return false;
        }
        if id == pkg.id || features.iter().any(|f| f == id) {
            return true;
        }
        entry
            .get("features")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .any(|f| f == pkg.id || features.iter().any(|pf| pf == f))
            })
            .unwrap_or(false)
    })
}

fn build_status(app: &Arc<App>, refreshed: bool, check_error: Option<String>) -> Value {
    let config = app.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let state = app.state.read().unwrap_or_else(|e| e.into_inner()).clone();
    let entries = crate::update::catalog(app).unwrap_or_default();
    let remote = crate::coreupdate::read_remote(&app.instance);
    let update_state = crate::coreupdate::read_status(&app.instance);
    let pending = crate::coreupdate::read_pending(&app.instance);
    let host_version = env!("CARGO_PKG_VERSION").to_string();
    let console_version = crate::coreupdate::console_version(&app.instance);

    let mut updates = Vec::new();
    let mut enabled_plugins = 0usize;
    let mut installed_ids: Vec<&String> = state.packages.keys().collect();
    installed_ids.sort();
    for id in installed_ids {
        let pkg = &state.packages[id];
        let enabled = pkg.manifest.feature_ids().iter().any(|feature| {
            config
                .plugins
                .get(feature)
                .and_then(|v| v.as_table())
                .and_then(|t| t.get("enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or(true)
        });
        if enabled {
            enabled_plugins += 1;
        }
        let Some(entry) = entry_for_pkg(&entries, pkg) else {
            continue;
        };
        if !entry_is_newer_for(entry, pkg) {
            continue;
        }
        let (needs_confirm, reasons) = entry_needs_confirmation(entry, pkg);
        updates.push(json!({
            "kind": "plugin",
            "id": pkg.id,
            "name": pkg.manifest.display_name,
            "from": pkg.version,
            "to": entry.get("version").and_then(Value::as_str).unwrap_or(""),
            "needs_confirm": needs_confirm,
            "reasons": reasons,
            "added_permissions": entry_added_permissions(entry, pkg),
            "pinned": pkg.pinned,
            "size": entry.get("size").and_then(Value::as_u64).unwrap_or(0),
        }));
    }

    let remote_console = remote
        .get("console")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    let remote_console_version = remote_console
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let console_available = !remote_console_version.is_empty()
        && (console_version == "未安装"
            || Semver::parse(&remote_console_version)
                .zip(Semver::parse(&console_version))
                .is_some_and(|(r, c)| r > c));
    let remote_core = remote
        .get("core")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    let remote_core_version = remote_core
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let core_available = Semver::parse(&remote_core_version)
        .zip(Semver::parse(&host_version))
        .is_some_and(|(r, c)| r > c);
    let pending_core = pending.as_ref().filter(|p| p.status == "pending");
    let safe_updates = updates
        .iter()
        .filter(|u| {
            u.get("pinned").and_then(Value::as_bool) != Some(true)
                && u.get("needs_confirm").and_then(Value::as_bool) != Some(true)
        })
        .count();
    let needs_confirm = updates
        .iter()
        .filter(|u| {
            u.get("pinned").and_then(Value::as_bool) != Some(true)
                && u.get("needs_confirm").and_then(Value::as_bool) == Some(true)
        })
        .count();
    let last_check = update_state.get("last_check_at").and_then(Value::as_i64);
    let mut out = json!({
        "ok": true,
        "action": "status",
        "refreshed": refreshed,
        "host_version": host_version,
        "console_version": console_version,
        "channel": config.update.channel,
        "repositories": config.update.repositories,
        "auto_update": config.update.auto,
        "checked_at": if refreshed { Some(crate::util::now_secs()) } else { last_check },
        "last_check_at": last_check,
        "plugins": {
            "installed": state.packages.len(),
            "enabled": enabled_plugins,
            "updates": updates,
            "safe_updates": safe_updates,
            "needs_confirm": needs_confirm,
        },
        "console": {
            "current": console_version,
            "remote": if remote_console_version.is_empty() { Value::Null } else { json!(remote_console_version) },
            "update_available": console_available,
        },
        "core": {
            "current": host_version,
            "remote": if remote_core_version.is_empty() { Value::Null } else { json!(remote_core_version) },
            "update_available": core_available,
            "notes": remote_core.get("notes").cloned().unwrap_or(Value::Null),
            "pending": pending_core.is_some(),
            "pending_version": pending_core.map(|p| p.to_version.clone()),
            "rollback_available": crate::coreupdate::rollback_available(&app.instance),
        },
        "updates_available": updates.len() + usize::from(console_available) + usize::from(core_available),
        "safe_plugins": safe_updates,
        "needs_confirm_plugins": needs_confirm,
        "pending_core": pending_core.map(|p| json!({
            "status": p.status, "from": p.from_version, "to": p.to_version
        })),
    });
    if let Some(error) = check_error {
        out["check_error"] = json!(error);
    }
    out
}

fn audit_update(app: &Arc<App>, worker: &Arc<Worker>, grant: &Grant, action: &str, detail: Value) {
    let detail = json!({
        "actor": grant.actor.user_id,
        "feature": worker.feature,
        "detail": detail,
    });
    let _ = app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            SqlVal::Int(crate::util::now_secs()),
            SqlVal::Text(format!("plugin:{}", worker.feature)),
            SqlVal::Text(action.to_string()),
            SqlVal::Text(detail.to_string()),
        ],
    );
}

pub(crate) async fn system_update_service(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "system_update")?;
    let grant = require_grant(app, worker, &params)?;
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("status");
    match action {
        "status" => Ok(build_status(app, false, None)),
        "check" => {
            let _guard = update_lock().lock().await;
            let (refreshed, check_error) = match crate::update::refresh(app).await {
                Ok(_) => (true, None),
                Err(error) => (false, Some(error)),
            };
            let status = build_status(app, refreshed, check_error);
            Ok(status)
        }
        "rollback_core" => {
            let _guard = update_lock().lock().await;
            let report = crate::coreupdate::rollback_core(app)
                .map_err(|e| ProtoError::new("update_failed", e))?;
            let result = json!({"ok": true, "action": "rollback_core", "core": report});
            audit_update(
                app,
                worker,
                &grant,
                "system.update.rollback_core",
                result.clone(),
            );
            Ok(result)
        }
        "apply" => {
            let _guard = update_lock().lock().await;
            let scope = params.get("scope").and_then(Value::as_str).unwrap_or("all");
            let id_param = params
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let accept_major = params
                .get("accept_major")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let refresh = params
                .get("refresh")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let restart_delay_ms = params
                .get("restart_delay_ms")
                .and_then(Value::as_u64)
                .unwrap_or(5000)
                .clamp(500, 60_000);
            let defer_secs = params
                .get("defer_self_secs")
                .and_then(Value::as_u64)
                .unwrap_or(2)
                .clamp(1, 30);
            let include_console = params
                .get("include_console")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let include_core = params
                .get("include_core")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !matches!(
                scope,
                "all" | "plugins" | "framework" | "console" | "core" | "plugin"
            ) {
                return Err(ProtoError::new(
                    "bad_params",
                    format!("未知更新范围：{scope}"),
                ));
            }
            if scope == "plugin" && id_param.is_none() {
                return Err(ProtoError::new("bad_params", "更新指定插件需要提供 id"));
            }
            let mut report = json!({
                "ok": true,
                "action": "apply",
                "scope": scope,
                "accept_major": accept_major,
            });
            if refresh {
                match crate::update::refresh(app).await {
                    Ok(_) => report["refreshed"] = json!(true),
                    Err(error) => {
                        report["refreshed"] = json!(false);
                        report["refresh_error"] = json!(error);
                    }
                }
            }
            let mut ok = true;
            if matches!(scope, "all" | "plugins" | "plugin") {
                let ids = id_param.map(|id| vec![resolve_plugin_id(app, id)]);
                match crate::update::apply_many(
                    app,
                    ids.as_deref(),
                    accept_major,
                    Some(worker.package_id.as_str()),
                    defer_secs,
                )
                .await
                {
                    Ok(result) => report["plugins"] = result,
                    Err(error) => {
                        ok = false;
                        report["plugins"] = json!({"error": error});
                    }
                }
            }
            if matches!(scope, "all" | "framework" | "console") {
                if scope == "console" || include_console {
                    match crate::coreupdate::apply_console(app).await {
                        Ok(result) => {
                            if result.get("updated").and_then(Value::as_bool) == Some(true) {
                                app.log_line(
                                    "console assets hot update applied from chat update plugin",
                                );
                            }
                            report["console"] = result;
                        }
                        Err(error) => {
                            ok = false;
                            report["console"] = json!({"error": error});
                        }
                    }
                } else {
                    report["console"] = json!({
                        "updated": false, "skipped": true, "disabled": true
                    });
                }
            }
            if matches!(scope, "all" | "framework" | "core") {
                if scope == "core" || include_core {
                    let pending = crate::coreupdate::read_pending(&app.instance);
                    if let Some(pending) = pending.filter(|p| p.status == "pending") {
                        report["core"] = json!({
                            "updated": false, "pending": true, "version": pending.to_version,
                            "restart_required": true,
                        });
                    } else {
                        match crate::coreupdate::apply_core_with_delay(app, restart_delay_ms).await
                        {
                            Ok(result) => report["core"] = result,
                            Err(error) if is_not_found_error(&error) => {
                                report["core"] = json!({
                                    "updated": false, "up_to_date": true, "no_release": true
                                });
                            }
                            Err(error) => {
                                ok = false;
                                report["core"] = json!({"error": error});
                            }
                        }
                    }
                } else {
                    report["core"] = json!({
                        "updated": false, "skipped": true, "disabled": true
                    });
                }
            }
            report["ok"] = json!(ok);
            let mut status = build_status(app, false, None);
            status["action"] = json!("apply");
            report["status"] = status;
            audit_update(app, worker, &grant, "system.update.apply", report.clone());
            Ok(report)
        }
        other => Err(ProtoError::new(
            "bad_params",
            format!("未知系统更新动作：{other}"),
        )),
    }
}
