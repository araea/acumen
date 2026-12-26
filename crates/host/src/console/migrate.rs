use super::*;

pub(crate) async fn api_migrate(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::configapi::migration_status(&st.app.instance)))
}

pub(crate) async fn api_migrate_verify(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    Ok(Json(crate::configapi::migration_verify(&st.app.instance)))
}

pub(crate) fn detect_instance_kind(p: &std::path::Path) -> Option<&'static str> {
    if !p.is_dir() {
        return None;
    }
    if p.join("state/packages.json").exists()
        || p.join("data/acumen.db").exists()
        || p.join("data/acumen2.db").exists()
    {
        return Some("v2_or_v3");
    }
    if p.join("data/bot.db").exists() {
        return Some("v1");
    }
    None
}

pub(crate) async fn api_migrate_scan(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let mut paths: Vec<PathBuf> = vec![
        PathBuf::from(&home).join("dev/acumen"),
        PathBuf::from(&home).join("dev/acumen2"),
        PathBuf::from(&home).join("acumen-old"),
        PathBuf::from(&home).join("acumen2"),
        PathBuf::from(&home).join(".local/share/acumen2"),
    ];
    if let Some(extra) = body.get("paths").and_then(Value::as_array) {
        for e in extra.iter().filter_map(Value::as_str).take(20) {
            paths.push(PathBuf::from(e));
        }
    }
    paths.sort();
    paths.dedup();
    let cur_root = st.app.instance.root.clone();
    let mut found = Vec::new();
    for p in paths {
        let canon = p.canonicalize().unwrap_or(p.clone());
        let Some(kind) = detect_instance_kind(&canon) else {
            continue;
        };
        if canon == cur_root {
            // 当前运行实例本身也列出但标明，不作为源推荐
        }
        let is_current = canon == cur_root;
        let pids = crate::migrate_monolith::processes_under(&canon);
        let db = if canon.join("data/bot.db").exists() {
            canon.join("data/bot.db")
        } else if canon.join("data/acumen2.db").exists() {
            canon.join("data/acumen2.db")
        } else {
            canon.join("data/acumen.db")
        };
        let db_mb = std::fs::metadata(&db)
            .map(|m| m.len() / 1048576)
            .unwrap_or(0);
        let label = match kind {
            "v1" => "早期旧版实例（单体 bot.db 与 config.toml）",
            _ => "上一代插件包实例（packages.json）",
        };
        found.push(json!({
            "path": canon.to_string_lossy(), "kind": kind, "label": label,
            "is_current": is_current, "running": !pids.is_empty(), "pids_count": pids.len(),
            "db_size_mb": db_mb, "has_config": canon.join("config.toml").exists(),
        }));
    }
    Ok(Json(json!({"ok": true, "candidates": found})))
}

pub(crate) fn plan_kind_of_dir(from: &std::path::Path) -> bool {
    from.join("state/packages.json").exists()
        || from.join("data/acumen.db").exists()
        || from.join("data/acumen2.db").exists()
}

pub(crate) async fn api_migrate_plan(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    let from = body
        .get("from")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "需要 from 旧实例目录".into()))?;
    let from_p = std::path::PathBuf::from(from)
        .canonicalize()
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("找不到目录 {from}: {e}")))?;
    let target_root = body
        .get("target_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(home).join("acumen-v3-new")
        });
    if target_root.canonicalize().unwrap_or(target_root.clone()) == from_p {
        return Err((
            StatusCode::BAD_REQUEST,
            "目标目录不能与旧实例目录相同".into(),
        ));
    }
    let inst = Instance::resolve(Some(&target_root.to_string_lossy()))
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    inst.init().map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let is_v2 = plan_kind_of_dir(&from_p);
    let kind_str = if is_v2 { "v2" } else { "v1" };
    let plan = if is_v2 {
        crate::migrate_packages::plan(&inst, &from_p).map_err(|e| (StatusCode::BAD_REQUEST, e))?
    } else {
        serde_json::to_value(
            crate::migrate_monolith::plan(&inst, &from_p)
                .map_err(|e| (StatusCode::BAD_REQUEST, e))?,
        )
        .unwrap_or_default()
    };
    let plan_id = plan
        .get("plan_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let conflicts = plan
        .get("conflicts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(Json(json!({
        "ok": true, "kind": kind_str, "is_v2": is_v2, "plan_id": plan_id,
        "from": from_p.to_string_lossy(), "target_root": inst.root.to_string_lossy(),
        "plan": plan, "conflicts": conflicts,
    })))
}

pub(crate) async fn api_migrate_apply(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    if body.get("confirm").and_then(Value::as_str) != Some("开始迁移") {
        return Err((
            StatusCode::CONFLICT,
            "confirmation text required: 开始迁移".into(),
        ));
    }
    let target_root = body
        .get("target_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "需要 target_root 目标实例目录".into(),
            )
        })?;
    let plan_id = body
        .get("plan_id")
        .and_then(Value::as_str)
        .filter(|s| s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .ok_or_else(|| (StatusCode::BAD_REQUEST, "需要有效 plan_id".into()))?;
    let inst = Instance::resolve(Some(target_root)).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let canon_target = inst.root.canonicalize().unwrap_or(inst.root.clone());
    let canon_cur = st
        .app
        .instance
        .root
        .canonicalize()
        .unwrap_or(st.app.instance.root.clone());
    if canon_target == canon_cur {
        return Err((StatusCode::BAD_REQUEST, "为保护正在运行的机器人，网页向导不会原地覆盖当前实例。请把数据迁移到一个新目录（预检与验证通过后，按指引一条命令切换服务），或使用命令行 acumen migrate。".into()));
    }
    let stop_old = body
        .get("stop_old")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let inst_run = inst.clone();
    let pid = plan_id.to_string();
    let result = tokio::task::spawn_blocking(move || -> Result<(Value, Value, bool), String> {
        let plan_path = inst_run
            .migration_dir()
            .join("plans")
            .join(format!("{pid}.json"));
        let is_v2 = std::fs::read_to_string(&plan_path)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("kind").and_then(Value::as_str).map(|s| s == "v2"))
            .unwrap_or(false);
        let rep = if is_v2 {
            crate::migrate_packages::apply(&inst_run, &pid, stop_old)
        } else {
            crate::migrate_monolith::apply(&inst_run, &pid, stop_old)
        }?;
        let ver = if is_v2 {
            crate::migrate_packages::verify(&inst_run)
        } else {
            crate::migrate_monolith::verify(&inst_run)
        }?;
        Ok((rep, ver, is_v2))
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("迁移任务异常: {e}"),
        )
    })?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _ = st.app.db.execute(
        "INSERT INTO audit(ts, actor, action, detail) VALUES(?,?,?,?)",
        &[
            crate::db::SqlVal::Int(now_secs()),
            crate::db::SqlVal::Text("console".into()),
            crate::db::SqlVal::Text("migrate.apply".into()),
            crate::db::SqlVal::Text(
                json!({"target_root": canon_target.to_string_lossy(), "plan_id": plan_id})
                    .to_string(),
            ),
        ],
    );
    Ok(Json(
        json!({"ok": result.1.get("ok").and_then(Value::as_bool).unwrap_or(false), "kind": if result.2 { "v2" } else { "v1" }, "apply": result.0, "verify": result.1}),
    ))
}

pub(crate) async fn api_migrate_rollback(
    State(st): State<Arc<ConsoleState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
    Json(body): Json<Value>,
) -> ApiResult {
    if !authorized(&st, &headers, &q) {
        return Err(unauthorized());
    }
    if body.get("confirm").and_then(Value::as_str) != Some("确认回滚") {
        return Err((
            StatusCode::CONFLICT,
            "confirmation text required: 确认回滚".into(),
        ));
    }
    let target_root = body
        .get("target_root")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "需要 target_root 目标实例目录".into(),
            )
        })?;
    let inst = Instance::resolve(Some(target_root)).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let canon_target = inst.root.canonicalize().unwrap_or(inst.root.clone());
    let canon_cur = st
        .app
        .instance
        .root
        .canonicalize()
        .unwrap_or(st.app.instance.root.clone());
    if canon_target == canon_cur {
        return Err((StatusCode::BAD_REQUEST, "为保护运行中的实例，不能在线回滚当前实例自身；请在停服状态下用命令行 acumen migrate --rollback。".into()));
    }
    let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
    let res = tokio::task::spawn_blocking(move || {
        let is_v2 = inst.state_dir().join("migration2.json").exists();
        if is_v2 {
            crate::migrate_packages::rollback(&inst, force)
        } else {
            crate::migrate_monolith::rollback(&inst, force)
        }
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(Json(json!({"ok": true, "rollback": res})))
}
