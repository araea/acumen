//! 全量智能体的宿主执行能力：只读数据库查询与宿主命令执行。
//!
//! 安全边界由宿主权限 + 插件授权共同约束：插件必须声明 `db_query` / `exec_command`，
//! 服务调用必须持有有效 invocation token（调用链、任务、会话纪元均校验）。
//! 数据库查询使用 SQLite OPEN_READONLY 连接，任何写入语句都会在存储层被拒绝。

use super::*;
use acumen_storage::QueryRows;
use serde_json::Map;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

const MAX_SQL_CHARS: usize = 200_000;
const MAX_CMD_CHARS: usize = 512_000;
/// 单次响应能安全塞进协议帧（1 MiB JSON）的内联输出预算；超过后走临时文件通道，完整保留不截断。
const MAX_INLINE_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_FRAME_SAFE_JSON: usize = 900_000;
/// 与任务上限一致：最长 24 小时，不再人为压到 5 分钟。
const MAX_EXEC_TIMEOUT_SECS: u64 = 86_400;
const MAX_ROW_TEXT_CHARS: usize = 65_536;
static EXEC_SPILL_SEQ: AtomicU64 = AtomicU64::new(1);

fn sql_params(raw: Option<&Value>) -> Result<Vec<SqlVal>, ProtoError> {
    let Some(value) = raw else {
        return Ok(Vec::new());
    };
    let items = value
        .as_array()
        .ok_or_else(|| ProtoError::new("bad_params", "params must be an array"))?;
    if items.len() > 256 {
        return Err(ProtoError::new(
            "bad_params",
            "params supports at most 256 bindings",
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
        .clamp(1, 100_000) as usize;
    let started = std::time::Instant::now();
    let sql_owned = trimmed.to_string();
    let db_for_task = db.clone();
    let outcome = tokio::time::timeout(
        Duration::from_secs(60),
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
                "database query exceeded 60 seconds",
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
    // 协议帧上限 1 MiB：结果过大时明确报错，提示缩小查询或改用 bash + sqlite3，避免静默超时。
    if serde_json::to_vec(&body).map(|b| b.len() > 900_000).unwrap_or(false) {
        return Err(ProtoError::new(
            "too_large",
            "query result exceeds 900 KB frame budget; lower limit, select fewer/shorter columns, or use bash + sqlite3",
        ));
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

/// shell 能做的一切：cwd 接受绝对路径、~ 路径或相对实例根目录的路径（只要目录存在）。
fn resolve_cwd(root: &std::path::Path, raw: &str) -> Result<PathBuf, ProtoError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(root.to_path_buf());
    }
    let expanded = if raw == "~" {
        std::env::var("HOME").unwrap_or_else(|_| raw.to_string())
    } else if let Some(rest) = raw.strip_prefix("~/") {
        format!("{}/{}", std::env::var("HOME").unwrap_or_default(), rest)
    } else {
        raw.to_string()
    };
    let p = std::path::Path::new(&expanded);
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    };
    if !full.is_dir() {
        return Err(ProtoError::new(
            "not_found",
            format!("cwd directory not found: {raw}"),
        ));
    }
    Ok(full)
}

/// 把子进程管道完整写入临时文件，不做任何字节截断。
async fn drain_to_file<R: AsyncRead + Unpin>(mut reader: R, path: PathBuf) -> (PathBuf, u64, bool) {
    let mut file = match tokio::fs::File::create(&path).await {
        Ok(f) => f,
        Err(_) => return (path, 0, true),
    };
    let mut total = 0u64;
    let mut failed = false;
    let mut chunk = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                if file.write_all(&chunk[..n]).await.is_err() {
                    failed = true;
                    break;
                }
                total += n as u64;
            }
            Err(_) => {
                failed = true;
                break;
            }
        }
    }
    let _ = file.flush().await;
    (path, total, failed)
}

fn spill_file_name(tag: &str) -> String {
    let seq = EXEC_SPILL_SEQ.fetch_add(1, Ordering::Relaxed);
    format!(
        "exec-{}-{}-{seq}.{tag}",
        crate::util::now_ms(),
        std::process::id()
    )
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
    // timeout_seconds=0（或缺省）表示不设默认超时：命令一直运行到结束、被取消或任务截止时间到达。
    let timeout_secs = params
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .clamp(0, MAX_EXEC_TIMEOUT_SECS);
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
    let plugin_data = app.instance.plugin_data_dir(&worker.feature);
    let tmp_dir = plugin_data.join("tmp");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let _ = std::fs::create_dir_all(plugin_data.join("bin"));
    let _ = std::fs::create_dir_all(plugin_data.join("tools"));
    // CLI 扩展目录自动加入 PATH：插件 bin/、插件 tools/，以及调用方要求的额外目录（如工作区 bin/）。
    let mut path_prepend: Vec<String> = Vec::new();
    if let Some(arr) = params.get("path_prepend").and_then(Value::as_array) {
        for item in arr {
            if let Some(raw) = item.as_str() {
                let raw = raw.trim();
                if !raw.is_empty() && !raw.contains('\0') {
                    path_prepend.push(raw.to_string());
                }
            }
        }
    }
    path_prepend.push(plugin_data.join("bin").to_string_lossy().into_owned());
    path_prepend.push(plugin_data.join("tools").to_string_lossy().into_owned());
    let base_path = std::env::var("PATH").unwrap_or_default();
    let shell_path = format!("{}:{}", path_prepend.join(":"), base_path);
    let stdout_path = tmp_dir.join(spill_file_name("out"));
    let stderr_path = tmp_dir.join(spill_file_name("err"));
    let stdin_data = params
        .get("stdin")
        .and_then(Value::as_str)
        .map(|s| s.as_bytes().to_vec());
    let mut cmd = tokio::process::Command::new(&shell);
    cmd.arg("-c")
        .arg(command)
        .current_dir(&cwd)
        .stdin(if stdin_data.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .env("ACUMEN_ROOT", &root)
        .env("ACUMEN_DATA", root.join("data"))
        .env("ACUMEN_DB", root.join("data/acumen.db"))
        .env("ACUMEN_SEARCH_DB", root.join("data/search.db"))
        .env("ACUMEN_STATE", root.join("state"))
        .env("ACUMEN_PLUGIN_DATA", &plugin_data)
        .env("ACUMEN_FEATURE", &worker.feature)
        .env("ACUMEN_TOOLS_DIR", plugin_data.join("tools"))
        .env("ACUMEN_BIN_DIR", plugin_data.join("bin"))
        .env("PATH", &shell_path)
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
    let stdin_task = match (child.stdin.take(), stdin_data) {
        (Some(mut stdin), Some(data)) => Some(tokio::spawn(async move {
            let _ = stdin.write_all(&data).await;
            let _ = stdin.shutdown().await;
        })),
        _ => None,
    };
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_for_task = stdout_path.clone();
    let stderr_for_task = stderr_path.clone();
    let mut stdout_task = tokio::spawn(async move {
        match stdout {
            Some(stream) => drain_to_file(stream, stdout_for_task.clone()).await,
            None => (stdout_for_task, 0, false),
        }
    });
    let mut stderr_task = tokio::spawn(async move {
        match stderr {
            Some(stream) => drain_to_file(stream, stderr_for_task.clone()).await,
            None => (stderr_for_task, 0, false),
        }
    });
    // 等命令结束：显式超时、用户取消（! / 新消息）或任务截止时间到达都会终止整个进程组。
    let mut timed_out = false;
    let mut cancelled = false;
    let deadline = (timeout_secs > 0).then(|| started + Duration::from_secs(timeout_secs));
    let job_id = grant.job_id.clone();
    let grant_deadline = grant.deadline_at_ms;
    let status = loop {
        tokio::select! {
            res = child.wait() => {
                break match res {
                    Ok(status) => Some(status),
                    Err(error) => {
                        return Err(ProtoError::new(
                            "exec_failed",
                            format!("wait for shell failed: {error}"),
                        ));
                    }
                };
            }
            _ = tokio::time::sleep(Duration::from_millis(80)) => {
                let job_dead = job_id
                    .as_deref()
                    .is_some_and(|id| crate::jobs::job_is_cancelled(app, id));
                let expired = grant_deadline > 0 && crate::util::now_ms() > grant_deadline;
                if job_dead || expired {
                    cancelled = true;
                } else if deadline.is_some_and(|d| std::time::Instant::now() >= d) {
                    timed_out = true;
                }
                if cancelled || timed_out {
                    #[cfg(unix)]
                    if pid > 0 {
                        // 整个进程组一起终止，避免子进程继续占用管道或资源。
                        unsafe {
                            libc::kill(-(pid as i32), libc::SIGKILL);
                        }
                    }
                    let _ = child.kill().await;
                    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                    break None;
                }
            }
        }
    };
    if let Some(task) = stdin_task {
        let _ = tokio::time::timeout(Duration::from_millis(300), task).await;
    }
    let (out_path, out_bytes, out_err) =
        match tokio::time::timeout(Duration::from_millis(1500), &mut stdout_task).await {
            Ok(Ok(v)) => v,
            _ => {
                stdout_task.abort();
                let n = std::fs::metadata(&stdout_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                (stdout_path.clone(), n, true)
            }
        };
    let (err_path, err_bytes, err_err) =
        match tokio::time::timeout(Duration::from_millis(1500), &mut stderr_task).await {
            Ok(Ok(v)) => v,
            _ => {
                stderr_task.abort();
                let n = std::fs::metadata(&stderr_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                (stderr_path.clone(), n, true)
            }
        };
    let base = json!({
        "ok": !timed_out && !cancelled && status.is_some_and(|s| s.success()),
        "exit_code": status.and_then(|s| s.code()),
        "stdout_bytes": out_bytes,
        "stderr_bytes": err_bytes,
        "stdout_read_error": out_err || err_err,
        "truncated": false,
        "timed_out": timed_out,
        "cancelled": cancelled,
        "timeout_seconds": timeout_secs,
        "duration_ms": started.elapsed().as_millis() as u64,
        "cwd": cwd.to_string_lossy(),
        "shell": shell,
        "feature": worker.feature,
        "actor_user_id": grant.actor.user_id,
    });
    let mut inline = base.clone();
    let inline_budget_ok = (out_bytes as usize) + (err_bytes as usize) <= MAX_INLINE_OUTPUT_BYTES;
    if inline_budget_ok {
        let read_lossy = |p: &std::path::Path, n: u64| -> String {
            if n == 0 {
                return String::new();
            }
            std::fs::read(p)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        };
        let stdout_text = read_lossy(&out_path, out_bytes);
        let stderr_text = read_lossy(&err_path, err_bytes);
        inline["stdout"] = json!(stdout_text);
        inline["stderr"] = json!(stderr_text);
        let fits_frame = serde_json::to_vec(&inline)
            .map(|b| b.len() <= MAX_FRAME_SAFE_JSON)
            .unwrap_or(false);
        if fits_frame {
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            return Ok(inline);
        }
    }
    // 输出超过内联预算：完整留在插件数据目录 tmp/ 下，由插件读回后清理；绝不截断。
    let mut spilled = base;
    let rel_of = |p: &std::path::Path| -> Option<String> {
        p.strip_prefix(&plugin_data)
            .ok()
            .map(|r| r.to_string_lossy().replace('\\', "/"))
    };
    if out_bytes > 0
        && let Some(rel) = rel_of(&out_path)
    {
        spilled["stdout_file"] = json!(rel);
    } else {
        let _ = std::fs::remove_file(&out_path);
    }
    if err_bytes > 0
        && let Some(rel) = rel_of(&err_path)
    {
        spilled["stderr_file"] = json!(rel);
    } else {
        let _ = std::fs::remove_file(&err_path);
    }
    spilled["stdout"] = json!("");
    spilled["stderr"] = json!("");
    spilled["spilled"] = json!(true);
    Ok(spilled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cwd_accepts_absolute_and_relative_dirs() {
        let base = std::env::temp_dir().join(format!("acumen-cwd-test-{}", std::process::id()));
        let sub = base.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let root = base.clone();
        assert_eq!(resolve_cwd(&root, "/").unwrap(), PathBuf::from("/"));
        assert_eq!(resolve_cwd(&root, "sub").unwrap(), sub);
        assert_eq!(resolve_cwd(&root, "").unwrap(), root);
        assert!(resolve_cwd(&root, sub.to_str().unwrap()).is_ok());
        if let Ok(home) = std::env::var("HOME")
            && std::path::Path::new(&home).is_dir()
        {
            assert_eq!(
                resolve_cwd(&root, "~").unwrap(),
                std::path::PathBuf::from(home)
            );
        }
        assert!(resolve_cwd(&root, "does-not-exist-xyz").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn drain_to_file_keeps_full_output_without_truncation() {
        let dir = std::env::temp_dir().join(format!("acumen-exec-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("out.bin");
        let data = vec![b'x'; 700_000];
        let (p, n, failed) = drain_to_file(std::io::Cursor::new(data.clone()), path.clone()).await;
        assert_eq!(p, path);
        assert_eq!(n as usize, data.len());
        assert!(!failed);
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(MAX_EXEC_TIMEOUT_SECS, 86_400);
        assert!(MAX_INLINE_OUTPUT_BYTES < MAX_FRAME_SAFE_JSON);
    }
}
