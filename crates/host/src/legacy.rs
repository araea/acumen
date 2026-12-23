use crate::db::{Db, SqlVal};
use crate::instance::Instance;
use serde_json::{Value, json};
use std::path::PathBuf;

fn legacy_path(instance: &Instance) -> PathBuf {
    instance.data_dir().join("legacy").join("bot.db")
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn flag_u64(args: &[String], name: &str) -> Result<Option<u64>, String> {
    match flag(args, name) {
        None => Ok(None),
        Some(v) => v.parse::<u64>().map(Some).map_err(|_| format!("{name} 需要整数")),
    }
}

fn flag_i64(args: &[String], name: &str) -> Result<Option<i64>, String> {
    match flag(args, name) {
        None => Ok(None),
        Some(v) => v.parse::<i64>().map(Some).map_err(|_| format!("{name} 需要整数")),
    }
}

fn sql_quote_path(path: &std::path::Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn escape_like(input: &str) -> String {
    input.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn resolve_login(args: &[String]) -> Result<(String, String, String), String> {
    if let Some(login) = flag(args, "--login") {
        let (platform, self_id) = login.split_once(':').ok_or("--login 格式为 <platform>:<self_id>")?;
        if platform.is_empty() || self_id.is_empty() {
            return Err("--login 格式为 <platform>:<self_id>".into());
        }
        return Ok((login.clone(), platform.to_string(), self_id.to_string()));
    }
    let platform = flag(args, "--platform").filter(|s| !s.is_empty()).ok_or("legacy 查询需要 --login <platform>:<self_id> 或 --platform 与 --self-id 以限定账号")?;
    let self_id = flag(args, "--self-id").filter(|s| !s.is_empty()).ok_or("legacy 查询需要 --login <platform>:<self_id> 或 --platform 与 --self-id 以限定账号")?;
    Ok((format!("{platform}:{self_id}"), platform, self_id))
}

pub fn status(instance: &Instance) -> Result<Value, String> {
    let path = legacy_path(instance);
    let mut out = json!({"ok": true, "path": path, "exists": path.exists()});
    if !path.exists() {
        out["message"] = json!("未找到 data/legacy/bot.db（迁移时生成备份后可用）");
        return Ok(out);
    }
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    out["size_bytes"] = json!(meta.len());
    let db = Db::open_readonly(&path)?;
    let tables: Vec<String> = db.query("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name", &[])
        .map_err(|e| format!("读取旧库结构失败: {e}"))?
        .into_iter().filter_map(|r| r.first().map(|v| v.as_str().to_string())).collect();
    out["tables"] = json!(tables);
    let mut counts = serde_json::Map::new();
    for name in ["message_records", "message_mentions", "message_replies", "message_stats_daily", "message_user_stats_daily", "member_bans"] {
        if tables.iter().any(|t| t == name) {
            let sql = format!("SELECT COUNT(*) FROM \"{name}\"");
            let count = db.query(&sql, &[]).ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(-1);
            counts.insert(name.to_string(), json!(count));
        }
    }
    out["counts"] = Value::Object(counts);
    if tables.iter().any(|t| t == "message_records") {
        let rows = db.query("SELECT platform || ':' || self_id AS login_id, COUNT(*), MIN(time), MAX(time) FROM message_records GROUP BY platform, self_id ORDER BY login_id", &[])
            .map_err(|e| format!("读取旧库账号统计失败: {e}"))?;
        let accounts: Vec<Value> = rows.iter().map(|r| json!({
            "login_id": r[0].as_str(), "count": r[1].as_i64(), "min_time": r[2].as_i64(), "max_time": r[3].as_i64()
        })).collect();
        out["accounts"] = json!(accounts);
        out["message_records_usable"] = json!(true);
    }
    let dest_path = instance.db_path();
    if dest_path.exists() {
        let dest = Db::open_readonly(&dest_path)?;
        let imported = dest.query("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'legacy:%'", &[])
            .ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(0);
        out["imported_rows"] = json!(imported);
        let mut import_meta = serde_json::Map::new();
        if let Ok(rows) = dest.query("SELECT key, value FROM meta WHERE key LIKE 'legacy_import:%'", &[]) {
            for row in rows {
                import_meta.insert(row[0].as_str().to_string(), json!(row[1].as_str()));
            }
        }
        out["import_meta"] = Value::Object(import_meta);
    }
    Ok(out)
}

pub fn query(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let path = legacy_path(instance);
    if !path.exists() {
        return Err(format!("旧库不存在: {}", path.display()));
    }
    let (login, platform, self_id) = resolve_login(args)?;
    let db = Db::open_readonly(&path)?;
    let has_table = db.query("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='message_records'", &[])
        .ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(0) > 0;
    if !has_table {
        return Err("旧库缺少 message_records 表".into());
    }
    let limit = flag_u64(args, "--limit")?.unwrap_or(50).clamp(1, 500) as i64;
    let offset = flag_u64(args, "--offset")?.unwrap_or(0).min(1_000_000) as i64;
    let order = if flag(args, "--order").as_deref() == Some("asc") { "ASC" } else { "DESC" };
    let mut sql = String::from("SELECT id, platform, self_id, message_id, channel_id, guild_id, user_id, user_name, member_nick, content_rich, time, is_reply, has_image, image_count, has_at, is_video, is_forward, is_voice FROM message_records WHERE platform = ? AND self_id = ?");
    let mut params: Vec<SqlVal> = vec![SqlVal::Text(platform.clone()), SqlVal::Text(self_id.clone())];
    if let Some(group) = flag(args, "--group").filter(|s| !s.is_empty()) {
        sql.push_str(" AND (guild_id = ? OR channel_id = ?)");
        params.push(SqlVal::Text(group.clone()));
        params.push(SqlVal::Text(group));
    }
    if let Some(user) = flag(args, "--user").filter(|s| !s.is_empty()) {
        sql.push_str(" AND user_id = ?");
        params.push(SqlVal::Text(user));
    }
    if let Some(since) = flag_i64(args, "--since")? {
        sql.push_str(" AND time >= ?");
        params.push(SqlVal::Int(since));
    }
    if let Some(until) = flag_i64(args, "--until")? {
        sql.push_str(" AND time < ?");
        params.push(SqlVal::Int(until));
    }
    if let Some(keyword) = flag(args, "--keyword").filter(|s| !s.is_empty()) {
        sql.push_str(" AND content_rich LIKE ? ESCAPE '\\'");
        params.push(SqlVal::Text(format!("%{}%", escape_like(&keyword))));
    }
    sql.push_str(&format!(" ORDER BY time {order}, id {order} LIMIT ? OFFSET ?"));
    params.push(SqlVal::Int(limit));
    params.push(SqlVal::Int(offset));
    let rows = db.query(&sql, &params).map_err(|e| format!("查询旧库失败: {e}"))?;
    let messages: Vec<Value> = rows.iter().map(|r| {
        let id = r[0].as_i64();
        json!({
            "event_id": format!("legacy:{platform}:{self_id}:{id}"),
            "legacy_id": id,
            "platform": r[1].as_str(),
            "login_id": format!("{}:{}", r[1].as_str(), r[2].as_str()),
            "self_id": r[2].as_str(),
            "message_id": r[3].as_str(),
            "channel_id": r[4].as_str(),
            "group_id": r[5].as_str(),
            "user_id": r[6].as_str(),
            "user_name": r[7].as_str(),
            "member_nick": r[8].as_str(),
            "text": r[9].as_str(),
            "timestamp": r[10].as_i64(),
            "is_reply": r[11].as_i64() != 0,
            "has_image": r[12].as_i64() != 0,
            "image_count": r[13].as_i64(),
            "has_at": r[14].as_i64() != 0,
            "is_video": r[15].as_i64() != 0,
            "is_forward": r[16].as_i64() != 0,
            "is_voice": r[17].as_i64() != 0,
        })
    }).collect();
    Ok(json!({"ok": true, "login_id": login, "limit": limit, "offset": offset, "order": order.to_lowercase(), "count": messages.len(), "messages": messages}))
}

pub fn import(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let path = legacy_path(instance);
    if !path.exists() {
        return Err(format!("旧库不存在: {}", path.display()));
    }
    let batch_size = flag_u64(args, "--batch")?.unwrap_or(50_000).clamp(1, 500_000);
    let max_rows = flag_u64(args, "--max-rows")?;
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    let db = Db::open(&instance.db_path())?;
    db.exec(&format!("ATTACH DATABASE '{}' AS legacy", sql_quote_path(&path)))?;
    let source = db.query("SELECT COUNT(*), COALESCE(MIN(id), 0), COALESCE(MAX(id), 0) FROM legacy.message_records", &[])
        .map_err(|e| format!("读取旧库 message_records 失败: {e}"))?;
    let source_rows = source.first().and_then(|r| r.first()).map(|v| v.as_i64()).unwrap_or(0);
    let min_id = source.first().and_then(|r| r.get(1)).map(|v| v.as_i64()).unwrap_or(0);
    let max_id = source.first().and_then(|r| r.get(2)).map(|v| v.as_i64()).unwrap_or(0);
    let before = db.query("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'legacy:%'", &[])
        .ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(0);
    let mut inserted_total = 0i64;
    let mut batches = 0u64;
    let mut cursor = min_id - 1;
    let mut processed = 0i64;
    while cursor < max_id {
        let upper = (cursor + batch_size as i64).min(max_id);
        let remaining = max_rows.map(|m| m as i64 - processed).unwrap_or(i64::MAX);
        if remaining <= 0 {
            break;
        }
        let upper = if remaining < upper - cursor { cursor + remaining } else { upper };
        db.exec("BEGIN IMMEDIATE")?;
        let result = db.execute(
            "INSERT OR IGNORE INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at) \
             SELECT 'legacy:' || platform || ':' || self_id || ':' || id, platform, 'legacy-1x', platform || ':' || self_id, self_id, \
                    channel_id, CASE WHEN guild_id != '' THEN guild_id ELSE channel_id END, user_id, message_id, content_rich, \
                    '{\"legacy\":true,\"id\":' || id || '}', time, time * 1000 \
             FROM legacy.message_records WHERE id > ? AND id <= ? ORDER BY id",
            &[SqlVal::Int(cursor), SqlVal::Int(upper)],
        );
        match result {
            Ok(changes) => {
                db.exec("COMMIT")?;
                inserted_total += changes;
                processed += upper - cursor;
                batches += 1;
            }
            Err(error) => {
                let _ = db.exec("ROLLBACK");
                return Err(format!("导入批次 ({cursor}, {upper}] 失败: {error}"));
            }
        }
        cursor = upper;
        if batches % 10 == 0 {
            eprintln!("legacy import: cursor={cursor} inserted={inserted_total} batches={batches}");
        }
    }
    let after = db.query("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'legacy:%'", &[])
        .ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(0);
    let now = crate::util::now_secs();
    for (key, value) in [
        ("legacy_import:source_rows".to_string(), source_rows.to_string()),
        ("legacy_import:imported_rows".to_string(), after.to_string()),
        ("legacy_import:source_size".to_string(), meta.len().to_string()),
        ("legacy_import:max_id".to_string(), cursor.to_string()),
        ("legacy_import:updated_at".to_string(), now.to_string()),
    ] {
        db.execute("INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", &[SqlVal::Text(key), SqlVal::Text(value)])?;
    }
    let _ = db.exec("DETACH DATABASE legacy");
    Ok(json!({
        "ok": true, "source_rows": source_rows, "inserted": inserted_total,
        "imported_before": before, "imported_after": after, "batches": batches,
        "processed_this_run": processed, "cursor": cursor, "max_id": max_id,
        "complete": cursor >= max_id, "batch_size": batch_size, "updated_at": now,
    }))
}

pub fn verify(instance: &Instance) -> Result<Value, String> {
    let path = legacy_path(instance);
    if !path.exists() {
        return Err(format!("旧库不存在: {}", path.display()));
    }
    let db = Db::open(&instance.db_path())?;
    db.exec(&format!("ATTACH DATABASE '{}' AS legacy", sql_quote_path(&path)))?;
    let src = db.query("SELECT platform || ':' || self_id AS login_id, COUNT(*), COALESCE(SUM(time), 0), COALESCE(MIN(time), 0), COALESCE(MAX(time), 0) FROM legacy.message_records GROUP BY platform, self_id ORDER BY login_id", &[])
        .map_err(|e| format!("读取旧库账号统计失败: {e}"))?;
    let dst = db.query("SELECT login_id, COUNT(*), COALESCE(SUM(timestamp), 0), COALESCE(MIN(timestamp), 0), COALESCE(MAX(timestamp), 0) FROM messages WHERE event_id LIKE 'legacy:%' GROUP BY login_id ORDER BY login_id", &[])
        .map_err(|e| format!("读取新库旧记录统计失败: {e}"))?;
    let _ = db.exec("DETACH DATABASE legacy");
    let mut dst_map: std::collections::HashMap<String, (i64, i64, i64, i64)> = std::collections::HashMap::new();
    for r in &dst {
        let key = r[0].as_str().to_string();
        dst_map.insert(key, (r[1].as_i64(), r[2].as_i64(), r[3].as_i64(), r[4].as_i64()));
    }
    let mut accounts = Vec::new();
    let mut all_ok = true;
    for r in &src {
        let login = r[0].as_str().to_string();
        let want = (r[1].as_i64(), r[2].as_i64(), r[3].as_i64(), r[4].as_i64());
        let got = dst_map.remove(&login);
        let matched = got.is_some_and(|g| g.0 >= want.0 && (g.0 == want.0 || got.is_some()));
        let exact = got.is_some_and(|g| g.0 == want.0 && g.1 == want.1 && g.2 == want.2 && g.3 == want.3);
        let _ = matched;
        if !exact { all_ok = false; }
        accounts.push(json!({
            "login_id": login,
            "source": {"count": want.0, "sum_time": want.1, "min_time": want.2, "max_time": want.3},
            "imported": got.map(|g| json!({"count": g.0, "sum_time": g.1, "min_time": g.2, "max_time": g.3})),
            "ok": exact,
        }));
    }
    for (login, g) in dst_map {
        all_ok = false;
        accounts.push(json!({"login_id": login, "imported": {"count": g.0, "sum_time": g.1, "min_time": g.2, "max_time": g.3}, "ok": false, "detail": "新库中存在旧库没有的账号记录"}));
    }
    Ok(json!({"ok": all_ok, "accounts": accounts}))
}

pub fn cli(instance: &Instance, args: &[String]) -> Result<(u32, String), String> {
    let sub = args.iter().find(|a| !a.starts_with("--")).map(String::as_str).unwrap_or("status");
    let value = match sub {
        "status" => status(instance)?,
        "query" => query(instance, args)?,
        "import" => import(instance, args)?,
        "verify" => verify(instance)?,
        other => return Err(format!("未知 legacy 子命令: {other}（可用 status / query / import / verify）")),
    };
    let code = if sub == "verify" && value.get("ok").and_then(Value::as_bool) == Some(false) { 2 } else { 0 };
    Ok((code, serde_json::to_string_pretty(&value).unwrap_or_default()))
}
