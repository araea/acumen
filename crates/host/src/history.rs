use crate::db::{Db, SqlVal};
use crate::instance::Instance;
use chrono::{FixedOffset, NaiveDate, TimeZone};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const EVENT_PREFIX: &str = "hist:";
const LEGACY_EVENT_PREFIX: &str = "legacy:";
const CURSOR_KEY: &str = "history_import:last_id";
const LEGACY_CURSOR_KEY: &str = "legacy_import:max_id";

fn legacy_path(instance: &Instance) -> PathBuf {
    instance.data_dir().join("legacy").join("bot.db")
}

fn default_archive_dir(instance: &Instance) -> PathBuf {
    instance.backups_dir().join("history-archive")
}

fn archive_candidates(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
                continue;
            };
            if name == "bot.db" || (name.starts_with("bot") && name.ends_with(".db")) {
                out.push(path);
            }
        }
    }
    out.sort_by(|a, b| {
        let ma = std::fs::metadata(a).and_then(|m| m.modified()).ok();
        let mb = std::fs::metadata(b).and_then(|m| m.modified()).ok();
        mb.cmp(&ma).then_with(|| b.file_name().cmp(&a.file_name()))
    });
    out
}

fn latest_archive_file(instance: &Instance) -> Option<PathBuf> {
    archive_candidates(&default_archive_dir(instance))
        .into_iter()
        .next()
}

fn source_db_path(instance: &Instance, args: &[String]) -> PathBuf {
    if let Some(p) = flag(args, "--file") {
        return PathBuf::from(p);
    }
    let primary = legacy_path(instance);
    if primary.exists() {
        return primary;
    }
    if let Some(arch) = latest_archive_file(instance) {
        return arch;
    }
    primary
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn flag_u64(args: &[String], name: &str) -> Result<Option<u64>, String> {
    match flag(args, name) {
        None => Ok(None),
        Some(v) => v
            .parse::<u64>()
            .map(Some)
            .map_err(|_| format!("{name} 需要整数")),
    }
}

fn flag_i64(args: &[String], name: &str) -> Result<Option<i64>, String> {
    match flag(args, name) {
        None => Ok(None),
        Some(v) => v
            .parse::<i64>()
            .map(Some)
            .map_err(|_| format!("{name} 需要整数")),
    }
}

fn sql_quote_path(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

fn escape_like(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn table_exists(db: &Db, schema: &str, table: &str) -> bool {
    db.query_write(
        &format!("SELECT COUNT(*) FROM {schema}.sqlite_master WHERE type='table' AND name = ?"),
        &[SqlVal::Text(table.to_string())],
    )
    .ok()
    .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
    .unwrap_or(0)
        > 0
}

fn table_columns(db: &Db, schema: &str, table: &str) -> HashSet<String> {
    db.query_write(&format!("PRAGMA {schema}.table_info({table})"), &[])
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| r.get(1).map(|v| v.as_str().to_string()))
        .collect()
}

struct SourceExprs {
    is_private: String,
    norm_channel: String,
    norm_group: String,
}

fn source_exprs(cols: &HashSet<String>) -> SourceExprs {
    let guild = if cols.contains("guild_id") {
        "COALESCE(r.guild_id, '')".to_string()
    } else {
        "''".to_string()
    };
    let raw_ch = "COALESCE(r.channel_id, '')".to_string();
    let ch_type = if cols.contains("channel_type") {
        "COALESCE(r.channel_type, 0)".to_string()
    } else {
        "0".to_string()
    };
    let is_private = if cols.contains("guild_id") {
        format!("({ch_type} = 1 OR {guild} = '')")
    } else {
        format!("({ch_type} = 1 OR {raw_ch} LIKE 'private:%')")
    };
    let is_wx = format!(
        "(r.platform IN ('wechat', 'wx') OR {raw_ch} LIKE 'wxid_%' OR {raw_ch} LIKE 'gh_%')"
    );
    let bare_priv =
        format!("CASE WHEN {raw_ch} LIKE 'private:%' THEN substr({raw_ch}, 9) ELSE {raw_ch} END");
    let group_raw = format!("COALESCE(NULLIF({guild}, ''), {raw_ch})");
    let norm_ch = format!(
        "CASE WHEN {is_private} THEN \
            CASE WHEN {is_wx} THEN {bare_priv} ELSE ('private:' || {bare_priv}) END \
         ELSE \
            CASE WHEN {group_raw} LIKE 'group:%' THEN substr({group_raw}, 7) ELSE {group_raw} END \
         END"
    );
    let norm_group = format!("CASE WHEN {is_private} THEN '' ELSE {norm_ch} END");
    SourceExprs {
        is_private,
        norm_channel: norm_ch,
        norm_group,
    }
}

fn beijing_day_bounds(day: &str) -> Option<(i64, i64)> {
    let d = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    let tz = FixedOffset::east_opt(8 * 3600)?;
    let start = tz
        .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
        .single()?
        .timestamp();
    Some((start, start + 86400))
}

fn meta_get(db: &Db, key: &str) -> Option<String> {
    db.query_write(
        "SELECT value FROM meta WHERE key = ?",
        &[SqlVal::Text(key.to_string())],
    )
    .ok()
    .and_then(|rows| rows.into_iter().next())
    .and_then(|r| r.into_iter().next())
    .map(|v| v.as_str().to_string())
}

fn meta_set(db: &Db, key: &str, value: &str) -> Result<(), String> {
    db.execute(
        "INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        &[SqlVal::Text(key.to_string()), SqlVal::Text(value.to_string())],
    )?;
    Ok(())
}

fn imported_count(db: &Db) -> i64 {
    db.query_write(
        "SELECT COUNT(*) FROM messages WHERE event_id LIKE 'hist:%'",
        &[],
    )
    .ok()
    .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
    .unwrap_or(0)
}

fn read_cursor(db: &Db) -> i64 {
    meta_get(db, CURSOR_KEY)
        .or_else(|| meta_get(db, LEGACY_CURSOR_KEY))
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0)
}

fn dest_stats_summary(instance: &Instance, out: &mut Value) {
    let dest_path = instance.db_path();
    if !dest_path.exists() {
        out["imported_rows"] = json!(0);
        out["import_meta"] = json!({});
        out["cursor"] = json!(0);
        return;
    }
    if let Ok(dest) = Db::open_readonly(&dest_path) {
        let imported = imported_count(&dest);
        out["imported_rows"] = json!(imported);
        let mut import_meta = serde_json::Map::new();
        if let Ok(rows) = dest.query_write("SELECT key, value FROM meta WHERE key LIKE 'legacy_import:%' OR key LIKE 'history_import:%' ORDER BY key", &[]) {
            for row in rows {
                import_meta.insert(row[0].as_str().to_string(), json!(row[1].as_str()));
            }
        }
        out["cursor"] = json!(read_cursor(&dest));
        out["import_meta"] = Value::Object(import_meta);
        if let Ok(rows) = dest.query_write(
            "SELECT COUNT(*), COALESCE(SUM(count), 0) FROM daily_stats",
            &[],
        ) {
            if let Some(r) = rows.first() {
                out["daily_stats_rows"] = json!(r[0].as_i64());
                out["daily_stats_sum"] = json!(r[1].as_i64());
            }
        }
    }
}

pub fn status(instance: &Instance) -> Result<Value, String> {
    status_with_args(instance, &[])
}

fn status_with_args(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let path = source_db_path(instance, args);
    let mut out = json!({
        "ok": true,
        "path": path,
        "exists": path.exists(),
        "archived": path.starts_with(instance.backups_dir()),
        "archive_dir": default_archive_dir(instance),
        "archive_files": archive_candidates(&default_archive_dir(instance)),
    });
    dest_stats_summary(instance, &mut out);
    if !path.exists() {
        out["message"] =
            json!("未找到历史库（已查找 data/legacy/bot.db 与 backups/history-archive/）");
        out["complete"] = json!(out.get("cursor").and_then(Value::as_i64).unwrap_or(0) > 0);
        return Ok(out);
    }
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    out["size_bytes"] = json!(meta.len());
    let db = Db::open_readonly(&path)?;
    let tables: Vec<String> = db
        .query_write(
            "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name",
            &[],
        )
        .map_err(|e| format!("读取历史库结构失败: {e}"))?
        .into_iter()
        .filter_map(|r| r.first().map(|v| v.as_str().to_string()))
        .collect();
    out["tables"] = json!(tables);
    let mut counts = serde_json::Map::new();
    for name in [
        "message_records",
        "message_mentions",
        "message_replies",
        "message_stats_daily",
        "message_user_stats_daily",
        "member_bans",
    ] {
        if tables.iter().any(|t| t == name) {
            let sql = format!("SELECT COUNT(*) FROM \"{name}\"");
            let count = db
                .query_write(&sql, &[])
                .ok()
                .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
                .unwrap_or(-1);
            counts.insert(name.to_string(), json!(count));
        }
    }
    out["counts"] = Value::Object(counts);
    if tables.iter().any(|t| t == "message_records") {
        let rows = db.query_write("SELECT platform || ':' || self_id AS login_id, COUNT(*), MIN(time), MAX(time) FROM message_records GROUP BY platform, self_id ORDER BY login_id", &[])
            .map_err(|e| format!("读取历史库账号统计失败: {e}"))?;
        let accounts: Vec<Value> = rows
            .iter()
            .map(|r| json!({"login_id": r[0].as_str(), "count": r[1].as_i64(), "min_time": r[2].as_i64(), "max_time": r[3].as_i64()}))
            .collect();
        let source_rows: i64 = accounts
            .iter()
            .map(|a| a.get("count").and_then(Value::as_i64).unwrap_or(0))
            .sum();
        out["accounts"] = json!(accounts);
        out["source_rows"] = json!(source_rows);
        out["max_id"] = json!(
            db.query_write("SELECT COALESCE(MAX(id), 0) FROM message_records", &[])
                .ok()
                .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
                .unwrap_or(0)
        );
        out["message_records_usable"] = json!(true);
        let cursor = out.get("cursor").and_then(Value::as_i64).unwrap_or(0);
        let max_id = out.get("max_id").and_then(Value::as_i64).unwrap_or(0);
        let imported_rows = out
            .get("imported_rows")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let _ = imported_rows;
        out["complete"] = json!(source_rows == 0 || cursor >= max_id);
    }
    Ok(out)
}

fn resolve_login(args: &[String]) -> Result<(String, String, String), String> {
    if let Some(login) = flag(args, "--login") {
        let (platform, self_id) = login
            .split_once(':')
            .ok_or("--login 格式为 <platform>:<self_id>")?;
        if platform.is_empty() || self_id.is_empty() {
            return Err("--login 格式为 <platform>:<self_id>".into());
        }
        return Ok((login.clone(), platform.to_string(), self_id.to_string()));
    }
    let platform = flag(args, "--platform").filter(|s| !s.is_empty()).ok_or(
        "history 查询需要 --login <platform>:<self_id> 或 --platform 与 --self-id 以限定账号",
    )?;
    let self_id = flag(args, "--self-id").filter(|s| !s.is_empty()).ok_or(
        "history 查询需要 --login <platform>:<self_id> 或 --platform 与 --self-id 以限定账号",
    )?;
    Ok((format!("{platform}:{self_id}"), platform, self_id))
}

pub fn query(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let path = source_db_path(instance, args);
    if !path.exists() {
        return Err(format!("历史库不存在: {}", path.display()));
    }
    let (login, platform, self_id) = resolve_login(args)?;
    let db = Db::open_readonly(&path)?;
    if !table_exists(&db, "main", "message_records") {
        return Err("历史库缺少 message_records 表".into());
    }
    let limit = flag_u64(args, "--limit")?.unwrap_or(50).clamp(1, 500) as i64;
    let offset = flag_u64(args, "--offset")?.unwrap_or(0).min(1_000_000) as i64;
    let order = if flag(args, "--order").as_deref() == Some("asc") {
        "ASC"
    } else {
        "DESC"
    };
    let mut sql = String::from(
        "SELECT id, platform, self_id, message_id, channel_id, guild_id, user_id, user_name, member_nick, content_rich, time, is_reply, has_image, image_count, has_at, is_video, is_forward, is_voice FROM message_records WHERE platform = ? AND self_id = ?",
    );
    let mut params: Vec<SqlVal> = vec![
        SqlVal::Text(platform.clone()),
        SqlVal::Text(self_id.clone()),
    ];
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
    sql.push_str(&format!(
        " ORDER BY time {order}, id {order} LIMIT ? OFFSET ?"
    ));
    params.push(SqlVal::Int(limit));
    params.push(SqlVal::Int(offset));
    let rows = db
        .query_write(&sql, &params)
        .map_err(|e| format!("查询历史库失败: {e}"))?;
    let messages: Vec<Value> = rows
        .iter()
        .map(|r| {
            let id = r[0].as_i64();
            json!({
                "event_id": format!("{EVENT_PREFIX}{platform}:{self_id}:{id}"),
                "history_id": id,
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
        })
        .collect();
    Ok(
        json!({"ok": true, "login_id": login, "limit": limit, "offset": offset, "order": order.to_lowercase(), "count": messages.len(), "messages": messages}),
    )
}

/// 将已 ATTACH 为 legacy 的旧库日聚合幂等合并进 daily_stats。
/// - 群日聚合优先取 message_user_stats_daily（stat_date 为北京时间 YYYY-MM-DD），platform 按群号从 message_records 映射；
///   私聊因 message_user_stats_daily 无 channel_id/platform 列，直接从 message_records 按北京日与规范化 channel_id 聚合。
/// - 已存在 V3 原生非导入消息的 (day, channel_id) 跳过，保留原生 daily_stats；其余先删后插，重复执行幂等。
fn import_daily_stats_attached(db: &Db, cols: &HashSet<String>) -> Result<Value, String> {
    let has_records = table_exists(db, "legacy", "message_records");
    let exprs = source_exprs(cols);
    db.exec("DROP TABLE IF EXISTS temp.hist_daily_stage; DROP TABLE IF EXISTS temp.hist_guild_platform;")?;
    db.exec(
        "CREATE TEMP TABLE hist_daily_stage (day TEXT NOT NULL, platform TEXT NOT NULL, channel_id TEXT NOT NULL, group_id TEXT NOT NULL, user_id TEXT NOT NULL, count INTEGER NOT NULL, PRIMARY KEY(day, platform, channel_id, user_id)); \
         CREATE TEMP TABLE hist_guild_platform (guild_id TEXT PRIMARY KEY, platform TEXT NOT NULL);",
    )?;
    if has_records {
        db.execute(
            "INSERT INTO temp.hist_guild_platform(guild_id, platform) SELECT COALESCE(r.guild_id, '') AS g, MIN(r.platform) FROM legacy.message_records r WHERE COALESCE(r.guild_id, '') != '' GROUP BY g",
            &[],
        )?;
    }

    let has_user_daily = table_exists(db, "legacy", "message_user_stats_daily");
    let user_daily_cols = if has_user_daily {
        table_columns(db, "legacy", "message_user_stats_daily")
    } else {
        HashSet::new()
    };
    let use_user_daily = has_user_daily
        && ["guild_id", "stat_date", "user_id", "msg_count"]
            .iter()
            .all(|c| user_daily_cols.contains(*c));

    if use_user_daily {
        let day_expr = "CASE WHEN d.stat_date LIKE '____-__-__' THEN d.stat_date ELSE date(CAST(d.stat_date AS INTEGER), 'unixepoch', '+8 hours') END";
        let g_ch =
            "CASE WHEN d.guild_id LIKE 'group:%' THEN substr(d.guild_id, 7) ELSE d.guild_id END";
        db.execute(
            &format!(
                "INSERT INTO temp.hist_daily_stage(day, platform, channel_id, group_id, user_id, count) \
                 SELECT {day_expr}, COALESCE(gp.platform, CASE WHEN d.guild_id LIKE '%@chatroom' THEN 'wechat' ELSE 'red' END), {g_ch}, {g_ch}, COALESCE(d.user_id, ''), COALESCE(d.msg_count, 0) \
                 FROM legacy.message_user_stats_daily d LEFT JOIN temp.hist_guild_platform gp ON gp.guild_id = d.guild_id \
                 WHERE COALESCE(d.guild_id, '') != '' AND COALESCE(d.msg_count, 0) > 0 \
                 ON CONFLICT(day, platform, channel_id, user_id) DO UPDATE SET count = excluded.count"
            ),
            &[],
        )?;
    }

    if has_records {
        let group_where = if use_user_daily {
            exprs.is_private.clone()
        } else {
            "1 = 1".to_string()
        };
        db.execute(
            &format!(
                "INSERT INTO temp.hist_daily_stage(day, platform, channel_id, group_id, user_id, count) \
                 SELECT strftime('%Y-%m-%d', r.time, 'unixepoch', '+8 hours'), r.platform, {ch}, {grp}, COALESCE(r.user_id, ''), COUNT(*) \
                 FROM legacy.message_records r WHERE {where_sql} AND r.time IS NOT NULL \
                 GROUP BY 1, 2, 3, 4, 5 \
                 ON CONFLICT(day, platform, channel_id, user_id) DO UPDATE SET count = excluded.count",
                ch = exprs.norm_channel,
                grp = exprs.norm_group,
                where_sql = group_where,
            ),
            &[],
        )?;
    }

    let pairs: Vec<(String, String)> = db
        .query_write(
            "SELECT DISTINCT day, channel_id FROM temp.hist_daily_stage ORDER BY day, channel_id",
            &[],
        )?
        .into_iter()
        .map(|r| (r[0].as_str().to_string(), r[1].as_str().to_string()))
        .collect();

    let mut written_days = 0u64;
    let mut skipped_native = 0u64;
    db.exec("BEGIN IMMEDIATE")?;
    let tx_res: Result<(), String> = (|| {
        for (day, channel_id) in &pairs {
            let Some((start, end)) = beijing_day_bounds(day) else {
                continue;
            };
            let native = db.query_write(
                "SELECT 1 FROM messages WHERE channel_id = ? AND timestamp >= ? AND timestamp < ? AND event_id NOT LIKE 'hist:%' AND event_id NOT LIKE 'legacy:%' LIMIT 1",
                &[SqlVal::Text(channel_id.clone()), SqlVal::Int(start), SqlVal::Int(end)],
            )?;
            if !native.is_empty() {
                skipped_native += 1;
                continue;
            }
            db.execute(
                "DELETE FROM daily_stats WHERE day = ? AND channel_id = ?",
                &[SqlVal::Text(day.clone()), SqlVal::Text(channel_id.clone())],
            )?;
            db.execute(
                "INSERT INTO daily_stats(day, platform, channel_id, group_id, user_id, count) SELECT day, platform, channel_id, group_id, user_id, count FROM temp.hist_daily_stage WHERE day = ? AND channel_id = ?",
                &[SqlVal::Text(day.clone()), SqlVal::Text(channel_id.clone())],
            )?;
            written_days += 1;
        }
        Ok(())
    })();
    if let Err(e) = tx_res {
        let _ = db.exec("ROLLBACK");
        let _ = db.exec("DROP TABLE IF EXISTS temp.hist_daily_stage; DROP TABLE IF EXISTS temp.hist_guild_platform;");
        return Err(e);
    }
    db.exec("COMMIT")?;
    let now = crate::util::now_secs();
    let _ = meta_set(
        db,
        "history_import:daily_channel_days",
        &written_days.to_string(),
    );
    let _ = meta_set(
        db,
        "history_import:daily_skipped_native",
        &skipped_native.to_string(),
    );
    let _ = meta_set(db, "history_import:daily_updated_at", &now.to_string());
    let _ = db.exec("DROP TABLE IF EXISTS temp.hist_daily_stage; DROP TABLE IF EXISTS temp.hist_guild_platform;");
    let sum_row = db
        .query_write(
            "SELECT COUNT(*), COALESCE(SUM(count), 0) FROM daily_stats",
            &[],
        )
        .unwrap_or_default();
    let (ds_rows, ds_sum) = sum_row
        .first()
        .map(|r| (r[0].as_i64(), r[1].as_i64()))
        .unwrap_or((0, 0));
    Ok(json!({
        "ok": true,
        "source": if use_user_daily { "message_user_stats_daily+private_records" } else { "message_records" },
        "channel_days_written": written_days,
        "channel_days_skipped_native": skipped_native,
        "daily_stats_rows": ds_rows,
        "daily_stats_sum": ds_sum,
    }))
}

pub fn import(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let path = source_db_path(instance, args);
    if !path.exists() {
        return Err(format!("历史库不存在: {}", path.display()));
    }
    let batch_size = flag_u64(args, "--batch")?
        .unwrap_or(50_000)
        .clamp(1, 500_000);
    let max_rows = flag_u64(args, "--max-rows")?;
    let daily_only = has_flag(args, "--daily-only");
    let file_meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    let source_size = file_meta.len();
    let db = Db::open(&instance.db_path())?;
    // 大库导入期间放宽本会话页缓存并把临时排序放在内存（连接关闭即释放，不改全局/落盘配置），避免随机索引页反复落闪存。
    let _ = db.exec("PRAGMA cache_size = -65536; PRAGMA temp_store = MEMORY;");
    db.exec(&format!(
        "ATTACH DATABASE '{}' AS legacy",
        sql_quote_path(&path)
    ))?;
    let run_result = (|| -> Result<Value, String> {
        if !table_exists(&db, "legacy", "message_records") {
            let daily = import_daily_stats_attached(&db, &HashSet::new())?;
            return Ok(
                json!({"ok": true, "skipped": true, "reason": "源库缺少 message_records 表，已跳过明细导入", "inserted": 0, "complete": true, "daily": daily}),
            );
        }
        let cols = table_columns(&db, "legacy", "message_records");
        if !cols.contains("id")
            || !cols.contains("time")
            || !cols.contains("platform")
            || !cols.contains("self_id")
        {
            return Err("源库 message_records 缺少必需列（id/platform/self_id/time）".into());
        }
        let exprs = source_exprs(&cols);
        if daily_only {
            let daily = import_daily_stats_attached(&db, &cols)?;
            return Ok(json!({"ok": true, "daily_only": true, "daily": daily}));
        }
        let source = db.query_write("SELECT COUNT(*), COALESCE(MIN(id), 0), COALESCE(MAX(id), 0) FROM legacy.message_records", &[])?;
        let source_rows = source.first().map(|r| r[0].as_i64()).unwrap_or(0);
        let min_id = source.first().map(|r| r[1].as_i64()).unwrap_or(0);
        let max_id = source.first().map(|r| r[2].as_i64()).unwrap_or(0);
        let before = imported_count(&db);

        let saved_size = meta_get(&db, "history_import:source_size")
            .or_else(|| meta_get(&db, "legacy_import:source_size"))
            .and_then(|s| s.parse::<u64>().ok());
        let saved_cursor = read_cursor(&db);
        let canon_path = path
            .canonicalize()
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .to_string();
        let same_source = saved_size == Some(source_size)
            || meta_get(&db, "history_import:source_path").as_deref() == Some(canon_path.as_str());
        let mut cursor = if has_flag(args, "--from-start") || !same_source {
            min_id - 1
        } else {
            saved_cursor.clamp(min_id - 1, max_id)
        };
        let resume_from = cursor;

        let mut inserted_total = 0i64;
        let mut batches = 0u64;
        let mut processed = 0i64;
        while cursor < max_id {
            let remaining = max_rows.map(|m| m as i64 - processed).unwrap_or(i64::MAX);
            if remaining <= 0 {
                break;
            }
            let batch_limit = (batch_size as i64).min(remaining);
            let binfo = db.query_write(
                "SELECT COUNT(*), COALESCE(MAX(id), 0) FROM (SELECT id FROM legacy.message_records WHERE id > ? ORDER BY id LIMIT ?)",
                &[SqlVal::Int(cursor), SqlVal::Int(batch_limit)],
            )?;
            let batch_rows = binfo.first().map(|r| r[0].as_i64()).unwrap_or(0);
            let batch_max = binfo.first().map(|r| r[1].as_i64()).unwrap_or(cursor);
            if batch_rows == 0 {
                cursor = max_id;
                break;
            }
            db.exec("BEGIN IMMEDIATE")?;
            let insert_res = db.execute(
                &format!(
                    "INSERT OR IGNORE INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at) \
                     SELECT '{EVENT_PREFIX}' || r.platform || ':' || r.self_id || ':' || r.id, r.platform, 'history', r.platform || ':' || r.self_id, r.self_id, \
                            {ch}, {grp}, COALESCE(r.user_id, ''), COALESCE(r.message_id, ''), COALESCE({text}, ''), \
                            json_object('source', 'history-v1', 'id', r.id, 'user_name', {uname}, 'member_nick', {nick}, 'guild_name', {gname}, 'channel_type', {ctype}, 'has_image', {himg}, 'image_count', {icnt}, 'is_forward', {ifwd}, 'is_reply', {irep}), \
                            r.time, r.time * 1000 \
                     FROM legacy.message_records r \
                     WHERE r.id > ? AND r.id <= ? \
                       AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.login_id = r.platform || ':' || r.self_id AND m.message_id = r.message_id AND m.message_id != '' AND m.event_id NOT LIKE 'hist:%' AND m.event_id NOT LIKE 'legacy:%') \
                     ORDER BY r.id",
                    ch = exprs.norm_channel,
                    grp = exprs.norm_group,
                    text = if cols.contains("content_rich") { "r.content_rich" } else { "''" },
                    uname = if cols.contains("user_name") { "COALESCE(r.user_name, '')" } else { "''" },
                    nick = if cols.contains("member_nick") { "COALESCE(r.member_nick, '')" } else { "''" },
                    gname = if cols.contains("guild_name") { "COALESCE(r.guild_name, '')" } else { "''" },
                    ctype = if cols.contains("channel_type") { "COALESCE(r.channel_type, 0)" } else { "0" },
                    himg = if cols.contains("has_image") { "COALESCE(r.has_image, 0)" } else { "0" },
                    icnt = if cols.contains("image_count") { "COALESCE(r.image_count, 0)" } else { "0" },
                    ifwd = if cols.contains("is_forward") { "COALESCE(r.is_forward, 0)" } else { "0" },
                    irep = if cols.contains("is_reply") { "COALESCE(r.is_reply, 0)" } else { "0" },
                ),
                &[SqlVal::Int(cursor), SqlVal::Int(batch_max)],
            );
            match insert_res {
                Ok(changes) => {
                    meta_set(&db, CURSOR_KEY, &batch_max.to_string())?;
                    meta_set(&db, LEGACY_CURSOR_KEY, &batch_max.to_string())?;
                    db.exec("COMMIT")?;
                    inserted_total += changes;
                    processed += batch_rows;
                    batches += 1;
                    cursor = batch_max;
                }
                Err(error) => {
                    let _ = db.exec("ROLLBACK");
                    return Err(format!("导入批次 ({cursor}, {batch_max}] 失败: {error}"));
                }
            }
            if batches % 10 == 0 {
                eprintln!(
                    "history import: cursor={cursor} inserted={inserted_total} batches={batches}"
                );
            }
        }
        let after = imported_count(&db);
        let now = crate::util::now_secs();
        for (key, value) in [
            (
                "history_import:source_rows".to_string(),
                source_rows.to_string(),
            ),
            (
                "legacy_import:source_rows".to_string(),
                source_rows.to_string(),
            ),
            (
                "history_import:imported_rows".to_string(),
                after.to_string(),
            ),
            ("legacy_import:imported_rows".to_string(), after.to_string()),
            (
                "history_import:source_size".to_string(),
                source_size.to_string(),
            ),
            (
                "legacy_import:source_size".to_string(),
                source_size.to_string(),
            ),
            (CURSOR_KEY.to_string(), cursor.to_string()),
            (LEGACY_CURSOR_KEY.to_string(), cursor.to_string()),
            ("history_import:updated_at".to_string(), now.to_string()),
            ("legacy_import:updated_at".to_string(), now.to_string()),
            ("history_import:source_path".to_string(), canon_path),
        ] {
            meta_set(&db, &key, &value)?;
        }
        let daily = if has_flag(args, "--no-daily") {
            Value::Null
        } else {
            import_daily_stats_attached(&db, &cols)?
        };
        Ok(json!({
            "ok": true, "source_rows": source_rows, "inserted": inserted_total,
            "imported_before": before, "imported_after": after, "batches": batches,
            "processed_this_run": processed, "cursor": cursor, "max_id": max_id,
            "resume_from": resume_from, "resumed": resume_from > min_id - 1,
            "complete": cursor >= max_id, "batch_size": batch_size, "updated_at": now,
            "daily": daily,
        }))
    })();
    let _ = db.exec("DETACH DATABASE legacy");
    drop(db);
    let mut value = run_result?;
    if has_flag(args, "--archive-after") {
        let complete = value
            .get("complete")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            && !value
                .get("daily_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if complete {
            let check = verify_with_path(instance, path.clone())?;
            if check.get("ok").and_then(Value::as_bool) == Some(true) {
                match archive_file(
                    instance,
                    &path,
                    flag(args, "--to").map(PathBuf::from).as_deref(),
                ) {
                    Ok(arch) => {
                        value["archived"] = json!(true);
                        value["archive"] = arch;
                    }
                    Err(e) => {
                        value["archived"] = json!(false);
                        value["archive_error"] = json!(e);
                    }
                }
            } else {
                value["archived"] = json!(false);
                value["archive_error"] = json!("导入核验未通过，未归档源库");
            }
        } else {
            value["archived"] = json!(false);
            value["archive_error"] = json!("本次导入未完成（可能受 --max-rows 限制），未归档源库");
        }
    }
    Ok(value)
}

fn import_daily_only(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let path = source_db_path(instance, args);
    if !path.exists() {
        return Err(format!("历史库不存在: {}", path.display()));
    }
    let db = Db::open(&instance.db_path())?;
    let _ = db.exec("PRAGMA cache_size = -65536; PRAGMA temp_store = MEMORY;");
    db.exec(&format!(
        "ATTACH DATABASE '{}' AS legacy",
        sql_quote_path(&path)
    ))?;
    let cols = if table_exists(&db, "legacy", "message_records") {
        table_columns(&db, "legacy", "message_records")
    } else {
        HashSet::new()
    };
    let res = import_daily_stats_attached(&db, &cols);
    let _ = db.exec("DETACH DATABASE legacy");
    drop(db);
    let mut v = res?;
    v["file"] = json!(path);
    Ok(v)
}

pub fn verify(instance: &Instance) -> Result<Value, String> {
    verify_with_path(instance, existing_archive_path(instance))
}

fn existing_archive_path(instance: &Instance) -> PathBuf {
    source_db_path(instance, &[])
}

pub fn verify_file(instance: &Instance, path: PathBuf) -> Result<Value, String> {
    verify_with_path(instance, path)
}

fn verify_with_path(instance: &Instance, path: PathBuf) -> Result<Value, String> {
    if !path.exists() {
        return Err(format!("历史库不存在: {}", path.display()));
    }
    let db = Db::open(&instance.db_path())?;
    let _ = db.exec("PRAGMA cache_size = -65536; PRAGMA temp_store = MEMORY;");
    db.exec(&format!(
        "ATTACH DATABASE '{}' AS legacy",
        sql_quote_path(&path)
    ))?;
    let result = (|| -> Result<Value, String> {
        if !table_exists(&db, "legacy", "message_records") {
            return Ok(
                json!({"ok": true, "skipped": true, "reason": "源库没有 message_records 表，无需核对明细", "accounts": []}),
            );
        }
        let cols = table_columns(&db, "legacy", "message_records");
        let exprs = source_exprs(&cols);
        let src = db.query_write("SELECT platform || ':' || self_id AS login_id, COUNT(*), COALESCE(SUM(time), 0), COALESCE(MIN(time), 0), COALESCE(MAX(time), 0) FROM legacy.message_records GROUP BY platform, self_id ORDER BY login_id", &[])
            .map_err(|e| format!("读取历史库账号统计失败: {e}"))?;
        let overlap = db.query_write(
            &format!(
                "SELECT r.platform || ':' || r.self_id AS login_id, COUNT(*), COALESCE(SUM(r.time), 0) FROM legacy.message_records r \
                 WHERE COALESCE(r.message_id, '') != '' AND EXISTS (SELECT 1 FROM messages m WHERE m.login_id = r.platform || ':' || r.self_id AND m.message_id = r.message_id AND m.event_id NOT LIKE '{EVENT_PREFIX}%' AND m.event_id NOT LIKE '{LEGACY_EVENT_PREFIX}%') \
                 GROUP BY r.platform, r.self_id"
            ),
            &[],
        )
        .map_err(|e| format!("统计与原生消息重叠行失败: {e}"))?;
        let mut overlap_map: HashMap<String, (i64, i64)> = HashMap::new();
        for r in &overlap {
            overlap_map.insert(r[0].as_str().to_string(), (r[1].as_i64(), r[2].as_i64()));
        }
        let dst = db.query_write(
            &format!("SELECT login_id, COUNT(*), COALESCE(SUM(timestamp), 0), COALESCE(MIN(timestamp), 0), COALESCE(MAX(timestamp), 0) FROM messages WHERE event_id LIKE '{EVENT_PREFIX}%' GROUP BY login_id ORDER BY login_id"),
            &[],
        )
        .map_err(|e| format!("读取新库历史记录统计失败: {e}"))?;
        let mut dst_map: HashMap<String, (i64, i64, i64, i64)> = HashMap::new();
        for r in &dst {
            dst_map.insert(
                r[0].as_str().to_string(),
                (r[1].as_i64(), r[2].as_i64(), r[3].as_i64(), r[4].as_i64()),
            );
        }
        let mut accounts = Vec::new();
        let mut all_ok = true;
        for r in &src {
            let login = r[0].as_str().to_string();
            let src_count = r[1].as_i64();
            let src_sum = r[2].as_i64();
            let src_min = r[3].as_i64();
            let src_max = r[4].as_i64();
            let (ov_c, ov_s) = overlap_map.get(&login).copied().unwrap_or((0, 0));
            let exp_count = src_count - ov_c;
            let exp_sum = src_sum - ov_s;
            let got = dst_map.remove(&login);
            let (gc, gs, gmin, gmax) = got.unwrap_or((0, 0, 0, 0));
            let exact = gc == exp_count
                && gs == exp_sum
                && (ov_c > 0 || (gmin == src_min && gmax == src_max));
            if !exact {
                all_ok = false;
            }
            accounts.push(json!({
                "login_id": login,
                "source": {"count": src_count, "sum_time": src_sum, "min_time": src_min, "max_time": src_max},
                "overlap_with_native": ov_c,
                "expected_imported": exp_count,
                "imported": {"count": gc, "sum_time": gs, "min_time": gmin, "max_time": gmax},
                "ok": exact,
            }));
        }
        for (login, g) in dst_map {
            all_ok = false;
            accounts.push(json!({"login_id": login, "imported": {"count": g.0, "sum_time": g.1, "min_time": g.2, "max_time": g.3}, "ok": false, "detail": "新库中存在历史库没有的已导入账号记录"}));
        }
        // 内层用 messages.event_id 唯一索引精确探测（不要写成 m.event_id = 拼接表达式 的内层 EXISTS，避免退化成全表笛卡尔积）。
        let private_bad = db
            .query_write(
                &format!(
                    "SELECT COUNT(*) FROM legacy.message_records r \
                     JOIN messages m ON m.event_id = '{EVENT_PREFIX}' || r.platform || ':' || r.self_id || ':' || r.id \
                     WHERE {is_priv} AND COALESCE(m.group_id, '') != ''",
                    is_priv = exprs.is_private
                ),
                &[],
            )
            .map(|rows| rows.first().map(|r| r[0].as_i64()).unwrap_or(0))
            .map_err(|e| format!("私聊 group_id 核验失败: {e}"))?;
        if private_bad > 0 {
            all_ok = false;
        }
        Ok(
            json!({"ok": all_ok, "path": path, "accounts": accounts, "private_group_mismatches": private_bad}),
        )
    })();
    let _ = db.exec("DETACH DATABASE legacy");
    drop(db);
    result
}

pub(crate) fn archive_file(
    instance: &Instance,
    src: &Path,
    to_dir: Option<&Path>,
) -> Result<Value, String> {
    if !src.exists() {
        return Err(format!("历史库不存在: {}", src.display()));
    }
    let dir = to_dir
        .map(Path::to_path_buf)
        .unwrap_or_else(|| default_archive_dir(instance));
    let src_abs = src.canonicalize().unwrap_or_else(|_| src.to_path_buf());
    if let Ok(dir_abs) = dir.canonicalize() {
        if src_abs.parent() == Some(dir_abs.as_path()) {
            return Ok(
                json!({"ok": true, "archived": true, "already_archived": true, "to": src_abs, "size_bytes": std::fs::metadata(&src_abs).map(|m| m.len()).unwrap_or(0)}),
            );
        }
    }
    crate::util::ensure_dir(&dir).map_err(|e| format!("创建归档目录失败: {e}"))?;
    let mut dest = dir.join("bot.db");
    if dest.exists() {
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        dest = dir.join(format!("bot-{stamp}.db"));
        if dest.exists() {
            dest = dir.join(format!("bot-{stamp}-{}.db", crate::util::random_hex(2)));
        }
    }
    move_file_verified(src, &dest)?;
    for suffix in ["-wal", "-shm"] {
        let side_src = PathBuf::from(format!("{}{}", src.to_string_lossy(), suffix));
        if side_src.exists() {
            let side_dest = PathBuf::from(format!("{}{}", dest.to_string_lossy(), suffix));
            let _ = move_file_verified(&side_src, &side_dest);
        }
    }
    if let Some(parent) = src.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    Ok(
        json!({"ok": true, "archived": true, "already_archived": false, "from": src, "to": dest, "size_bytes": size}),
    )
}

fn move_file_verified(src: &Path, dest: &Path) -> Result<(), String> {
    if std::fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dest).map_err(|e| format!("跨盘复制 {} 失败: {e}", src.display()))?;
    let src_len = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    let dst_len = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if src_len != dst_len {
        let _ = std::fs::remove_file(dest);
        return Err(format!(
            "跨盘复制字节数不符：源 {src_len} vs 目标 {dst_len}"
        ));
    }
    if src.extension().and_then(|s| s.to_str()) == Some("db") {
        match Db::open_readonly(dest).and_then(|d| d.query_write("PRAGMA quick_check", &[])) {
            Ok(rows) if rows.first().and_then(|r| r.first()).map(|v| v.as_str()) == Some("ok") => {}
            other => {
                let _ = std::fs::remove_file(dest);
                return Err(format!("归档副本完整性校验失败: {other:?}"));
            }
        }
    }
    std::fs::remove_file(src).map_err(|e| format!("删除已归档源文件失败: {e}"))
}

fn archive_cli(instance: &Instance, args: &[String]) -> Result<Value, String> {
    let src = source_db_path(instance, args);
    if !src.exists() {
        return Err(format!("历史库不存在: {}", src.display()));
    }
    if !has_flag(args, "--force") {
        let check = verify_with_path(instance, src.clone())?;
        if check.get("ok").and_then(Value::as_bool) != Some(true) {
            return Err("历史导入尚未完成或校验未通过，拒绝归档；请先运行 acumen history import 完成导入，确认不导入明细仍要归档可加 --force".into());
        }
    }
    archive_file(
        instance,
        &src,
        flag(args, "--to").map(PathBuf::from).as_deref(),
    )
}

fn subcommand(args: &[String]) -> String {
    const VALUE_FLAGS: &[&str] = &[
        "--root",
        "--file",
        "--to",
        "--login",
        "--platform",
        "--self-id",
        "--group",
        "--user",
        "--since",
        "--until",
        "--keyword",
        "--limit",
        "--offset",
        "--order",
        "--batch",
        "--max-rows",
        "--channel",
        "--kind",
    ];
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if VALUE_FLAGS.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
        }
        return a.clone();
    }
    "status".into()
}

fn args_without_subcommand(args: &[String]) -> Vec<String> {
    const VALUE_FLAGS: &[&str] = &[
        "--root",
        "--file",
        "--to",
        "--login",
        "--platform",
        "--self-id",
        "--group",
        "--user",
        "--since",
        "--until",
        "--keyword",
        "--limit",
        "--offset",
        "--order",
        "--batch",
        "--max-rows",
        "--channel",
        "--kind",
    ];
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    let mut removed = false;
    while i < args.len() {
        let a = &args[i];
        if VALUE_FLAGS.contains(&a.as_str()) {
            out.push(a.clone());
            if let Some(v) = args.get(i + 1) {
                out.push(v.clone());
            }
            i += 2;
            continue;
        }
        if !removed && !a.starts_with("--") {
            removed = true;
            i += 1;
            continue;
        }
        out.push(a.clone());
        i += 1;
    }
    out
}

pub fn cli(instance: &Instance, args: &[String]) -> Result<(u32, String), String> {
    let sub = subcommand(args);
    let value = match sub.as_str() {
        "status" => {
            if flag(args, "--file").is_some() {
                status_with_args(instance, args)?
            } else {
                status(instance)?
            }
        }
        "query" => query(instance, args)?,
        "search" => return crate::search::cli_search(instance, &args_without_subcommand(args)),
        "index" => return crate::search::cli_index(instance, &args_without_subcommand(args)),
        "import" => import(instance, args)?,
        "daily" | "import-daily" => import_daily_only(instance, args)?,
        "archive" => archive_cli(instance, args)?,
        "verify" => {
            if flag(args, "--file").is_some() {
                verify_with_path(instance, source_db_path(instance, args))?
            } else {
                verify(instance)?
            }
        }
        other => {
            return Err(format!(
                "未知 history 子命令: {other}（可用 status / query / search / index / import / daily / archive / verify）"
            ));
        }
    };
    let code = if sub == "verify" && value.get("ok").and_then(Value::as_bool) == Some(false) {
        2
    } else {
        0
    };
    Ok((
        code,
        serde_json::to_string_pretty(&value).unwrap_or_default(),
    ))
}
