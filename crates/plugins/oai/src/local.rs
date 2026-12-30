//! OAI Agent harness 本地工具（pi 风格、无人工限制）：
//! - 文件工具（read/write/edit/list_dir/glob/grep）可访问本机任意路径：绝对路径、`~` 或相对房间工作区；
//!   大文件按行流式读取，搜索并行执行；
//! - bash / run_terminal 是真实宿主 shell：无沙箱、无默认超时、无命令长度上限（超长脚本自动落盘执行），
//!   输出不截断（单流 >16 MiB 完整落盘并给出路径）；
//! - CLI 扩展目录（插件 bin/、tools/、工作区 bin/）由宿主前置进 PATH。
use acumen_sdk::PluginContext;
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// 单流输出直接回传模型的上限（16 MiB）；超过后完整内容留在磁盘并给出可读路径。
const MAX_SHELL_STREAM_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SHELL_PREVIEW_BYTES: usize = 64 * 1024;
const MAX_SHELL_TIMEOUT_SECS: u64 = 86_400;
/// 命令文本超过该字节数时写入临时脚本文件再执行，绕开 Android ARG_MAX 与协议长度限制。
const INLINE_COMMAND_LIMIT_BYTES: usize = 32_000;
/// 极端输出（glob/grep 等）的安全上限，正常使用不会触达。
const MAX_OUTPUT_CHARS: usize = 64 * 1024 * 1024;
const MAX_GLOB_RESULTS: usize = 50_000;
const MAX_GREP_LIMIT: usize = 100_000;

pub fn definitions(host_shell: bool) -> Value {
    let mut defs = json!([
        {"type": "function", "function": {
            "name": "list_dir",
            "description": "列出目录内容（绝对路径、~ 或相对房间工作区；留空为工作区根目录），包含隐藏文件、目录与符号链接。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "目录路径（绝对路径、~ 或相对工作区），留空为工作区根目录"}}}
        }},
        {"type": "function", "function": {
            "name": "read",
            "description": "读取任意文本文件（绝对路径、~ 或相对房间工作区）：流式读取大文件，offset（起始行，1 开始）与 limit（行数，默认读到底）分段；二进制文件请改用 bash。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "文件路径（绝对路径、~ 或相对工作区）"}, "offset": {"type": "integer", "description": "起始行号（1 开始）"}, "limit": {"type": "integer", "description": "最多读取的行数（省略则读到底）"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "read_file",
            "description": "read 的别名：读取任意文本文件，支持 offset/limit 流式分段，大小不限。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "write",
            "description": "在任意路径创建或覆盖文本文件（绝对路径、~ 或相对房间工作区），父目录自动创建，大小不限。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "文件路径（绝对路径、~ 或相对工作区）"}, "content": {"type": "string", "description": "完整文件内容"}}, "required": ["path", "content"]}
        }},
        {"type": "function", "function": {
            "name": "write_file",
            "description": "write 的别名：创建或整份重写任意路径的文本文件，自动创建目录。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "content": {"type": "string"}}, "required": ["path", "content"]}
        }},
        {"type": "function", "function": {
            "name": "edit",
            "description": "按原文精确替换修改任意文件：edits 数组（old/new 或 oldText/newText，可选 replace_all），每个原文必须唯一且互不重叠；也支持顶层 old/new 或 oldText/newText。原子写回。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "文件路径（绝对路径、~ 或相对工作区）"}, "edits": {"type": "array", "items": {"type": "object", "properties": {"old": {"type": "string"}, "new": {"type": "string"}, "oldText": {"type": "string"}, "newText": {"type": "string"}, "replace_all": {"type": "boolean"}}}}, "old": {"type": "string"}, "new": {"type": "string"}, "oldText": {"type": "string"}, "newText": {"type": "string"}, "replace_all": {"type": "boolean"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "glob",
            "description": "按通配符（支持 *、?、**）在任意目录递归查找文件，返回相对搜索目录的路径；不跟随符号链接，最多 50000 条。",
            "parameters": {"type": "object", "properties": {"pattern": {"type": "string", "description": "通配符，如 **/*.rs"}, "path": {"type": "string", "description": "搜索起点目录（绝对路径、~ 或相对工作区），默认工作区"}}, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "grep",
            "description": "在任意目录或文件里按正则搜索内容（literal/ignore_case/glob/context），多线程并行扫描，返回 路径:行号: 内容；limit 默认 2000、最大 100000。",
            "parameters": {"type": "object", "properties": {"pattern": {"type": "string"}, "path": {"type": "string", "description": "目录或文件路径（绝对路径、~ 或相对工作区），默认工作区"}, "glob": {"type": "string"}, "ignore_case": {"type": "boolean"}, "literal": {"type": "boolean"}, "context": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "db_query",
            "description": "只读查询本机 SQLite 数据库（安全只读连接，不能写入）。action=schema 列出表/视图/索引与建表 SQL；action=query 执行单条 SELECT/WITH/PRAGMA/EXPLAIN，params 数组绑定 ?（null/整数/字符串/布尔），limit 1-100000 默认 100。database=main 查 data/acumen.db（messages 消息表含 platform/login_id/channel_id/group_id/user_id/message_id/text/timestamp/payload；还有 jobs、kv、receipts、daily_stats、message_activity 等），database=search 查全文索引库 docs/msg_fts。复杂脚本或写库请用 bash + sqlite3/python3。",
            "parameters": {"type": "object", "properties": {"action": {"type": "string", "enum": ["schema", "query"]}, "sql": {"type": "string"}, "params": {"type": "array", "items": {}}, "database": {"type": "string", "enum": ["main", "search"]}, "limit": {"type": "integer"}}}
        }}
    ]);
    if host_shell && let Some(arr) = defs.as_array_mut() {
        arr.push(json!({"type": "function", "function": {
                "name": "bash",
                "description": "以真实宿主 shell 执行任意命令或完整脚本（完整能力，不是沙箱，等同你在终端里操作）：无默认超时（运行到结束、被用户取消 ! 或任务 24 小时截止；可用 timeout_seconds 显式限时），command 无长度上限（超长脚本自动落盘再执行）；输出不截断——stdout/stderr 完整回传（单流超过 16 MiB 时完整写入临时文件并给出路径）；默认 cwd 为实例根目录，可传任意绝对/~ 路径或相对实例根目录的目录；默认继承宿主环境变量，PATH 已前置 CLI 扩展目录，并注入 ACUMEN_ROOT、ACUMEN_DATA、ACUMEN_DB、ACUMEN_SEARCH_DB、ACUMEN_STATE、ACUMEN_PLUGIN_DATA、ACUMEN_FEATURE、ACUMEN_WORKSPACE、ACUMEN_TOOLS_DIR、ACUMEN_BIN_DIR；可用 env 追加环境变量、stdin 传入标准输入、shell 指定解释器（默认自动选 bash/sh）。可运行 bash/python3/node/sqlite3/curl/git/ssh 等任意命令与代码、读写本机任意可达文件、安装任意 CLI/软件包。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string", "description": "要执行的 shell 命令或完整脚本（无长度上限）"}, "cwd": {"type": "string", "description": "可选：工作目录（绝对路径、~ 或相对实例根目录，默认实例根目录）"}, "timeout_seconds": {"type": "integer", "minimum": 0, "maximum": 86400, "description": "显式超时秒数（0 或省略 = 不设超时，最长 86400）"}, "stdin": {"type": "string", "description": "可选：作为标准输入传给命令的文本"}, "env": {"type": "object", "additionalProperties": {"type": "string"}, "description": "可选：追加的环境变量表"}, "shell": {"type": "string", "description": "可选：指定 shell/解释器路径（默认自动选择 bash 或 sh）"}}, "required": ["command"]}
            }}));
        arr.push(json!({"type": "function", "function": {
                "name": "run_terminal",
                "description": "bash 的兼容别名：同样是真实宿主 shell（无隔离沙箱），完整参数与 bash 一致。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string"}, "cwd": {"type": "string"}, "timeout_seconds": {"type": "integer", "minimum": 0, "maximum": 86400}, "stdin": {"type": "string"}, "env": {"type": "object", "additionalProperties": {"type": "string"}}, "shell": {"type": "string"}}, "required": ["command"]}
            }}));
    }
    defs
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("\n...（输出超过安全上限，已截断）");
    out
}

pub fn workspace_root(ctx: &PluginContext) -> Result<PathBuf, String> {
    let root = ctx.data_dir().join("workspace");
    std::fs::create_dir_all(&root).map_err(|e| format!("工作区目录建不出来：{e}"))?;
    Ok(root)
}

fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home);
        }
    } else if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

/// 文件工具路径解析（pi 风格）：绝对路径与 `~` 原样使用，相对路径基于房间工作区；
/// 不限制在工作区内，也不拒绝 `..` 或符号链接（完整宿主 shell 本就可达任意路径）。
fn resolve_path(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.len() > 4096 || raw.contains('\0') {
        return Err("路径不合法".into());
    }
    if raw.is_empty() {
        return Ok(root.to_path_buf());
    }
    let expanded = expand_tilde(raw);
    if expanded.is_absolute() {
        Ok(expanded)
    } else {
        Ok(root.join(expanded))
    }
}

async fn db_tool(ctx: &PluginContext, args: &Value) -> Result<String, String> {
    if !ctx.has_permission("db_query") {
        return Err("当前插件没有 db_query 权限".into());
    }
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("query")
        .trim()
        .to_ascii_lowercase();
    let database = args
        .get("database")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("main")
        .to_string();
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(100)
        .clamp(1, MAX_GREP_LIMIT as u64);
    let (sql, bind_params) = match action.as_str() {
        "schema" | "tables" | "structure" => (
            "SELECT type, name, sql FROM sqlite_master WHERE type IN ('table','view','index','trigger') AND name NOT LIKE 'sqlite_%' ORDER BY CASE type WHEN 'table' THEN 0 WHEN 'view' THEN 1 WHEN 'index' THEN 2 ELSE 3 END, name".to_string(),
            json!([]),
        ),
        "query" | "sql" | "" => {
            let sql = args
                .get("sql")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if sql.is_empty() {
                return Err("sql 不能为空（或先用 action=schema 看表结构）".into());
            }
            let params = args.get("params").cloned().unwrap_or_else(|| json!([]));
            (sql.to_string(), params)
        }
        other => {
            return Err(format!(
                "不认识的 db_query action：{other}（支持 schema / query）"
            ));
        }
    };
    let value = ctx
        .call_timeout(
            "db_query",
            json!({
                "sql": sql,
                "params": bind_params,
                "database": database,
                "limit": limit,
            }),
            65_000,
        )
        .await
        .map_err(|e| format!("数据库查询失败：{} {}", e.code, e.message))?;
    let mut text = value.to_string();
    if value.get("truncated").and_then(Value::as_bool) == Some(true) {
        text.push_str(&format!(
            "\n（结果已按 limit={limit} 截断；请加 WHERE/LIMIT 或缩小查询范围）"
        ));
    }
    Ok(text)
}

fn safe_spill_path_for(rel: &str, data_dir: &str) -> Result<PathBuf, String> {
    let rel = rel.trim();
    if rel.is_empty() || Path::new(rel).is_absolute() || rel.split('/').any(|p| p == "..") {
        return Err("临时输出路径不合法".into());
    }
    Ok(Path::new(data_dir).join(rel))
}

fn safe_spill_path(ctx: &PluginContext, rel: &str) -> Result<PathBuf, String> {
    safe_spill_path_for(rel, &ctx.data_dir().to_string_lossy())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn head_tail(bytes: &[u8], limit: usize) -> (String, String) {
    if bytes.len() <= limit {
        return (String::from_utf8_lossy(bytes).into_owned(), String::new());
    }
    let half = limit / 2;
    let head = String::from_utf8_lossy(&bytes[..half]).into_owned();
    let tail_start = bytes.len().saturating_sub(half);
    let tail = String::from_utf8_lossy(&bytes[tail_start..]).into_owned();
    (head, tail)
}

/// 读取一条输出的完整内容：宿主内联部分直接返回；经临时文件的按完整字节读回并清理；
/// 超过 16 MiB 的巨型输出保留文件，回传开头+结尾预览与精确路径（可用 bash/read 继续分段读，绝不丢数据）。
fn read_shell_stream(ctx: &PluginContext, value: &Value, key: &str) -> Result<String, String> {
    let file_key = format!("{key}_file");
    let Some(rel) = value
        .get(&file_key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    else {
        return Ok(value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string());
    };
    let path = safe_spill_path(ctx, rel)?;
    let bytes = std::fs::read(&path).map_err(|e| format!("读取命令输出 {rel} 失败：{e}"))?;
    let total = bytes.len();
    if (total as u64) <= MAX_SHELL_STREAM_BYTES {
        let _ = std::fs::remove_file(&path);
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let (head, tail) = head_tail(&bytes, MAX_SHELL_PREVIEW_BYTES);
    let shown = path.display().to_string();
    Ok(format!(
        "{head}\n…（{key} 共 {total} 字节，中间省略；完整输出已保存到 {shown}，可用 bash 或 read 工具分段读取，例如 sed -n '1,200p' {}）\n{tail}",
        shell_quote(&shown)
    ))
}

fn find_shell() -> String {
    for candidate in [
        "/data/data/com.termux/files/usr/bin/bash",
        "/data/data/com.termux/files/usr/bin/sh",
        "/bin/bash",
        "/bin/sh",
        "/system/bin/sh",
    ] {
        if Path::new(candidate).is_file() {
            return candidate.to_string();
        }
    }
    "sh".to_string()
}

async fn host_shell(ctx: &PluginContext, args: &Value) -> Result<String, String> {
    let raw_cfg = ctx.config();
    if raw_cfg.get("host_shell_enabled").and_then(Value::as_bool) == Some(false) {
        return Err("宿主 shell 已关闭（配置 host_shell_enabled）".into());
    }
    if !ctx.has_permission("exec_command") {
        return Err("当前插件没有 exec_command 权限".into());
    }
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if command.trim().is_empty() {
        return Err("command 不能为空".into());
    }
    // 没有默认超时：0 表示一直运行到结束、被取消（! / 新消息）或 24 小时任务截止。
    let cfg_timeout = raw_cfg
        .get("host_shell_timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(MAX_SHELL_TIMEOUT_SECS);
    let timeout_secs = args
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .map(|v| v.min(MAX_SHELL_TIMEOUT_SECS))
        .unwrap_or(cfg_timeout);
    let workspace = workspace_root(ctx)?;
    let bin_dir = workspace.join("bin");
    let _ = std::fs::create_dir_all(&bin_dir);
    let requested_shell = args
        .get("shell")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    // 超长命令写入临时脚本再执行：绕开 Android ARG_MAX（约 128 KiB）与协议长度限制。
    let mut script_path: Option<PathBuf> = None;
    let mut params = json!({"command": command.clone(), "timeout_seconds": timeout_secs});
    if command.len() > INLINE_COMMAND_LIMIT_BYTES {
        let tmp = ctx.data_dir().join("tmp");
        std::fs::create_dir_all(&tmp).map_err(|e| format!("创建临时目录失败：{e}"))?;
        let seq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = tmp.join(format!("agent-cmd-{seq}-{}.sh", std::process::id()));
        std::fs::write(&path, command.as_bytes())
            .map_err(|e| format!("写临时脚本失败：{e}"))?;
        let interpreter = requested_shell.clone().unwrap_or_else(find_shell);
        params["command"] = json!(format!(
            "{} {}",
            shell_quote(&interpreter),
            shell_quote(&path.to_string_lossy())
        ));
        script_path = Some(path);
    } else if let Some(shell) = &requested_shell {
        params["shell"] = json!(shell);
    }
    if let Some(cwd) = args
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        params["cwd"] = json!(cwd.trim());
    }
    // 注入 harness 环境变量；调用方 env 可覆盖。
    let mut env = serde_json::Map::new();
    env.insert(
        "ACUMEN_WORKSPACE".into(),
        json!(workspace.to_string_lossy()),
    );
    env.insert(
        "ACUMEN_BIN_DIR".into(),
        json!(ctx.data_dir().join("bin").to_string_lossy()),
    );
    env.insert(
        "ACUMEN_TOOLS_DIR".into(),
        json!(ctx.data_dir().join("tools").to_string_lossy()),
    );
    env.insert(
        "ACUMEN_SKILLS_DIR".into(),
        json!(ctx.data_dir().join("skills").to_string_lossy()),
    );
    if let Some(extra) = args.get("env").and_then(Value::as_object) {
        for (k, v) in extra {
            env.insert(k.clone(), v.clone());
        }
    }
    if !env.is_empty() {
        params["env"] = Value::Object(env);
    }
    if let Some(stdin) = args.get("stdin").and_then(Value::as_str) {
        params["stdin"] = json!(stdin);
    }
    params["path_prepend"] = json!([
        workspace.join("bin").to_string_lossy(),
        workspace.join(".oai/bin").to_string_lossy()
    ]);
    let call_budget_ms = if timeout_secs == 0 {
        86_405_000
    } else {
        timeout_secs * 1000 + 6_000
    };
    let result = ctx
        .call_timeout("exec_command", params, call_budget_ms)
        .await;
    if let Some(path) = script_path {
        let _ = std::fs::remove_file(path);
    }
    let value = result.map_err(|e| format!("执行命令失败：{} {}", e.code, e.message))?;
    let timed_out = value
        .get("timed_out")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let cancelled = value
        .get("cancelled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let exit_code = value
        .get("exit_code")
        .and_then(Value::as_i64)
        .map(|n| n.to_string())
        .unwrap_or_else(|| "null".into());
    let stdout = read_shell_stream(ctx, &value, "stdout")?;
    let stderr = read_shell_stream(ctx, &value, "stderr")?;
    let duration = value
        .get("duration_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cwd = value.get("cwd").and_then(Value::as_str).unwrap_or("");
    let shell = value.get("shell").and_then(Value::as_str).unwrap_or("");
    let mut out = String::new();
    if cancelled {
        out.push_str("命令已取消（收到中断信号或任务截止），已终止整个进程组\n");
    } else if timed_out {
        out.push_str(&format!("命令超过 {timeout_secs} 秒，已终止\n"));
    }
    out.push_str(&format!("退出码 {exit_code}\n"));
    if !stdout.trim().is_empty() {
        out.push_str(stdout.trim_end());
        out.push('\n');
    }
    if !stderr.trim().is_empty() {
        out.push_str("[stderr]\n");
        out.push_str(stderr.trim_end());
        out.push('\n');
    }
    out.push_str(&format!(
        "[耗时 {duration}ms · 工作目录 {cwd}{}{}]",
        if shell.is_empty() {
            String::new()
        } else {
            format!(" · {shell}")
        },
        if timeout_secs == 0 {
            " · 无超时".to_string()
        } else {
            format!(" · 超时 {timeout_secs}s")
        }
    ));
    Ok(out)
}

fn list(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let dir = resolve_path(root, raw)?;
    let meta = std::fs::metadata(&dir).map_err(|e| format!("目录不存在：{e}"))?;
    if !meta.is_dir() {
        return Err("这不是目录".into());
    }
    let mut rows: Vec<(bool, String, String)> = Vec::new();
    let mut total = 0usize;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            total += 1;
            if rows.len() >= MAX_GLOB_RESULTS {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                let target = std::fs::read_link(entry.path())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                rows.push((true, name, format!("符号链接 -> {target}")));
            } else if kind.is_dir() {
                rows.push((false, name, String::new()));
            } else {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                rows.push((true, name, format!("{size} 字节")));
            }
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if rows.is_empty() {
        return Ok(format!(
            "目录 {} 是空的",
            if raw.trim().is_empty() {
                ".".to_string()
            } else {
                raw.trim().to_string()
            }
        ));
    }
    let mut out = format!(
        "目录 {}（{} 项{}）：\n",
        if raw.trim().is_empty() {
            ".".to_string()
        } else {
            raw.trim().to_string()
        },
        total,
        if total > rows.len() {
            format!("，显示前 {} 项", rows.len())
        } else {
            String::new()
        }
    );
    for (is_file, name, extra) in rows {
        if is_file {
            if extra.is_empty() {
                out.push_str(&format!("- {name}\n"));
            } else {
                out.push_str(&format!("- {name} （{extra}）\n"));
            }
        } else {
            out.push_str(&format!("- {name}/\n"));
        }
    }
    Ok(clip(&out, MAX_OUTPUT_CHARS))
}

/// 流式按行读取任意文本文件：不整份载入内存，offset/limit 可精准定位大文件。
fn read(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("path 不能为空".into());
    }
    let path = resolve_path(root, raw)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() {
        return Err("这不是普通文件".into());
    }
    let offset = args
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1);
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .filter(|n| *n > 0);
    let mut file = std::fs::File::open(&path).map_err(|e| format!("读文件失败：{e}"))?;
    let mut head = [0u8; 8192];
    let n = file.read(&mut head).unwrap_or(0);
    if head[..n].contains(&0) {
        return Err("这是二进制文件，请改用 bash 工具（file/xxd/strings 等）处理".into());
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("定位文件失败：{e}"))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut line_no: u64 = 1;
    while line_no < offset {
        buf.clear();
        let got = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("读文件失败：{e}"))?;
        if got == 0 {
            return Ok(format!(
                "文件 {} 共 {} 行，没有第 {offset} 行起的内容",
                raw.trim(),
                line_no - 1
            ));
        }
        line_no += 1;
    }
    let mut lines: Vec<String> = Vec::new();
    let mut reached_eof = false;
    loop {
        if let Some(max) = limit
            && lines.len() as u64 >= max
        {
            break;
        }
        buf.clear();
        let got = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("读文件失败：{e}"))?;
        if got == 0 {
            reached_eof = true;
            break;
        }
        let text = String::from_utf8_lossy(&buf);
        let line = text.strip_suffix('\n').unwrap_or(&text);
        let line = line.strip_suffix('\r').unwrap_or(line);
        lines.push(line.to_string());
    }
    if limit.is_some() && !reached_eof {
        buf.clear();
        reached_eof = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("读文件失败：{e}"))?
            == 0;
    }
    let shown = lines.len() as u64;
    let header = if reached_eof && offset == 1 && limit.is_none() {
        format!("文件 {}（共 {} 行）：\n", raw.trim(), shown)
    } else if reached_eof {
        format!(
            "文件 {}（第 {offset} 行起，显示 {shown} 行，已到文件末尾）：\n",
            raw.trim()
        )
    } else {
        format!(
            "文件 {}（第 {offset} 行起，显示 {shown} 行，后面还有内容，可加 offset={} 继续读）：\n",
            raw.trim(),
            offset + shown
        )
    };
    let mut out = String::with_capacity(header.len() + 1024);
    out.push_str(&header);
    out.push_str(&lines.join("\n"));
    Ok(out)
}

fn write(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let content = args.get("content").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("要写入的文件路径不能为空".into());
    }
    let path = resolve_path(root, raw)?;
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        return Err("目标是一个目录".into());
    }
    let existed = std::fs::metadata(&path).is_ok();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("写文件失败：{e}"))?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(format!(
        "已写入 {}（{} 字节{}）",
        raw.trim(),
        content.len(),
        if existed { "，覆盖已有文件" } else { "，新建文件" }
    ))
}

fn edit_file(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("path 不能为空".into());
    }
    let path = resolve_path(root, raw)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() {
        return Err("这不是普通文件".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("文件不是 UTF-8 文本：{e}"))?;
    let read_edit = |e: &Value| -> (String, String, bool) {
        let old = e
            .get("old")
            .or_else(|| e.get("oldText"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let new = e
            .get("new")
            .or_else(|| e.get("newText"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let all = e
            .get("replace_all")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        (old, new, all)
    };
    let mut edits: Vec<(String, String, bool)> = Vec::new();
    if let Some(arr) = args.get("edits").and_then(Value::as_array) {
        for e in arr {
            let (old, new, all) = read_edit(e);
            if old.is_empty() {
                return Err("edits 里的 old/oldText 不能为空".into());
            }
            edits.push((old, new, all));
        }
    } else if args.get("old").is_some() || args.get("oldText").is_some() {
        let (old, new, all) = read_edit(args);
        if old.is_empty() {
            return Err("old/oldText 不能为空".into());
        }
        edits.push((old, new, all));
    }
    if edits.is_empty() {
        return Err("没有要替换的内容（edits 或 old/new、oldText/newText）".into());
    }
    // 同一批 edits 都对着原文件匹配，区间不能重叠。
    let mut ranges: Vec<(usize, usize, String)> = Vec::new();
    for (old, new, all) in edits {
        // 精确匹配优先；换行风格不同（CRLF/LF）时自动兼容另一种写法。
        let mut needle = old.clone();
        let mut positions: Vec<usize> = text.match_indices(&needle).map(|(i, _)| i).collect();
        if positions.is_empty() {
            let alt = if old.contains("\r\n") {
                old.replace("\r\n", "\n")
            } else if old.contains('\n') {
                old.replace('\n', "\r\n")
            } else {
                old.clone()
            };
            if alt != old {
                needle = alt;
                positions = text.match_indices(&needle).map(|(i, _)| i).collect();
            }
        }
        if positions.is_empty() {
            return Err(format!(
                "找不到要替换的原文（前 60 字）：{}",
                old.chars().take(60).collect::<String>()
            ));
        }
        if positions.len() > 1 && !all {
            return Err(format!(
                "原文出现 {} 次，需要唯一匹配（或加 replace_all=true）：{}",
                positions.len(),
                old.chars().take(60).collect::<String>()
            ));
        }
        let picked: Vec<usize> = if all { positions } else { vec![positions[0]] };
        for pos in picked {
            let end = pos + needle.len();
            if ranges.iter().any(|(a, b, _)| pos < *b && *a < end) {
                return Err("edits 之间有重叠，请合并成一处".into());
            }
            ranges.push((pos, end, new.clone()));
        }
    }
    ranges.sort_by_key(|(a, _, _)| *a);
    let mut out = String::with_capacity(text.len() + 64);
    let mut cursor = 0usize;
    for (a, b, new) in &ranges {
        out.push_str(&text[cursor..*a]);
        out.push_str(new);
        cursor = *b;
    }
    out.push_str(&text[cursor..]);
    // 原子写回：写临时文件后重命名（符号链接先解析到目标文件）。
    let target = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let dir = target.parent().unwrap_or(root);
    let seq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!(
        ".{}.oai-edit-{seq}-{}.tmp",
        target
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into()),
        std::process::id()
    ));
    let write_result = std::fs::write(&tmp, out.as_bytes())
        .and_then(|_| std::fs::set_permissions(&tmp, meta.permissions()))
        .and_then(|_| std::fs::rename(&tmp, &target));
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(&target, out.as_bytes()).map_err(|e| format!("写文件失败：{e}"))?;
        let _ = error;
    }
    Ok(format!(
        "已修改 {}：{} 处替换，{} 字节",
        raw.trim(),
        ranges.len(),
        out.len()
    ))
}

fn glob_match(pattern: &str, text: &str) -> bool {
    fn rec(p: &[u8], t: &[u8]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        if p.len() >= 2 && p[0] == b'*' && p[1] == b'*' {
            let rest = if p.len() >= 3 && p[2] == b'/' {
                &p[3..]
            } else {
                &p[2..]
            };
            if rec(rest, t) {
                return true;
            }
            for i in 0..t.len() {
                if rec(rest, &t[i + 1..]) {
                    return true;
                }
            }
            return false;
        }
        match p[0] {
            b'*' => {
                if rec(&p[1..], t) {
                    return true;
                }
                for i in 0..t.len() {
                    if t[i] == b'/' {
                        break;
                    }
                    if rec(&p[1..], &t[i + 1..]) {
                        return true;
                    }
                }
                false
            }
            b'?' => !t.is_empty() && t[0] != b'/' && rec(&p[1..], &t[1..]),
            c => !t.is_empty() && t[0] == c && rec(&p[1..], &t[1..]),
        }
    }
    rec(pattern.as_bytes(), text.as_bytes())
}

/// 迭代式递归遍历（无深度上限、不跳过隐藏文件/target/node_modules、不跟随符号链接）。
fn collect_files(base: &Path, out: &mut Vec<(String, PathBuf)>, cap: usize) {
    let mut stack: Vec<(PathBuf, String)> = vec![(base.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        if out.len() >= cap {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut items: Vec<_> = entries.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        let mut dirs: Vec<(PathBuf, String)> = Vec::new();
        for entry in items {
            if out.len() >= cap {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if kind.is_dir() {
                dirs.push((entry.path(), rel));
            } else if kind.is_file() {
                out.push((rel, entry.path()));
            }
        }
        for item in dirs.into_iter().rev() {
            stack.push(item);
        }
    }
}

fn glob_files(root: &Path, args: &Value) -> Result<String, String> {
    let pattern = args
        .get("pattern")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if pattern.is_empty() {
        return Err("pattern 不能为空".into());
    }
    let base_raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let base = resolve_path(root, base_raw)?;
    let meta = std::fs::metadata(&base).map_err(|e| format!("目录不存在：{e}"))?;
    if !meta.is_dir() {
        return Err("path 不是目录".into());
    }
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    collect_files(&base, &mut files, 200_000);
    let mine = pattern.trim_start_matches("**/");
    let mut matched: Vec<String> = files
        .into_iter()
        .filter(|(rel, _)| glob_match(pattern, rel) || glob_match(&format!("**/{mine}"), rel))
        .map(|(rel, _)| rel)
        .collect();
    matched.sort();
    matched.dedup();
    let total = matched.len();
    matched.truncate(MAX_GLOB_RESULTS);
    if matched.is_empty() {
        return Ok(format!("没有匹配 {pattern} 的文件"));
    }
    let mut out = format!("匹配 {} 个文件（显示 {} 个）：\n", total, matched.len());
    for f in matched {
        out.push_str(&f);
        out.push('\n');
    }
    Ok(clip(&out, MAX_OUTPUT_CHARS))
}

fn grep_file(
    rel: &str,
    path: &Path,
    re: &regex::Regex,
    literal_finder: Option<&memchr::memmem::Finder>,
    context: usize,
    limit: usize,
    out: &mut Vec<String>,
) -> (usize, bool) {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(_) => return (0, false),
    };
    if bytes[..bytes.len().min(4096)].contains(&0) {
        return (0, false);
    }
    // 字面量快路径：整个文件一次 SIMD 扫描，未命中时直接跳过 UTF-8 解码与切行。
    if let Some(finder) = literal_finder
        && finder.find(&bytes).is_none()
    {
        return (0, false);
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let mut matched = 0usize;
    let mut printed_until = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        if matched >= limit || out.len() >= limit.saturating_mul(4).max(10_000) {
            break;
        }
        let hit = match literal_finder {
            Some(finder) => finder.find(line.as_bytes()).is_some(),
            None => re.is_match(line),
        };
        if !hit {
            continue;
        }
        matched += 1;
        let from = idx.saturating_sub(context).max(printed_until);
        let to = (idx + context + 1).min(lines.len());
        for (j, l) in lines.iter().enumerate().take(to).skip(from) {
            let mark = if j == idx { ':' } else { '-' };
            out.push(format!("{rel}:{}{mark} {l}", j + 1));
        }
        printed_until = to;
    }
    (matched, matched > 0)
}

fn grep_files(root: &Path, args: &Value) -> Result<String, String> {
    let pattern_raw = args.get("pattern").and_then(Value::as_str).unwrap_or("");
    if pattern_raw.is_empty() {
        return Err("pattern 不能为空".into());
    }
    let literal = args
        .get("literal")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let ignore_case = args
        .get("ignore_case")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pat = if literal {
        regex::escape(pattern_raw)
    } else {
        pattern_raw.to_string()
    };
    let re = RegexBuilder::new(&pat)
        .case_insensitive(ignore_case)
        .size_limit(256 * 1024)
        .build()
        .map_err(|e| format!("正则不合法：{e}"))?;
    // 区分大小写的字面量搜索走 SIMD memmem 快路径（比正则引擎快数倍）。
    let literal_needle = (literal && !ignore_case).then(|| pattern_raw.as_bytes().to_vec());
    let path_arg = args.get("path").and_then(Value::as_str).unwrap_or("");
    let base = resolve_path(root, path_arg)?;
    let meta = std::fs::metadata(&base).map_err(|e| format!("路径不存在：{e}"))?;
    let glob_pat = args
        .get("glob")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let context = args
        .get("context")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(50) as usize;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(2000)
        .clamp(1, MAX_GREP_LIMIT as u64) as usize;
    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    if meta.is_dir() {
        collect_files(&base, &mut targets, 200_000);
        targets.sort_by(|a, b| a.0.cmp(&b.0));
    } else if meta.is_file() {
        let rel = base
            .strip_prefix(root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| path_arg.trim().to_string());
        targets.push((rel, base.clone()));
    }
    if let Some(g) = glob_pat {
        targets.retain(|(rel, _)| {
            glob_match(g, rel) || glob_match(g, rel.rsplit('/').next().unwrap_or(rel))
        });
    }
    if targets.is_empty() {
        return Ok(format!("没有找到匹配：{pattern_raw}"));
    }
    // 并行扫描（按文件数切块），合并时保持路径顺序确定。
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16)
        .min(targets.len());
    let chunk_size = targets.len().div_ceil(threads).max(1);
    let chunks: Vec<Vec<(String, PathBuf)>> = targets
        .chunks(chunk_size)
        .map(|c| c.to_vec())
        .collect();
    struct ChunkOut {
        lines: Vec<String>,
        matched: usize,
        files_hit: usize,
    }
    let results: Vec<ChunkOut> = std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .into_iter()
            .map(|chunk| {
                let re = &re;
                let finder = literal_needle
                    .as_deref()
                    .map(memchr::memmem::Finder::new);
                scope.spawn(move || {
                    let mut out = ChunkOut {
                        lines: Vec::new(),
                        matched: 0,
                        files_hit: 0,
                    };
                    for (rel, path) in &chunk {
                        if out.matched >= limit {
                            break;
                        }
                        let (m, hit) = grep_file(
                            rel,
                            path,
                            re,
                            finder.as_ref(),
                            context,
                            limit - out.matched,
                            &mut out.lines,
                        );
                        if hit {
                            out.files_hit += 1;
                            out.matched += m;
                        }
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect()
    });
    let mut matched = 0usize;
    let mut files_hit = 0usize;
    let mut out: Vec<String> = Vec::new();
    for r in results {
        matched += r.matched;
        files_hit += r.files_hit;
        for line in r.lines {
            if out.len() >= limit.saturating_mul(4).max(10_000) {
                break;
            }
            out.push(line);
        }
    }
    if matched == 0 {
        return Ok(format!("没有找到匹配：{pattern_raw}"));
    }
    let mut report = format!(
        "共匹配 {} 处，{} 个文件{}：\n",
        matched,
        files_hit,
        if matched >= limit { "（已达上限）" } else { "" }
    );
    report.push_str(&out.join("\n"));
    Ok(clip(&report, MAX_OUTPUT_CHARS))
}

/// harness 本地工具（文件 + shell + 只读数据库）名称集合，供各 Agent 循环统一分派。
pub fn is_local_tool(name: &str) -> bool {
    matches!(
        name,
        "list_dir"
            | "ls"
            | "read_file"
            | "read"
            | "write_file"
            | "write"
            | "edit"
            | "glob"
            | "find"
            | "grep"
            | "run_terminal"
            | "bash"
            | "shell"
            | "db_query"
            | "database"
            | "sql_query"
    )
}

pub fn workspace_path(ctx: &PluginContext, raw: &str) -> Result<PathBuf, String> {
    let root = workspace_root(ctx)?;
    let path = resolve_path(&root, raw)?;
    let meta = std::fs::metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() {
        return Err("不是普通文件".into());
    }
    Ok(path)
}

pub async fn execute(ctx: &PluginContext, name: &str, args: &Value) -> Result<String, String> {
    let root = workspace_root(ctx)?;
    match name {
        "list_dir" | "ls" => list(&root, args),
        "read_file" | "read" => read(&root, args),
        "write_file" | "write" => write(&root, args),
        "edit" => edit_file(&root, args),
        "glob" | "find" => glob_files(&root, args),
        "grep" => grep_files(&root, args),
        "run_terminal" | "bash" | "shell" => host_shell(ctx, args).await,
        "db_query" | "database" | "sql_query" => db_tool(ctx, args).await,
        other => Err(format!("未知工具：{other}")),
    }
}

#[cfg(test)]
mod bench_tests {
    use super::*;
    use serde_json::json;
    use std::time::Instant;

    fn bench_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("acumen-bench-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    #[ignore]
    fn bench_local_read_and_grep() {
        let root = bench_dir("read-grep");
        // 30 MB 文本：300k 行
        let mut big = String::with_capacity(30 * 1024 * 1024);
        for i in 0..300_000 {
            big.push_str(&format!("{i:06} {}\n", "x".repeat(90)));
        }
        std::fs::write(root.join("big.txt"), &big).unwrap();
        let started = Instant::now();
        let out = read(&root, &json!({"path": "big.txt", "offset": 1, "limit": 100})).unwrap();
        println!("BENCH read_100_of_30MB={:.3}ms bytes={}", started.elapsed().as_secs_f64() * 1000.0, out.len());

        std::fs::write(root.join("big.txt"), "").unwrap();
        // grep: 800 个 40KB 文件
        for i in 0..800 {
            let mut text = String::with_capacity(40 * 1024);
            for j in 0..400 {
                if i == 777 && j == 200 {
                    text.push_str("needle_777 the special line for benchmark\n");
                } else {
                    text.push_str("ordinary log line with some text payload 0123456789 abcdefghijklmnopqrstuvwxyz\n");
                }
            }
            std::fs::write(root.join(format!("f{i:04}.txt")), text).unwrap();
        }
        let started = Instant::now();
        let out = grep_files(&root, &json!({"pattern": "needle_777", "literal": true})).unwrap();
        println!("BENCH grep_800x40KB={:.3}ms hit={}", started.elapsed().as_secs_f64() * 1000.0, out.lines().count());
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool<'a>(defs: &'a Value, name: &str) -> &'a Value {
        defs.as_array()
            .unwrap()
            .iter()
            .find(|d| d.pointer("/function/name").and_then(Value::as_str) == Some(name))
            .unwrap()
    }

    #[test]
    fn full_shell_tool_advertises_unbounded_capabilities() {
        let defs = definitions(true);
        let bash = tool(&defs, "bash");
        let params = bash.pointer("/function/parameters/properties").unwrap();
        assert_eq!(
            params
                .pointer("/timeout_seconds/minimum")
                .and_then(Value::as_u64),
            Some(0)
        );
        assert_eq!(
            params
                .pointer("/timeout_seconds/maximum")
                .and_then(Value::as_u64),
            Some(86_400)
        );
        for key in ["cwd", "stdin", "env", "shell", "command"] {
            assert!(params.get(key).is_some(), "missing bash param {key}");
        }
        let desc = bash
            .pointer("/function/description")
            .and_then(Value::as_str)
            .unwrap();
        assert!(desc.contains("不截断"));
        assert!(desc.contains("无默认超时"));
        assert!(!desc.contains("128000"));
        let read_tool = tool(&defs, "read");
        let rdesc = read_tool
            .pointer("/function/description")
            .and_then(Value::as_str)
            .unwrap();
        assert!(rdesc.contains("绝对路径"));
        let term = tool(&defs, "run_terminal");
        assert!(
            term.pointer("/function/description")
                .and_then(Value::as_str)
                .unwrap()
                .contains("bash")
        );
        let no_shell = definitions(false);
        assert!(
            no_shell
                .as_array()
                .unwrap()
                .iter()
                .all(|d| {
                    let n = d.pointer("/function/name").and_then(Value::as_str);
                    n != Some("bash") && n != Some("run_terminal")
                })
        );
    }

    #[test]
    fn spill_paths_stay_inside_plugin_data() {
        let rel = safe_spill_path_for("../secret", "/data/x");
        assert!(rel.is_err());
        let rel = safe_spill_path_for("/etc/passwd", "/data/x");
        assert!(rel.is_err());
        let rel = safe_spill_path_for("tmp/exec-1.out", "/data/x").unwrap();
        assert_eq!(rel, PathBuf::from("/data/x/tmp/exec-1.out"));
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn file_tools_accept_absolute_paths_and_symlinks() {
        let root = std::env::temp_dir().join(format!("acumen-local-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ws = root.join("ws");
        let outside = root.join("outside");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let abs_file = outside.join("abs.txt");
        let rel = write(&ws, &json!({"path": abs_file.to_string_lossy(), "content": "hello absolute\n"})).unwrap();
        assert!(rel.contains("新建文件"));
        let got = read(&ws, &json!({"path": abs_file.to_string_lossy()})).unwrap();
        assert!(got.contains("hello absolute"));
        // 相对路径仍基于工作区
        write(&ws, &json!({"path": "sub/rel.txt", "content": "line1\nline2\nline3\n"})).unwrap();
        let got = read(&ws, &json!({"path": "sub/rel.txt", "offset": 2, "limit": 1})).unwrap();
        assert!(got.contains("line2") && !got.contains("line1") && !got.contains("line3"));
        // pi 风格 oldText/newText
        let edited = edit_file(&ws, &json!({"path": "sub/rel.txt", "oldText": "line2", "newText": "LINE-TWO"})).unwrap();
        assert!(edited.contains("1 处替换"));
        let got = read(&ws, &json!({"path": "sub/rel.txt"})).unwrap();
        assert!(got.contains("LINE-TWO"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link = ws.join("link.txt");
            symlink(&abs_file, &link).unwrap();
            let got = read(&ws, &json!({"path": "link.txt"})).unwrap();
            assert!(got.contains("hello absolute"));
            // 通过符号链接编辑会写回真实目标而不是替换链接本身
            edit_file(&ws, &json!({"path": "link.txt", "old": "absolute", "new": "symlinked"})).unwrap();
            assert!(std::fs::read_to_string(&abs_file).unwrap().contains("hello symlinked"));
            assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn grep_and_glob_cover_hidden_and_large_dirs() {
        let root = std::env::temp_dir().join(format!("acumen-grep-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join(".hidden/a.txt"), "needle\n").unwrap();
        std::fs::write(root.join("b.txt"), "nothing\n").unwrap();
        let out = grep_files(&root, &json!({"pattern": "needle", "literal": true})).unwrap();
        assert!(out.contains(".hidden/a.txt:1: needle"), "{out}");
        let listed = glob_files(&root, &json!({"pattern": "**/*.txt"})).unwrap();
        assert!(listed.contains(".hidden/a.txt"), "{listed}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
