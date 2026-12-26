//! 宿主长期记忆检索接线：核心 FTS5 索引与查询缓存位于 acumen-history。

use crate::db::{Db, SqlVal};
use crate::instance::Instance;
use acumen_history::MAX_OFFSET;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub use acumen_history::{SearchIndex, SearchParams, SyncReport, context};

fn cli_flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn cli_has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn parse_time_arg(raw: &str, is_until: bool) -> Result<i64, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("时间不能为空".into());
    }
    if let Ok(n) = raw.parse::<i64>() {
        return Ok(if n > 1_000_000_000_000 { n / 1000 } else { n });
    }
    let tz = chrono::FixedOffset::east_opt(8 * 3600).ok_or("bad timezone")?;
    use chrono::TimeZone;
    if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        let naive = date.and_hms_opt(0, 0, 0).ok_or("bad date")?;
        let start = tz
            .from_local_datetime(&naive)
            .single()
            .ok_or("bad date")?
            .timestamp();
        return Ok(if is_until { start + 86400 } else { start });
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, fmt) {
            if let Some(dt) = tz.from_local_datetime(&naive).single() {
                return Ok(dt.timestamp());
            }
        }
    }
    Err(format!(
        "无法解析时间 {raw}（支持 YYYY-MM-DD、YYYY-MM-DDTHH:MM 或 Unix 秒）"
    ))
}

/// 宿主后台索引循环：每 2.5 秒或有新消息通知时增量追平，不阻塞事件处理与模型请求。
pub async fn index_loop(app: Arc<crate::app::App>) {
    tokio::time::sleep(std::time::Duration::from_millis(350)).await;
    let mut announced = false;
    let mut was_building = false;
    let mut logged_ready = false;
    loop {
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let search = app.search.clone();
        let db = app.db.clone();
        let result = tokio::task::spawn_blocking(move || search.sync_pending(&db, 1)).await;
        let report = match result {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                app.log_line(&format!("warn: search index sync failed: {e}"));
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }
            Err(e) => {
                app.log_line(&format!("warn: search index task failed: {e}"));
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                continue;
            }
        };
        if report.scanned > 0 {
            app.search.set_building(true);
            was_building = true;
            logged_ready = false;
            if !announced {
                announced = true;
                app.log_line(&format!(
                    "search index building: {} rows indexed so far (high_water={})",
                    report.indexed_rows, report.high_water
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            continue;
        }
        app.search.set_building(false);
        if !logged_ready || was_building {
            logged_ready = true;
            app.log_line(&format!(
                "search index ready: {} rows indexed (high_water={})",
                report.indexed_rows, report.high_water
            ));
            was_building = false;
        }
        tokio::select! {
            _ = app.search.wake().notified() => {},
            _ = tokio::time::sleep(std::time::Duration::from_millis(2500)) => {},
        }
    }
}

// ===================== CLI =====================

pub fn cli_index(instance: &Instance, args: &[String]) -> Result<(u32, String), String> {
    let db_path = instance.db_path();
    if !db_path.exists() {
        return Err(format!("消息库不存在：{}", db_path.display()));
    }
    let main = Db::open_aux(&db_path)?;
    let index = SearchIndex::open_at(&instance.data_dir().join("search.db"))?;
    if cli_has(args, "--rebuild") {
        index.rebuild()?;
    }
    let report = index.sync_pending(&main, 0)?;
    let status = index.status();
    let out = json!({
        "ok": true, "path": index.path(), "scanned": report.scanned, "indexed": report.indexed,
        "seconds": (report.seconds * 1000.0).round() / 1000.0,
        "indexed_rows": status["indexed_rows"], "high_water": status["high_water"],
        "size_bytes": status["size_bytes"], "updated_at": status["updated_at"],
    });
    Ok((0, serde_json::to_string_pretty(&out).unwrap_or_default()))
}

fn ansi_hit(enabled: bool, text: &str) -> String {
    if enabled && !text.is_empty() {
        format!("\x1b[1;36m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn format_thousands(n: i64) -> String {
    let raw = n.to_string();
    let mut out = String::new();
    for (i, ch) in raw.chars().enumerate() {
        if i > 0 && (raw.len() - i) % 3 == 0 && ch.is_ascii_digit() {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn cli_search(instance: &Instance, args: &[String]) -> Result<(u32, String), String> {
    let db_path = instance.db_path();
    if !db_path.exists() {
        return Err(format!("消息库不存在：{}", db_path.display()));
    }
    let value_flags = [
        "--root",
        "--group",
        "--user",
        "--channel",
        "--platform",
        "--login",
        "--since",
        "--until",
        "--kind",
        "--limit",
        "--offset",
    ];
    let mut query_parts: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if value_flags.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
        }
        query_parts.push(a.clone());
        i += 1;
    }
    let query = query_parts.join(" ");
    if query.trim().is_empty() {
        return Err("用法：acumen history search <关键词…> [--group 群号] [--user 用户ID] [--channel 会话ID] [--since 日期] [--until 日期] [--kind image|voice|video|reply|mention] [--limit N] [--offset N] [--json]".into());
    }
    let main = Db::open_aux(&db_path)?;
    let index = SearchIndex::open_at(&instance.data_dir().join("search.db"))?;
    let pending = index.sync_pending(&main, 0)?;
    if pending.scanned > 0 && !cli_has(args, "--json") {
        eprintln!("已同步 {} 条新消息到记忆索引", pending.indexed);
    }
    let mut params = SearchParams {
        query,
        limit: cli_flag(args, "--limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(20)
            .clamp(1, 100),
        offset: cli_flag(args, "--offset")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
            .clamp(0, MAX_OFFSET),
        group_id: cli_flag(args, "--group"),
        user_id: cli_flag(args, "--user"),
        channel_id: cli_flag(args, "--channel"),
        platform: cli_flag(args, "--platform"),
        login_id: cli_flag(args, "--login"),
        kind: cli_flag(args, "--kind"),
        ..Default::default()
    };
    if let Some(s) = cli_flag(args, "--since") {
        params.since = Some(parse_time_arg(&s, false)?);
    }
    if let Some(u) = cli_flag(args, "--until") {
        params.until = Some(parse_time_arg(&u, true)?);
    }
    let value = index.search(&params)?;
    if cli_has(args, "--json") {
        return Ok((0, serde_json::to_string_pretty(&value).unwrap_or_default()));
    }
    let tty = unsafe { libc::isatty(1) == 1 } && std::env::var("NO_COLOR").is_err();
    let results = value
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = String::new();
    if results.is_empty() {
        out.push_str(&format!(
            "没有找到包含「{}」的消息。\n",
            value.get("query").and_then(Value::as_str).unwrap_or("")
        ));
    } else {
        for (idx, r) in results.iter().enumerate() {
            let ts = r.get("ts").and_then(Value::as_i64).unwrap_or(0);
            let when = chrono::DateTime::from_timestamp(ts.saturating_add(8 * 3600), 0)
                .map(|d| d.format("%m-%d %H:%M").to_string())
                .unwrap_or_default();
            let group = {
                let g = r.get("group_name").and_then(Value::as_str).unwrap_or("");
                let c = r.get("channel_name").and_then(Value::as_str).unwrap_or("");
                let id = r.get("channel_id").and_then(Value::as_str).unwrap_or("");
                if !g.is_empty() {
                    g.to_string()
                } else if !c.is_empty() {
                    c.to_string()
                } else {
                    id.to_string()
                }
            };
            let sender = {
                let s = r.get("sender").and_then(Value::as_str).unwrap_or("");
                if !s.is_empty() {
                    s.to_string()
                } else {
                    format!(
                        "用户 {}",
                        r.get("user_id").and_then(Value::as_str).unwrap_or("?")
                    )
                }
            };
            let snippet = r
                .get("snippet")
                .and_then(Value::as_array)
                .map(|pieces| {
                    pieces
                        .iter()
                        .map(|p| {
                            let t = p.get("text").and_then(Value::as_str).unwrap_or("");
                            if p.get("hit").and_then(Value::as_bool).unwrap_or(false) {
                                ansi_hit(tty, t)
                            } else {
                                t.to_string()
                            }
                        })
                        .collect::<String>()
                })
                .unwrap_or_else(|| {
                    r.get("text")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                });
            out.push_str(&format!(
                "{:>2}. {}  [{}] {}: {}\n",
                idx + 1 + params.offset,
                when,
                group,
                sender,
                snippet.replace('\n', " ⏎ ")
            ));
        }
        let more = if value
            .get("has_more")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            format!(
                "（还有更多，用 --offset {} 翻页）",
                params.offset + params.limit
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "\n显示 {} 条{} · {:.1} ms · 已索引 {} 条{}\n",
            results.len(),
            more,
            value.get("elapsed_ms").and_then(Value::as_u64).unwrap_or(0) as f64,
            format_thousands(
                value
                    .pointer("/index/indexed_rows")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            ),
            if value
                .get("relaxed")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                " · 已放宽为任一词匹配"
            } else {
                ""
            }
        ));
    }
    Ok((0, out.trim_end().to_string()))
}
