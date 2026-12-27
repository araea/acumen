//! 智能体房间的文件工具：只在 data/oai/workspace 内读写，拒绝绝对路径、.. 与符号链接。
use acumen_sdk::PluginContext;
use regex::RegexBuilder;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WRITE_BYTES: usize = 256 * 1024;
const MAX_OUTPUT_CHARS: usize = 24_000;

pub fn definitions(terminal: bool, host_shell: bool) -> Value {
    let mut defs = json!([
        {"type": "function", "function": {
            "name": "list_dir",
            "description": "列出房间工作区目录里的文件与子目录。路径留空表示工作区根目录。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string", "description": "工作区内的相对目录路径，留空为根目录"}}}
        }},
        {"type": "function", "function": {
            "name": "read_file",
            "description": "读取房间工作区里的文本文件。大文件可用 offset（起始行，1 开始）和 limit（行数，最多 400）分段读。",
            "parameters": {"type": "object", "properties": {"path": {"type": "string"}, "offset": {"type": "integer"}, "limit": {"type": "integer"}}, "required": ["path"]}
        }},
        {"type": "function", "function": {
            "name": "write_file",
            "description": "在工作区里创建或覆盖一个文本文件（最多 256 KB）；目录会自动创建。",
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
            "description": "按通配符在工作区找文件（支持 **），返回相对路径，最多 400 条。",
            "parameters": {"type": "object", "properties": {"pattern": {"type": "string"}, "path": {"type": "string"}}, "required": ["pattern"]}
        }},
        {"type": "function", "function": {
            "name": "grep",
            "description": "在工作区目录或文件里按正则搜索内容（可 literal/ignore_case/glob/context），返回 路径:行号: 内容，最多 400 处。",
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
                "description": "以真实宿主 shell 在实例根目录执行命令（完整智能体能力，不是沙箱）：默认 cwd 为实例根目录，可访问 data/acumen.db 等实例文件与系统命令（sh/bash/python3/sqlite3/curl/jq 等）；环境变量 ACUMEN_ROOT、ACUMEN_DATA、ACUMEN_DB、ACUMEN_SEARCH_DB、ACUMEN_STATE 已注入。适合查数据库（sqlite3 或 python3 sqlite3 模块）、统计日志、备份/转换文件、运行脚本；timeout_seconds 1-300 默认 30；输出上限 256 KiB/流。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string", "description": "要执行的 shell 命令（≤16000 字）"}, "cwd": {"type": "string", "description": "可选：实例根目录下的相对工作目录"}, "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300}}, "required": ["command"]}
            }}));
    }
    if terminal && let Some(arr) = defs.as_array_mut() {
        arr.push(json!({"type": "function", "function": {
                "name": "run_terminal",
                "description": "在隔离沙箱里运行一条 shell 命令：只读系统工具（sh/toybox），可读写工作区 /work 与私有 /tmp，看不到宿主家目录、配置与数据库。要访问本机数据库或实例文件请改用 bash。单次最多 300 秒。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string", "description": "要执行的 shell 命令（≤4000 字）"}, "timeout_seconds": {"type": "integer", "minimum": 1, "maximum": 300}}, "required": ["command"]}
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
    let mut text = clip(&out, 18_000);
    if value.get("truncated").and_then(Value::as_bool) == Some(true) {
        text.push_str(&format!(
            "\n（结果已按 limit={limit} 截断；请加 WHERE/LIMIT 或缩小查询范围）"
        ));
    }
    Ok(text)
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
    if command.chars().count() > 16_000 {
        return Err("command 超过 16000 字".into());
    }
    let cfg_timeout = raw_cfg
        .get("host_shell_timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(30)
        .clamp(3, 300);
    let timeout_secs = args
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(1, 300))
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
    let stdout = value.get("stdout").and_then(Value::as_str).unwrap_or("");
    let stderr = value.get("stderr").and_then(Value::as_str).unwrap_or("");
    let duration = value
        .get("duration_ms")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let cwd = value.get("cwd").and_then(Value::as_str).unwrap_or("");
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
    if value
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        out.push_str("[输出超过 256 KiB，已截断]\n");
    }
    out.push_str(&format!("[耗时 {duration}ms · 工作目录 {cwd}]"));
    Ok(clip(&out, MAX_OUTPUT_CHARS))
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
    rows.truncate(200);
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
        .unwrap_or(200)
        .clamp(1, 400) as usize;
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
    if let Ok(raw) =
        std::env::var("ACUMEN_PROOT_BIN").or_else(|_| std::env::var("ACUMEN2_PROOT_BIN"))
    {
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
        .clamp(3, 300);
    let timeout_secs = args
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .map(|v| v.clamp(1, 300))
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
    if command.chars().count() > 4000 {
        return Err("command 超过 4000 字".into());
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
    let mut report = format!("退出码 {code}\n{}", text.trim_end());
    if report.chars().count() > 24_000 {
        report = report.chars().take(24_000).collect::<String>() + "\n...（输出过长，已截断）";
    }
    Ok(report)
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
    matched.truncate(400);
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
        .unwrap_or(400)
        .clamp(1, 400) as usize;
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
            if out.len() >= 400 {
                break;
            }
            let from = idx
                .saturating_sub(context)
                .max(printed_until.get(&rel).copied().unwrap_or(0));
            let to = (idx + context).min(lines.len().saturating_sub(1));
            for (j, line) in lines.iter().enumerate().skip(from).take(to - from + 1) {
                let mark = if j == idx { ':' } else { '-' };
                out.push(format!("{rel}:{}{mark} {}", j + 1, clip(line, 400)));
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
