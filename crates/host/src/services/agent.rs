//! 全量智能体的宿主执行能力：只读数据库查询与宿主命令执行。
//!
//! 安全边界由宿主权限 + 插件授权共同约束：插件必须声明 `db_query` / `exec_command`，
//! 服务调用必须持有有效 invocation token（调用链、任务、会话纪元均校验）。
//! 数据库查询使用 SQLite OPEN_READONLY 连接，任何写入语句都会在存储层被拒绝。

use super::*;
use acumen_storage::QueryRows;
use serde_json::Map;
use std::path::PathBuf;
use tokio::io::{AsyncRead, AsyncReadExt};

const MAX_SQL_CHARS: usize = 20_000;
const MAX_CMD_CHARS: usize = 16_000;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_ROW_TEXT_CHARS: usize = 8_000;

fn sql_params(raw: Option<&Value>) -> Result<Vec<SqlVal>, ProtoError> {
    let Some(value) = raw else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| ProtoError::new("bad_params", "params must be an array"))?;
    if items.len() > 64 {
        return Err(ProtoError::new(
            "bad_params",
            "params supports at most 64 bindings",
        ));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            Value::Null => out.push(SqlVal::Null),
            Value::Bool(b) => out.push(SqlVal::Int(i64::from(*b))),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    out.push(SqlVal::Int(i));
                } else if let Some(u) = n.as_u64().filter(|u| *u <= i64::MAX as u64) {
                    out.push(SqlVal::Int(u as i64));
                } else {
                    return Err(ProtoError::new(
                        "bad_params",
                        "params only supports null / integer / string / bool",
                    ));
                }
            }
            Value::String(s) => out.push(SqlVal::Text(s.clone())),
            _ => {
                return Err(ProtoError::new(
                    "bad_params",
                    "params only supports null / integer / string / bool",
                ));
            }
        }
    }
    Ok(out)
}

fn clean_columns(columns: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashMap::new();
    columns
        .iter()
        .enumerate()
        .map(|(idx, name)| {
            let base = if name.trim().is_empty() {
                format!("c{idx}")
            } else {
                name.trim().to_string()
            };
            let count = seen.entry(base.clone()).or_insert(0usize);
            *count += 1;
            if *count == 1 {
                base
            } else {
                format!("{base}_{}", *count)
            }
        })
        .collect()
}

fn rows_to_json(columns: &[String], result: QueryRows) -> Value {
    let names = clean_columns(columns);
    let QueryRows {
        rows: raw_rows,
        truncated,
        ..
    } = result;
    let row_count = raw_rows.len();
    let rows: Vec<Value> = raw_rows
        .into_iter()
        .map(|row| {
            let mut obj = Map::new();
            for (idx, value) in row.into_iter().enumerate() {
                let name = names.get(idx).cloned().unwrap_or_else(|| format!("c{idx}"));
                let json_value = match value {
                    SqlVal::Null => Value::Null,
                    SqlVal::Int(n) => json!(n),
                    SqlVal::Text(s) => {
                        if s.chars().count() > MAX_ROW_TEXT_CHARS {
                            let mut clipped: String = s.chars().take(MAX_ROW_TEXT_CHARS).collect();
                            clipped
                                .push_str(&format!("…（已截断，原长 {} 字符）", s.chars().count()));
                            json!(clipped)
                        } else {
                            json!(s)
                        }
                    }
                };
                obj.insert(name, json_value);
            }
            Value::Object(obj)
        })
        .collect();
    json!({
        "columns": names,
        "rows": rows,
        "row_count": row_count,
        "truncated": truncated,
    })
}

pub(crate) async fn db_query(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "db_query")?;
    let _grant = require_grant(app, worker, &params)?;
    let database = params
        .get("database")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        .to_ascii_lowercase();
    let db = match database.as_str() {
        "main" | "acumen" | "acumen.db" => app.db_readonly.clone(),
        "search" | "search.db" | "index" => app.search_readonly.clone(),
        other => {
            return Err(ProtoError::new(
                "bad_params",
                format!("unknown database {other}; use main or search"),
            ));
        }
    };
    let sql = params
        .get("sql")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if sql.is_empty() {
        return Err(ProtoError::new("bad_params", "sql required"));
    }
    if sql.chars().count() > MAX_SQL_CHARS {
        return Err(ProtoError::new("bad_params", "sql too long"));
    }
    if sql.contains('\0') {
        return Err(ProtoError::new("bad_params", "sql contains NUL"));
    }
    // 只允许单条语句：去掉末尾分号/空白后不允许再出现分号，避免误把第二条写入语句吞掉。
    let trimmed = sql.trim_end_matches(|c: char| c == ';' || c.is_whitespace());
    if trimmed.contains(';') {
        return Err(ProtoError::new(
            "bad_params",
            "only one SQL statement is allowed per query",
        ));
    }
    let bind = sql_params(params.get("params"))?;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(100)
        .clamp(1, 500) as usize;
    let started = std::time::Instant::now();
    let sql_owned = trimmed.to_string();
    let db_for_task = db.clone();
    let outcome = tokio::time::timeout(
        Duration::from_secs(20),
        tokio::task::spawn_blocking(move || db_for_task.query_limited(&sql_owned, &bind, limit)),
    )
    .await;
    let result = match outcome {
        Ok(Ok(Ok(rows))) => rows,
        Ok(Ok(Err(error))) => return Err(ProtoError::new("db_error", error)),
        Ok(Err(error)) => {
            return Err(ProtoError::new(
                "db_error",
                format!("query task failed: {error}"),
            ));
        }
        Err(_) => {
            return Err(ProtoError::new(
                "timeout",
                "database query exceeded 20 seconds",
            ));
        }
    };
    let columns = result.columns.clone();
    let mut body = rows_to_json(&columns, result);
    if let Some(obj) = body.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        obj.insert("database".into(), json!(database));
        obj.insert(
            "elapsed_ms".into(),
            json!((started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0),
        );
        obj.insert("read_only".into(), json!(true));
    }
    Ok(body)
}

fn find_shell() -> String {
    for candidate in [
        "/data/data/com.termux/files/usr/bin/bash",
        "/data/data/com.termux/files/usr/bin/sh",
        "/bin/bash",
        "/bin/sh",
        "/system/bin/sh",
    ] {
        if std::path::Path::new(candidate).is_file() {
            return candidate.to_string();
        }
    }
    "sh".to_string()
}

fn resolve_cwd(root: &std::path::Path, raw: &str) -> Result<PathBuf, ProtoError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(root.to_path_buf());
    }
    let p = std::path::Path::new(raw);
    if p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(ProtoError::new(
            "bad_params",
            "cwd must be a relative path inside the instance root",
        ));
    }
    let full = root.join(p);
    if !full.is_dir() {
        return Err(ProtoError::new(
            "not_found",
            format!("cwd directory not found: {raw}"),
        ));
    }
    Ok(full)
}

async fn read_capped<R: AsyncRead + Unpin>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut truncated = false;
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                if out.len() < cap {
                    let take = (cap - out.len()).min(n);
                    out.extend_from_slice(&chunk[..take]);
                }
                if out.len() >= cap {
                    truncated = true;
                }
            }
            Err(_) => break,
        }
    }
    (out, truncated)
}

pub(crate) async fn exec_command(
    app: &Arc<App>,
    worker: &Arc<Worker>,
    params: Value,
) -> Result<Value, ProtoError> {
    require_perm(worker, "exec_command")?;
    let grant = require_grant(app, worker, &params)?;
    let command = params
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if command.is_empty() {
        return Err(ProtoError::new("bad_params", "command required"));
    }
    if command.chars().count() > MAX_CMD_CHARS {
        return Err(ProtoError::new("bad_params", "command too long"));
    }
    let timeout_secs = params
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .clamp(1, 300);
    let root = app.instance.root.clone();
    let cwd = resolve_cwd(
        &root,
        params.get("cwd").and_then(Value::as_str).unwrap_or(""),
    )?;
    let shell = params
        .get("shell")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(find_shell);
    let mut cmd = tokio::process::Command::new(&shell);
    cmd.arg("-c")
        .arg(command)
        .current_dir(&cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .env("ACUMEN_ROOT", &root)
        .env("ACUMEN_DATA", root.join("data"))
        .env("ACUMEN_DB", root.join("data/acumen.db"))
        .env("ACUMEN_SEARCH_DB", root.join("data/search.db"))
        .env("ACUMEN_STATE", root.join("state"))
        .env(
            "ACUMEN_PLUGIN_DATA",
            root.join("data/plugins").join(&worker.feature),
        )
        .env("ACUMEN_FEATURE", &worker.feature)
        .env("PYTHONIOENCODING", "utf-8");
    if let Some(extra) = params.get("env").and_then(Value::as_object) {
        for (key, value) in extra {
            if key.is_empty() || key.contains('\0') || key.contains('=') {
                continue;
            }
            if let Some(text) = value.as_str() {
                cmd.env(key, text);
            }
        }
    }
    #[cfg(unix)]
    cmd.process_group(0);
    let started = std::time::Instant::now();
    let mut child = cmd.spawn().map_err(|e| {
        ProtoError::new(
            "spawn_failed",
            format!("spawn shell {shell} in {}: {e}", cwd.display()),
        )
    })?;
    let pid = child.id().unwrap_or(0);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        match stdout {
            Some(stream) => read_capped(stream, MAX_OUTPUT_BYTES).await,
            None => (Vec::new(), false),
        }
    });
    let stderr_task = tokio::spawn(async move {
        match stderr {
            Some(stream) => read_capped(stream, MAX_OUTPUT_BYTES).await,
            None => (Vec::new(), false),
        }
    });
    let wait = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait()).await;
    let mut timed_out = false;
    let status = match wait {
        Ok(Ok(status)) => Some(status),
        Ok(Err(error)) => {
            return Err(ProtoError::new(
                "exec_failed",
                format!("wait for shell failed: {error}"),
            ));
        }
        Err(_) => {
            timed_out = true;
            #[cfg(unix)]
            if pid > 0 {
                // 整个进程组一起终止，避免子进程继续占用管道或资源。
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGKILL);
                }
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            None
        }
    };
    let (stdout_bytes, stdout_truncated) =
        tokio::time::timeout(Duration::from_millis(800), stdout_task)
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or((Vec::new(), true));
    let (stderr_bytes, stderr_truncated) =
        tokio::time::timeout(Duration::from_millis(800), stderr_task)
            .await
            .ok()
            .and_then(|r| r.ok())
            .unwrap_or((Vec::new(), true));
    let stdout_text = String::from_utf8_lossy(&stdout_bytes).to_string();
    let stderr_text = String::from_utf8_lossy(&stderr_bytes).to_string();
    Ok(json!({
        "ok": !timed_out && status.is_some_and(|s| s.success()),
        "exit_code": status.and_then(|s| s.code()),
        "stdout": stdout_text,
        "stderr": stderr_text,
        "truncated": stdout_truncated || stderr_truncated,
        "stdout_truncated": stdout_truncated,
        "stderr_truncated": stderr_truncated,
        "timed_out": timed_out,
        "timeout_seconds": timeout_secs,
        "duration_ms": started.elapsed().as_millis() as u64,
        "cwd": cwd.to_string_lossy(),
        "shell": shell,
        "feature": worker.feature,
        "actor_user_id": grant.actor.user_id,
    }))
}
