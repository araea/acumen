//! 智能体房间的文件工具：工作区文件工具限制在 data/oai/workspace（相对路径，拒绝 .. 与符号链接）；
//! 宿主 shell（bash）与任务循环不做长度截断，工具结果完整回传，超大输出经临时文件通道保全。
use acumen_sdk::PluginContext;
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_READ_BYTES: u64 = 64 * 1024 * 1024;
const MAX_WRITE_BYTES: usize = 16 * 1024 * 1024;
/// 单次工具结果的安全上限（16M 字符）；正常长输出不会触达，触达时提示改用 bash 分段读。
const MAX_OUTPUT_CHARS: usize = 16 * 1024 * 1024;
/// bash 单流输出直接回传模型的上限（16 MiB）；超过后完整内容留在磁盘并给出可读路径。
const MAX_SHELL_STREAM_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SHELL_PREVIEW_BYTES: usize = 64 * 1024;
const MAX_SHELL_TIMEOUT_SECS: u64 = 86_400;
const MAX_COMMAND_CHARS: usize = 128_000;

pub fn definitions(terminal: bool, host_shell: bool) -> Value {
    let mut defs = json!([
        {"type": "function", "function": {
            "name": "list_dir",
            "description": "列出房间工作区目录里的文件与子目录。路径留空表示工作区根目录。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "工作区内的相对目录路径，留空为根目录"}}}
        }},
        {"type": "function", "function": {
            "name": "read_file",
            "description": "读取房间工作区里的文本文件（最大 64 MB）。大文件可用 offset（起始行，1 开始）和 limit（行数，最多 20000）分段读。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "write_file",
            "description": "在工作区里创建或覆盖一个文本文件（最多 16 MB）；目录会自动创建。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "content": {"type": "string"}}, "required": ["path", "content"]}
        }},
        {"type": "function", "function": {
            "name": "write",
            "description": "write_file 的别名：新建或整份重写工作区里的文本文件。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "content": {"type": "string"}}, "required": ["path", "content"]}
        }},
        {"type": "function", "function": {
            "name": "read",
            "description": "read_file 的别名：读取工作区文本文件，可按 offset/limit 分段读取并带行号。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "edit",
            "description": "按原文替换修改工作区文件：edits 数组里的 old 都对着原文件匹配且要求唯一；也支持 old/new/replace_all。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "edits": {"type": "array", "items": {"type": "object", "properties": {"old": {"type": "string"}, "new": {"type": "string"}}, "required": ["old", "new"]}}, "old": {"type": "string"}, "new": {"type": "string"}, "replace_all": {"type": "boolean"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "glob",
            "description": "按通配符在工作区找文件（支持 **），返回相对路径，最多 10000 条。",
            "parameters": {"type": "object", "properties": {"pattern": {"type": "string"}, "path": {"type": "string"}}, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "grep",
            "description": "在工作区目录或文件里按正则搜索内容（可 literal/ignore_case/glob/context），返回 路径:行号: 内容，最多 10000 处。",
            "parameters": {"type": "object", "properties": {"pattern": {"type": "string"}, "path": {"type": "string"}, "glob": {"type": "string"}, "ignore_case": {"type": "boolean"}, "literal": {"type": "boolean"}, "context": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "db_query",
            "description": "只读查询本机 SQLite 数据库（安全只读连接，不能写入）。action=schema 列出表/视图/索引与建表 SQL；action=query 执行单条 SELECT/WITH/PRAGMA/EXPLAIN，params 数组绑定 ?（支持 null/整数/字符串/布尔），limit 1-500 默认 100。database=main 查 data/acumen.db（messages 消息表含 platform/login_id/channel_id/group_id/user_id/message_id/text/timestamp/payload；还有 jobs、kv、receipts、daily_stats、message_activity 等），database=search 查全文索引库 docs/msg_fts。例：SELECT group_id, COUNT(*) n FROM messages WHERE timestamp >= ? GROUP BY group_id ORDER BY n DESC LIMIT 20。要看表结构先 action=schema；复杂脚本/写文件用 bash。",
            "parameters": {"type": "object", "properties": {"action": {"type": "string", "enum": ["schema", "query"]}, "sql": {"type": "string"}, "params": {"type": "array", "items": {}}, "database": {"type": "string", "enum": ["main", "search"]}, "limit": {"type": "integer"}}}
        }}
    ]);
    if host_shell && let Some(arr) = defs.as_array_mut() {
        arr.push(json!({"type": "function", "function": {
                "name": "bash",
                "description": "以真实宿主 shell 执行任意命令（完整能力，不是沙箱，等同你在终端里操作）：输出不截断——stdout/stderr 完整回传（单流超过 16 MiB 时完整写入临时文件并给出文件路径，可用 sed/head/tail/python 分段读）；默认 cwd 为实例根目录，可传任意绝对路径或相对路径目录；默认继承宿主环境变量，并注入 ACUMEN_ROOT、ACUMEN_DATA、ACUMEN_DB、ACUMEN_SEARCH_DB、ACUMEN_STATE、ACUMEN_PLUGIN_DATA、ACUMEN_FEATURE；可用 env 追加环境变量、stdin 传入标准输入、shell 指定解释器（默认自动选 bash/sh）；timeout_seconds 1-86400 默认 30。可运行 sqlite3/python3/node/curl/git/grep/awk/sed/bash 等任意命令与脚本、读写本机任意可达文件、截屏/转码/备份/部署。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string", "description": "要执行的 shell 命令或完整脚本（≤128000 字）"}, "cwd": {"type": "string", "description": "可选：工作目录（绝对路径或相对实例根目录，默认实例根目录）"}, "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 86400, "description": "命令超时秒数（1-86400，默认 30）"}, "stdin": {"type": "string", "description": "可选：作为标准输入传给命令的文本"}, "env": {"type": "object", "additionalProperties": {"type": "string"}, "description": "可选：追加的环境变量表"}, "shell": {"type": "string", "description": "可选：指定 shell/解释器路径（默认自动选择 bash 或 sh）"}}, "required": ["command"]}
            }}));
    }
    if terminal && let Some(arr) = defs.as_array_mut() {
        arr.push(json!({"type": "function", "function": {
                "name": "run_terminal",
                "description": "在隔离沙箱里运行一条 shell 命令：只读系统工具（sh/toybox），可读写工作区 /work 与私有 /tmp，看不到宿主家目录、配置与数据库。要访问本机数据库或实例文件请改用 bash。timeout_seconds 1-86400（默认配置值）。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string", "description": "要执行的 shell 命令（≤128000 字）"}, "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 86400}}, "required": ["command"]}
            }}));
    }
    defs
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
        .clamp(1, 500);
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
            25_000,
        )
        .await
        .map_err(|e| format!("数据库查询失败：{} {}", e.code, e.message))?;
    let out = value.to_string();
    let mut text = out;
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

/// 读取一条输出的完整内容：宿主内联部分直接返回；经临时文件的按完整字节读回并清理；
/// 超过 16 MiB 的巨型输出保留文件，回传开头预览与精确路径（可用 bash 继续分段读，绝不丢数据）。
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
    let preview =
        String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_SHELL_PREVIEW_BYTES)]).into_owned();
    let shown = path.display().to_string();
    Ok(format!(
        "{preview}\n…（{key} 共 {total} 字节，完整输出已保存到 {shown}，可用 bash 分段读取，例如 sed -n '1,200p' {}）",
        shell_quote(&shown)
    ))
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
        .trim()
        .to_string();
    if command.is_empty() {
        return Err("command 不能为空".into());
    }
    if command.chars().count() > MAX_COMMAND_CHARS {
        return Err(format!("command 超过 {MAX_COMMAND_CHARS} 字"));
    }
    let cfg_timeout = raw_cfg
        .get("host_shell_timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .clamp(3, MAX_SHELL_TIMEOUT_SECS);
    let timeout_secs = args
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(1, MAX_SHELL_TIMEOUT_SECS))
        .unwrap_or(cfg_timeout);
    let mut params = json!({"command": command, "timeout_seconds": timeout_secs});
    if let Some(cwd) = args
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        params["cwd"] = json!(cwd.trim());
    }
    if let Some(env) = args.get("env").and_then(Value::as_object) {
        params["env"] = Value::Object(env.clone());
    }
    if let Some(stdin) = args.get("stdin").and_then(Value::as_str) {
        params["stdin"] = json!(stdin);
    }
    if let Some(shell) = args
        .get("shell")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        params["shell"] = json!(shell);
    }
    let value = ctx
        .call_timeout("exec_command", params, timeout_secs * 1000 + 6_000)
        .await
        .map_err(|e| format!("执行命令失败：{} {}", e.code, e.message))?;
    let timed_out = value
        .get("timed_out")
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
    if timed_out {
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
        "[耗时 {duration}ms · 工作目录 {cwd}{}]",
        if shell.is_empty() {
            String::new()
        } else {
            format!(" · {shell}")
        }
    ));
    Ok(out)
}

fn workspace_root(ctx: &PluginContext) -> Result<PathBuf, String> {
    let root = ctx.data_dir().join("workspace");
    std::fs::create_dir_all(&root).map_err(|e| format!("工作区目录建不出来：{e}"))?;
    std::fs::canonicalize(&root).map_err(|e| format!("工作区目录不可用：{e}"))
}

fn resolve_inside(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.len() > 240 || raw.contains('\0') {
        return Err("路径不合法".into());
    }
    if raw.is_empty() {
        return Ok(root.to_path_buf());
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err("只能使用工作区内的相对路径".into());
    }
    let mut out = root.to_path_buf();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let text = seg.to_str().ok_or("路径包含无法识别的字符")?;
                if text == "." || text == ".." {
                    return Err("路径不能走出工作区".into());
                }
                out.push(seg);
            }
            Component::CurDir => {}
            _ => return Err("只能使用工作区内的相对路径".into()),
        }
    }
    let mut cur = root.to_path_buf();
    for comp in path.components() {
        if let Component::Normal(seg) = comp {
            cur.push(seg);
            match std::fs::symlink_metadata(&cur) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err("工作区内不允许符号链接".into());
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(format!("检查路径失败：{error}")),
            }
        }
    }
    let mut probe = out.clone();
    loop {
        if let Ok(canon) = std::fs::canonicalize(&probe) {
            if !canon.starts_with(root) {
                return Err("路径越出工作区".into());
            }
            break;
        }
        let Some(parent) = probe.parent() else {
            break;
        };
        if !parent.starts_with(root) {
            break;
        }
        probe = parent.to_path_buf();
    }
    Ok(out)
}
fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("\n...（已截断，内容太长）");
    out
}

fn list(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let dir = resolve_inside(root, raw)?;
    let meta = std::fs::symlink_metadata(&dir).map_err(|e| format!("目录不存在：{e}"))?;
    if !meta.is_dir() {
        return Err("这不是目录".into());
    }
    let mut rows: Vec<(bool, String, u64)> = Vec::new();
    for entry in std::fs::read_dir(&dir)
        .map_err(|e| format!("列目录失败：{e}"))?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        rows.push((!kind.is_dir(), name, size));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let total = rows.len();
    rows.truncate(5000);
    if rows.is_empty() {
        return Ok(format!(
            "目录 {} 是空的",
            if raw.is_empty() { "." } else { raw }
        ));
    }
    let mut out = format!(
        "目录 {}（{} 项）：\n",
        if raw.is_empty() { "." } else { raw },
        total
    );
    for (is_file, name, size) in rows {
        if is_file {
            out.push_str(&format!("- {} （{} 字节）\n", name, size));
        } else {
            out.push_str(&format!("- {}/\n", name));
        }
    }
    Ok(clip(&out, MAX_OUTPUT_CHARS))
}

fn read(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let path = resolve_inside(root, raw)?;
    let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() {
        return Err("这不是普通文件".into());
    }
    if meta.len() > MAX_READ_BYTES {
        return Err("文件超过 2 MB，不能整份读取".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("读文件失败：{e}"))?;
    let head = &bytes[..bytes.len().min(4096)];
    if head.contains(&0) {
        return Err("这是二进制文件，不能按文本读取".into());
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let offset = args
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(2000)
        .clamp(1, 20_000) as usize;
    let picked: Vec<&str> = lines
        .iter()
        .skip(offset.saturating_sub(1))
        .take(limit)
        .copied()
        .collect();
    if picked.is_empty() && total > 0 {
        return Ok(format!(
            "文件 {} 共 {} 行，没有第 {} 行起的内容",
            raw, total, offset
        ));
    }
    let mut out = format!(
        "文件 {}（共 {} 行，第 {} 行起{}）：\n",
        raw,
        total,
        offset,
        if total > offset.saturating_sub(1) + limit {
            format!("，显示 {} 行", picked.len())
        } else {
            String::new()
        }
    );
    out.push_str(&picked.join("\n"));
    Ok(clip(&out, MAX_OUTPUT_CHARS))
}

fn write(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let content = args.get("content").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("要写入的文件路径不能为空".into());
    }
    if content.len() > MAX_WRITE_BYTES {
        return Err(format!("内容超过 {} KB 上限", MAX_WRITE_BYTES / 1024));
    }
    let path = resolve_inside(root, raw)?;
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) {
        return Err("目标是一个目录".into());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let path = resolve_inside(root, raw)?;
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("写文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(format!("已写入 {}（{} 字节）", raw, content.len()))
}

const TERMINAL_APPLETS: &[&str] = &[
    "ls",
    "cat",
    "head",
    "tail",
    "grep",
    "egrep",
    "fgrep",
    "find",
    "wc",
    "sort",
    "uniq",
    "cut",
    "tr",
    "sed",
    "mkdir",
    "rmdir",
    "rm",
    "cp",
    "mv",
    "touch",
    "chmod",
    "ln",
    "readlink",
    "realpath",
    "pwd",
    "env",
    "date",
    "sleep",
    "seq",
    "stat",
    "du",
    "diff",
    "cmp",
    "sha256sum",
    "md5sum",
    "base64",
    "tar",
    "gzip",
    "gunzip",
    "tee",
    "xargs",
    "printf",
    "whoami",
    "id",
    "uname",
    "truncate",
    "mktemp",
    "expr",
    "basename",
    "dirname",
    "fold",
    "nl",
    "rev",
    "od",
    "hexdump",
    "cksum",
    "comm",
    "join",
    "paste",
    "split",
    "tac",
    "timeout",
    "yes",
    "true",
    "false",
];

fn find_proot() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("ACUMEN_PROOT_BIN") {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = PathBuf::from(prefix).join("bin/proot");
        if p.is_file() {
            return Some(p);
        }
    }
    let fallback = PathBuf::from("/data/data/com.termux/files/usr/bin/proot");
    if fallback.is_file() {
        return Some(fallback);
    }
    None
}

fn ensure_sandbox(ctx: &PluginContext) -> Result<(PathBuf, PathBuf), String> {
    let root = ctx.data_dir().join("sandbox/root");
    for dir in ["bin", "work", "tmp", "dev"] {
        std::fs::create_dir_all(root.join(dir)).map_err(|e| format!("建沙箱目录失败：{e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let toybox = root.join("bin/toybox");
        let need_copy = toybox.metadata().map(|m| m.len() < 100_000).unwrap_or(true);
        if need_copy {
            let system = PathBuf::from("/system/bin/toybox");
            let bytes =
                std::fs::read(&system).map_err(|e| format!("读取 /system/bin/toybox 失败：{e}"))?;
            std::fs::write(&toybox, bytes).map_err(|e| format!("复制 toybox 失败：{e}"))?;
            let _ = std::fs::set_permissions(&toybox, std::fs::Permissions::from_mode(0o755));
        }
        for applet in TERMINAL_APPLETS {
            let path = root.join("bin").join(applet);
            if path.exists() {
                continue;
            }
            let body = format!("#!/system/bin/sh\nexec /bin/toybox {} \"$@\"\n", applet);
            std::fs::write(&path, body).map_err(|e| format!("创建沙箱命令 {applet} 失败：{e}"))?;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        }
        let sh = root.join("bin/sh");
        if !sh.exists() {
            let _ = std::fs::write(&sh, "#!/system/bin/sh\nexec /system/bin/sh \"$@\"\n");
            let _ = std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755));
        }
    }
    let workspace = workspace_root(ctx)?;
    Ok((root, workspace))
}

fn clean_tmp(root: &Path) {
    let tmp = root.join("tmp");
    if let Ok(entries) = std::fs::read_dir(&tmp) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(path);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

async fn run_terminal(ctx: &PluginContext, args: &Value) -> Result<String, String> {
    let raw_cfg = ctx.config();
    if raw_cfg.get("terminal_enabled").and_then(Value::as_bool) == Some(false) {
        return Err("终端沙箱已关闭（配置 terminal_enabled）".into());
    }
    let cfg_timeout = raw_cfg
        .get("terminal_timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(10)
        .clamp(3, MAX_SHELL_TIMEOUT_SECS);
    let timeout_secs = args
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(1, MAX_SHELL_TIMEOUT_SECS))
        .unwrap_or(cfg_timeout);
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if command.is_empty() {
        return Err("command 不能为空".into());
    }
    if command.chars().count() > MAX_COMMAND_CHARS {
        return Err(format!("command 超过 {MAX_COMMAND_CHARS} 字"));
    }
    let proot = find_proot().ok_or("宿主机缺少 proot，终端沙箱不可用（拒绝无沙箱执行）")?;
    let (root, workspace) = ensure_sandbox(ctx)?;
    clean_tmp(&root);
    let mut cmd = tokio::process::Command::new(&proot);
    cmd.arg("-r")
        .arg(&root)
        .arg("-b")
        .arg("/system:/system")
        .arg("-b")
        .arg("/apex:/apex")
        .arg("-b")
        .arg(format!("{}:/work", workspace.display()))
        .arg("-b")
        .arg(format!("{}:/tmp", root.join("tmp").display()))
        .arg("-b")
        .arg("/dev/null:/dev/null")
        .arg("-b")
        .arg("/dev/zero:/dev/zero")
        .arg("-b")
        .arg("/dev/urandom:/dev/urandom")
        .arg("-w")
        .arg("/work")
        .arg("/system/bin/sh")
        .arg("-c")
        .arg(&command)
        .env_clear()
        .env("PATH", "/bin")
        .env("HOME", "/work")
        .env("TMPDIR", "/tmp")
        .env("LANG", "C")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let result = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output()).await;
    let output = match result {
        Ok(Ok(out)) => out,
        Ok(Err(error)) => return Err(format!("启动终端沙箱失败：{error}")),
        Err(_) => return Err(format!("终端命令超过 {timeout_secs} 秒，已终止")),
    };
    let clean = |bytes: &[u8]| -> String {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter(|line| {
                !line.contains("/linkerconfig/ld.config.txt")
                    && !line.starts_with("WARNING: linker:")
                    && !line.starts_with("linker: Warning:")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut text = clean(&output.stdout);
    let err = clean(&output.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str("[stderr]\n");
        text.push_str(&err);
    }
    let code = output.status.code().unwrap_or(-1);
    let report = format!("退出码 {code}\n{}", text.trim_end());
    Ok(clip(&report, MAX_OUTPUT_CHARS))
}

fn edit_file(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() {
        return Err("path 不能为空".into());
    }
    let path = resolve_inside(root, raw)?;
    let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() {
        return Err("这不是普通文件".into());
    }
    if meta.len() > MAX_READ_BYTES {
        return Err("文件超过 2 MB".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("文件不是 UTF-8 文本：{e}"))?;
    let mut edits: Vec<(String, String, bool)> = Vec::new();
    if let Some(arr) = args.get("edits").and_then(Value::as_array) {
        for e in arr {
            let old = e.get("old").and_then(Value::as_str).unwrap_or("");
            let new = e.get("new").and_then(Value::as_str).unwrap_or("");
            if old.is_empty() {
                return Err("edits 里的 old 不能为空".into());
            }
            let replace_all = e
                .get("replace_all")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            edits.push((old.to_string(), new.to_string(), replace_all));
        }
    } else if let Some(old) = args.get("old").and_then(Value::as_str) {
        let new = args.get("new").and_then(Value::as_str).unwrap_or("");
        if old.is_empty() {
            return Err("old 不能为空".into());
        }
        edits.push((
            old.to_string(),
            new.to_string(),
            args.get("replace_all")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ));
    }
    if edits.is_empty() {
        return Err("没有要替换的内容（edits 或 old/new）".into());
    }
    // 同一批 edits 都对着原文件匹配，区间不能重叠。
    let mut ranges: Vec<(usize, usize, String)> = Vec::new();
    for (old, new, all) in edits {
        let positions: Vec<usize> = text.match_indices(&old).map(|(i, _)| i).collect();
        if positions.is_empty() {
            // 宽容：退一步匹配去掉行尾空白的形式
            return Err(format!(
                "找不到要替换的原文（前 40 字）：{}",
                old.chars().take(40).collect::<String>()
            ));
        }
        if positions.len() > 1 && !all {
            return Err(format!(
                "原文出现 {} 次，需要唯一匹配（或加 replace_all=true）：{}",
                positions.len(),
                old.chars().take(40).collect::<String>()
            ));
        }
        let picked: Vec<usize> = if all { positions } else { vec![positions[0]] };
        for pos in picked {
            let end = pos + old.len();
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
    std::fs::write(&path, out.as_bytes()).map_err(|e| format!("写文件失败：{e}"))?;
    Ok(format!(
        "已修改 {}：{} 处替换，{} 字节",
        raw,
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

fn walk_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>, depth: usize) {
    if out.len() >= 5000 || depth > 12 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut list: Vec<_> = entries.flatten().collect();
    list.sort_by_key(|e| e.file_name());
    for entry in list {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules") {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            continue;
        }
        let path = entry.path();
        if kind.is_dir() {
            walk_files(root, &path, out, depth + 1);
        } else if kind.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            out.push((rel.to_string_lossy().replace('\\', "/"), path));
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
    let base = resolve_inside(root, base_raw)?;
    let meta = std::fs::symlink_metadata(&base).map_err(|e| format!("目录不存在：{e}"))?;
    if !meta.is_dir() {
        return Err("path 不是目录".into());
    }
    let mut files = Vec::new();
    walk_files(&base, &base, &mut files, 0);
    let mut matched: Vec<String> = files
        .into_iter()
        .filter(|(rel, _)| {
            glob_match(pattern, rel)
                || glob_match(&format!("**/{}", pattern.trim_start_matches("**/")), rel)
        })
        .map(|(rel, _)| rel)
        .collect();
    matched.sort();
    matched.dedup();
    let total = matched.len();
    matched.truncate(10_000);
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
    let path_arg = args.get("path").and_then(Value::as_str).unwrap_or("");
    let base = resolve_inside(root, path_arg)?;
    let meta = std::fs::symlink_metadata(&base).map_err(|e| format!("路径不存在：{e}"))?;
    let glob_pat = args
        .get("glob")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let context = args
        .get("context")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(10) as usize;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(2000)
        .clamp(1, 10_000) as usize;
    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    if meta.is_dir() {
        walk_files(root, &base, &mut targets, 0);
    } else if meta.is_file() {
        let rel = base
            .strip_prefix(root)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| path_arg.to_string());
        targets.push((rel, base.clone()));
    }
    if let Some(g) = glob_pat {
        targets.retain(|(rel, _)| {
            glob_match(g, rel) || glob_match(g, rel.rsplit('/').next().unwrap_or(rel))
        });
    }
    let mut matched = 0usize;
    let mut files_hit = 0usize;
    let mut out: Vec<String> = Vec::new();
    let mut printed_until: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    for (rel, path) in targets {
        if matched >= limit {
            break;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.len() > 1_500_000 {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes[..bytes.len().min(2048)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let mut file_hit = false;
        for (idx, line) in lines.iter().enumerate() {
            if !re.is_match(line) {
                continue;
            }
            matched += 1;
            file_hit = true;
            if out.len() >= 10_000 {
                break;
            }
            let from = idx
                .saturating_sub(context)
                .max(printed_until.get(&rel).copied().unwrap_or(0));
            let to = (idx + context).min(lines.len().saturating_sub(1));
            for (j, line) in lines.iter().enumerate().skip(from).take(to - from + 1) {
                let mark = if j == idx { ':' } else { '-' };
                out.push(format!("{rel}:{}{mark} {}", j + 1, clip(line, 4000)));
            }
            printed_until.insert(rel.clone(), to + 1);
            if matched >= limit {
                break;
            }
        }
        if file_hit {
            files_hit += 1;
        }
    }
    if matched == 0 {
        return Ok(format!("没有找到匹配：{pattern_raw}"));
    }
    let mut report = format!(
        "共匹配 {} 处，{} 个文件{}：\n",
        matched,
        files_hit,
        if matched >= limit {
            "（已达上限）"
        } else {
            ""
        }
    );
    report.push_str(&out.join("\n"));
    Ok(clip(&report, MAX_OUTPUT_CHARS))
}

pub fn workspace_path(ctx: &PluginContext, raw: &str) -> Result<PathBuf, String> {
    let root = workspace_root(ctx)?;
    let path = resolve_inside(&root, raw)?;
    let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() {
        return Err("不是普通文件".into());
    }
    Ok(path)
}

pub async fn execute(ctx: &PluginContext, name: &str, args: &Value) -> Result<String, String> {
    let root = workspace_root(ctx)?;
    match name {
        "list_dir" => list(&root, args),
        "read_file" | "read" => read(&root, args),
        "write_file" | "write" => write(&root, args),
        "edit" => edit_file(&root, args),
        "glob" => glob_files(&root, args),
        "grep" => grep_files(&root, args),
        "run_terminal" => run_terminal(ctx, args).await,
        "bash" | "shell" => host_shell(ctx, args).await,
        "db_query" | "database" | "sql_query" => db_tool(ctx, args).await,
        other => Err(format!("未知工具：{other}")),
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
        let defs = definitions(true, true);
        let bash = tool(&defs, "bash");
        let params = bash.pointer("/function/parameters/properties").unwrap();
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
        assert!(!desc.contains("256 KiB"));
        let read = tool(&defs, "read_file");
        let rdesc = read
            .pointer("/function/description")
            .and_then(Value::as_str)
            .unwrap();
        assert!(rdesc.contains("64 MB"));
        let term = tool(&defs, "run_terminal");
        assert_eq!(
            term.pointer("/function/parameters/properties/timeout_seconds/maximum")
                .and_then(Value::as_u64),
            Some(86_400)
        );
        let no_shell = definitions(false, false);
        assert!(
            no_shell
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d.pointer("/function/name").and_then(Value::as_str) != Some("bash"))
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
}
