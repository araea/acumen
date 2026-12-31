//! OAI Agent Harness v2 扩展层（pi 风格）：
//! - 技能（Skills）：`<plugin_data>/skills`、`<workspace>/.oai/skills`、`<workspace>/.agents/skills`
//!   下的 `SKILL.md`（或带 frontmatter 的 `.md`）自动发现，系统提示只注入名字/描述/路径，按需读取；
//! - 项目上下文：`AGENTS.override.md` / `AGENTS.md` / `CLAUDE.md` 自动注入系统提示；
//! - CLI 扩展工具（`acumen-cli-tool/v1`）：`<dir>/<name>.tool.json` + 同名可执行文件即注册为模型
//!   可直接调用的函数工具，参数 JSON 经 stdin 与 `ACUMEN_TOOL_ARGS` 传入，stdout/stderr 完整返回。
//! 模型可以用 read/write/bash 随时写新技能或新 CLI 工具，能力边界随本机 CLI 无限扩展。
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

pub const CLI_TOOL_SCHEMA: &str = "acumen-cli-tool/v1";
const SKILL_DESC_MAX: usize = 1024;
const CLI_DESC_MAX: usize = 2048;
const CONTEXT_FILE_MAX_BYTES: u64 = 64 * 1024;
const CONTEXT_TOTAL_MAX_BYTES: u64 = 128 * 1024;
const CLI_TOOL_NAME_MAX: usize = 64;

/// 内置工具名，CLI 扩展不能覆盖。
const BUILTIN_TOOL_NAMES: &[&str] = &[
    "read",
    "read_file",
    "write",
    "write_file",
    "edit",
    "list_dir",
    "ls",
    "glob",
    "find",
    "grep",
    "db_query",
    "database",
    "sql_query",
    "bash",
    "shell",
    "run_terminal",
    "web_search",
    "web_fetch",
    "image_search",
    "image_generate",
    "view_image",
    "satori_context",
    "satori_read",
    "satori_history",
    "history_search",
    "satori_group",
    "satori_api",
    "satori_action",
    "satori_memo",
    "acumen_command",
    "schedule",
    "note",
    "delegate",
    "sticker",
    "acumen_plugins",
];

fn data_dir(ctx: &PluginContext) -> PathBuf {
    ctx.data_dir()
}

fn workspace_dir(ctx: &PluginContext) -> Option<PathBuf> {
    crate::local::workspace_root(ctx).ok()
}

pub fn skill_dirs(ctx: &PluginContext) -> Vec<PathBuf> {
    let mut dirs = vec![data_dir(ctx).join("skills")];
    if let Some(ws) = workspace_dir(ctx) {
        dirs.push(ws.join(".oai/skills"));
        dirs.push(ws.join(".agents/skills"));
    }
    dirs
}

pub fn cli_tool_dirs(ctx: &PluginContext) -> Vec<PathBuf> {
    let mut dirs = vec![data_dir(ctx).join("tools")];
    if let Some(ws) = workspace_dir(ctx) {
        dirs.push(ws.join(".oai/tools"));
    }
    dirs
}

#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
}

fn parse_frontmatter(text: &str) -> (HashMap<String, String>, &str) {
    let mut map = HashMap::new();
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(after) = trimmed.strip_prefix("---") else {
        return (map, trimmed);
    };
    let Some(after) = after
        .strip_prefix("\r\n")
        .or_else(|| after.strip_prefix('\n'))
    else {
        return (map, trimmed);
    };
    let Some(end_rel) = after.find("\n---") else {
        return (map, trimmed);
    };
    let fm = &after[..end_rel];
    for line in fm.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .trim()
            .to_string();
        if !key.is_empty() && !value.is_empty() {
            map.insert(key, value);
        }
    }
    let mut rest = &after[end_rel + 4..];
    rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    (map, rest)
}

fn collect_skill_files(base: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 || out.len() >= 512 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        if out.len() >= 512 {
            break;
        }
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
        if kind.is_dir() {
            let skill_md = entry.path().join("SKILL.md");
            if skill_md.is_file() {
                out.push(skill_md);
            } else {
                collect_skill_files(&entry.path(), depth + 1, out);
            }
        } else if kind.is_file() && name.to_ascii_lowercase().ends_with(".md") {
            out.push(entry.path());
        }
    }
}

pub fn discover_skills(ctx: &PluginContext) -> Vec<Skill> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut skills: Vec<Skill> = Vec::new();
    for dir in skill_dirs(ctx) {
        let mut files = Vec::new();
        collect_skill_files(&dir, 0, &mut files);
        for path in files {
            if skills.len() >= 256 {
                break;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let (fm, _body) = parse_frontmatter(&text);
            let is_skill_md = path
                .file_name()
                .map(|n| n.eq_ignore_ascii_case("skill.md"))
                .unwrap_or(false);
            let stem = if is_skill_md {
                path.parent()
                    .and_then(|p| p.file_name())
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            let name = fm.get("name").cloned().unwrap_or(stem).trim().to_string();
            let description = fm
                .get("description")
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if name.is_empty() || description.is_empty() {
                continue;
            }
            let name: String = name.chars().take(64).collect();
            if !seen.insert(name.to_ascii_lowercase()) {
                continue;
            }
            let description: String = description
                .replace(['\r', '\n'], " ")
                .chars()
                .take(SKILL_DESC_MAX)
                .collect();
            skills.push(Skill {
                name,
                description,
                path,
            });
        }
    }
    skills
}

pub fn skills_prompt(ctx: &PluginContext) -> String {
    let skills = discover_skills(ctx);
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "## 技能（Skills，按需加载）\n遇到匹配的任务时，先用 read 或 bash 读取对应 SKILL.md，再按其中步骤与脚本执行（脚本/资源路径相对 SKILL.md 所在目录）。把新技能写到 `skills/<name>/SKILL.md`（frontmatter 含 name、description）即可即时扩展能力。\n",
    );
    for skill in skills.iter().take(64) {
        out.push_str(&format!(
            "- {}：{}（{}）\n",
            skill.name,
            skill.description,
            skill.path.display()
        ));
    }
    out
}

/// pi 风格的项目上下文文件：插件数据目录与房间工作区的 AGENTS.md / CLAUDE.md。
pub fn context_files_prompt(ctx: &PluginContext) -> String {
    let mut files: Vec<PathBuf> = Vec::new();
    let data = data_dir(ctx);
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let p = data.join(name);
        if p.is_file() {
            files.push(p);
        }
    }
    if let Some(ws) = workspace_dir(ctx) {
        let override_md = ws.join("AGENTS.override.md");
        if override_md.is_file() {
            files.push(override_md);
        } else {
            for name in ["AGENTS.md", "CLAUDE.md"] {
                let p = ws.join(name);
                if p.is_file() {
                    files.push(p);
                }
            }
        }
    }
    let mut out = String::new();
    let mut total = 0u64;
    for path in files.into_iter().take(8) {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > CONTEXT_FILE_MAX_BYTES || total >= CONTEXT_TOTAL_MAX_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        total += text.len() as u64;
        out.push_str(&format!(
            "<project_instructions path=\"{}\">\n{}\n</project_instructions>\n",
            path.display(),
            text.trim()
        ));
    }
    if out.is_empty() {
        String::new()
    } else {
        format!("## 项目上下文（AGENTS.md / CLAUDE.md）\n{out}")
    }
}

#[derive(Debug, Clone)]
pub struct CliTool {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    pub dir: PathBuf,
    pub command: Option<String>,
    pub timeout_seconds: u64,
    pub cwd: Option<String>,
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= CLI_TOOL_NAME_MAX
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !BUILTIN_TOOL_NAMES.contains(&name)
        && !name.starts_with("cli_")
}

/// 解析并校验一个 CLI 工具清单（`<name>.tool.json`）。
pub fn parse_cli_tool_manifest(
    manifest: &Value,
    fallback_name: &str,
    dir: &Path,
) -> Option<CliTool> {
    if let Some(schema) = manifest.get("schema").and_then(Value::as_str)
        && schema != CLI_TOOL_SCHEMA
    {
        return None;
    }
    let name = manifest
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_string();
    if !valid_tool_name(&name) {
        return None;
    }
    let description: String = manifest
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("CLI 扩展工具")
        .chars()
        .take(CLI_DESC_MAX)
        .collect();
    let parameters = manifest
        .get("parameters")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    let command = manifest
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if command.is_none() && !dir.join(&name).is_file() && !dir.join("run").is_file() {
        return None;
    }
    let timeout_seconds = manifest
        .get("timeout_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(86_400);
    let cwd = manifest
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(CliTool {
        name,
        description,
        parameters,
        dir: dir.to_path_buf(),
        command,
        timeout_seconds,
        cwd,
    })
}

struct CacheEntry {
    mtime: Option<SystemTime>,
    len: u64,
    tool: Option<CliTool>,
}

fn cli_cache() -> &'static Mutex<HashMap<PathBuf, CacheEntry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, CacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_tool_manifest(path: &Path, dir: &Path, fallback_name: &str) -> Option<CliTool> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok();
    let len = meta.len();
    if let Ok(cache) = cli_cache().lock()
        && let Some(hit) = cache.get(path)
        && hit.mtime == mtime
        && hit.len == len
    {
        return hit.tool.clone();
    }
    let tool = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| parse_cli_tool_manifest(&value, fallback_name, dir));
    // 只缓存成功解析的清单：清单先写、可执行文件后补的“半成品”每次都会重新检查。
    if tool.is_some()
        && let Ok(mut cache) = cli_cache().lock()
    {
        cache.insert(
            path.to_path_buf(),
            CacheEntry {
                mtime,
                len,
                tool: tool.clone(),
            },
        );
    }
    tool
}

pub fn discover_cli_tools(ctx: &PluginContext) -> Vec<CliTool> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut tools: Vec<CliTool> = Vec::new();
    for dir in cli_tool_dirs(ctx) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".tool.json"))
            })
            .collect();
        paths.sort();
        for path in paths {
            if tools.len() >= 128 {
                break;
            }
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .trim_end_matches(".tool.json")
                .to_string();
            let Some(tool) = load_tool_manifest(&path, &dir, &file_name) else {
                continue;
            };
            if seen.insert(tool.name.clone()) {
                tools.push(tool);
            }
        }
    }
    tools
}

pub fn cli_definitions(ctx: &PluginContext) -> Vec<Value> {
    discover_cli_tools(ctx)
        .into_iter()
        .map(|tool| {
            json!({
                "type": "function",
                "function": {
                    "name": tool.name,
                    "description": format!("[CLI 扩展工具] {}", tool.description),
                    "parameters": tool.parameters,
                }
            })
        })
        .collect()
}

pub fn cli_prompt(ctx: &PluginContext) -> String {
    let data = data_dir(ctx);
    let ws = workspace_dir(ctx)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut out = format!(
        "## CLI 扩展（能力边界无限延伸）\n\
         CLI 目录已前置进 bash 的 PATH：{}/bin、{}/tools、{}/bin（放可执行脚本进去即可按名字直接调用）。\n\
         注册为模型可直接调用的工具：在 {}/tools/ 放 `<name>.tool.json`（schema `{CLI_TOOL_SCHEMA}`，字段 name/description/parameters/command，可选 timeout_seconds/cwd/run 文件）与同名可执行文件；参数 JSON 从 stdin 和 `ACUMEN_TOOL_ARGS` 传入，下一轮工具列表即生效。\n",
        data.display(),
        data.display(),
        ws,
        data.display(),
    );
    let tools = discover_cli_tools(ctx);
    if tools.is_empty() {
        out.push_str("当前尚未注册 CLI 扩展工具。\n");
    } else {
        out.push_str("当前已注册的 CLI 扩展工具：\n");
        for tool in tools.iter().take(64) {
            out.push_str(&format!(
                "- {}：{}\n",
                tool.name,
                tool.description.replace(['\r', '\n'], " ")
            ));
        }
    }
    out
}

fn shell_path() -> String {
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

async fn read_pipe<R: tokio::io::AsyncRead + Unpin>(mut pipe: Option<R>) -> Vec<u8> {
    let mut buf = Vec::new();
    if let Some(reader) = pipe.as_mut() {
        use tokio::io::AsyncReadExt;
        let _ = reader.read_to_end(&mut buf).await;
    }
    buf
}

/// 执行一个 CLI 扩展工具：参数 JSON 作为 stdin 与 ACUMEN_TOOL_ARGS，stdout/stderr 完整返回。
pub async fn execute_cli_tool(
    ctx: &PluginContext,
    name: &str,
    args: &Value,
) -> Result<String, String> {
    let Some(tool) = discover_cli_tools(ctx).into_iter().find(|t| t.name == name) else {
        return Err(format!("未知工具或未注册的 CLI 扩展：{name}"));
    };
    let args_json = serde_json::to_string(args).unwrap_or_else(|_| "{}".into());
    let workspace = crate::local::workspace_root(ctx)?;
    let _ = std::fs::create_dir_all(workspace.join("bin"));
    let cwd = match tool.cwd.as_deref() {
        Some(raw) => {
            let p = Path::new(raw);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                workspace.join(p)
            }
        }
        None => workspace.clone(),
    };
    let mut cmd = if let Some(command) = &tool.command {
        let shell = shell_path();
        let mut c = tokio::process::Command::new(shell);
        c.arg("-c").arg(command).current_dir(&tool.dir);
        c
    } else {
        let exe = [tool.dir.join(&tool.name), tool.dir.join("run")]
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| format!("CLI 工具 {name} 缺少可执行文件"))?;
        tokio::process::Command::new(exe)
    };
    if tool.command.is_none() {
        cmd.current_dir(&cwd);
    }
    let data = ctx.data_dir();
    let path = format!(
        "{}:{}:{}:{}",
        data.join("bin").display(),
        data.join("tools").display(),
        workspace.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let root = ctx
        .instance_info()
        .get("root")
        .and_then(Value::as_str)
        .unwrap_or("");
    cmd.env("ACUMEN_TOOL_ARGS", &args_json)
        .env("ACUMEN_TOOL_NAME", &tool.name)
        .env("ACUMEN_WORKSPACE", &workspace)
        .env("ACUMEN_ROOT", root)
        .env("ACUMEN_DATA", Path::new(root).join("data"))
        .env("ACUMEN_DB", Path::new(root).join("data/acumen.db"))
        .env("ACUMEN_SEARCH_DB", Path::new(root).join("data/search.db"))
        .env("ACUMEN_STATE", Path::new(root).join("state"))
        .env("ACUMEN_PLUGIN_DATA", &data)
        .env("ACUMEN_FEATURE", "oai")
        .env("ACUMEN_TOOLS_DIR", data.join("tools"))
        .env("ACUMEN_BIN_DIR", data.join("bin"))
        .env("PATH", path)
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let started = Instant::now();
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 CLI 工具 {name} 失败：{e}"))?;
    let stdin_task = child.stdin.take().map(|mut stdin| {
        let bytes = args_json.clone().into_bytes();
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(&bytes).await;
            let _ = stdin.shutdown().await;
        })
    });
    let stdout_task = tokio::spawn(read_pipe(child.stdout.take()));
    let stderr_task = tokio::spawn(read_pipe(child.stderr.take()));
    let timeout = if tool.timeout_seconds > 0 {
        Some(Duration::from_secs(tool.timeout_seconds))
    } else {
        None
    };
    let mut timed_out = false;
    let mut cancelled = false;
    let status = loop {
        tokio::select! {
            res = child.wait() => break res.ok(),
            _ = tokio::time::sleep(Duration::from_millis(80)) => {
                if ctx.is_cancelled() {
                    cancelled = true;
                } else if timeout.is_some_and(|limit| started.elapsed() >= limit) {
                    timed_out = true;
                }
                if cancelled || timed_out {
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
    let stdout = match tokio::time::timeout(Duration::from_millis(1500), stdout_task).await {
        Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        _ => String::new(),
    };
    let stderr = match tokio::time::timeout(Duration::from_millis(1500), stderr_task).await {
        Ok(Ok(bytes)) => String::from_utf8_lossy(&bytes).into_owned(),
        _ => String::new(),
    };
    let exit_code = status
        .and_then(|s| s.code())
        .map(|n| n.to_string())
        .unwrap_or_else(|| "null".into());
    let mut out = String::new();
    if cancelled {
        out.push_str("CLI 工具已取消（收到中断信号或任务截止），已终止\n");
    } else if timed_out {
        out.push_str(&format!(
            "CLI 工具超过 {} 秒，已终止\n",
            tool.timeout_seconds
        ));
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
        "[CLI {} · {}ms]",
        tool.name,
        started.elapsed().as_millis()
    ));
    Ok(out)
}

/// 全量档 harness 提示块：环境、工具、CLI 扩展、技能与原则（pi 风格极简契约）。
pub fn full_prompt_block(
    ctx: &PluginContext,
    platform: &str,
    login_id: &str,
    group_id: Option<&str>,
    channel_id: &str,
) -> String {
    let now_bj = chrono::DateTime::from_timestamp(chrono::Utc::now().timestamp(), 0)
        .map(|dt| {
            dt.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let root = ctx
        .instance_info()
        .get("root")
        .and_then(Value::as_str)
        .unwrap_or("");
    let data = ctx.data_dir();
    let workspace = workspace_dir(ctx)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let scope = if let Some(g) = group_id.filter(|g| !g.is_empty()) {
        format!("群 {g}（频道 {channel_id}）")
    } else {
        format!("私聊 {channel_id}")
    };
    let mut out = format!(
        "## 全量智能体（Agent Harness v2 · pi 风格，完整本机能力）\n\
         当前时间：{now_bj}（北京时间）\n\
         当前账号：{platform} / {login_id}；当前会话：{scope}\n\
         实例根目录：{root}；主数据库：{root}/data/acumen.db；全文索引：{root}/data/search.db\n\
         房间工作区：{workspace}（文件工具相对路径默认基于此，也接受任意绝对路径与 ~）\n\
         插件数据：{}（CLI 目录 bin/、tools/ 已加入 PATH；工作区 bin/ 也在 PATH）\n\n\
         你拥有本机完整自由，直接动手执行，不需要询问许可：\n\
         - 命令与代码：bash（真实宿主 shell，不是沙箱；无默认超时、无步数/次数上限；command 无长度上限，超长脚本自动落盘执行；可传任意 cwd/env/stdin/shell；输出不截断，单流 >16 MiB 完整落盘给路径）。run_terminal 是 bash 的兼容别名。可以用 bash 运行 bash/python3/node/sqlite3/curl/git/ssh 等任意命令与脚本、读写本机任意可达文件、安装任意 CLI/软件包。\n\
         - 文件：read/read_file、write/write_file、edit、list_dir、glob、grep 可读写本机任意路径（绝对路径、~ 或工作区相对路径），大文件流式分段读；edit 支持 old/new 与 oldText/newText。\n\
         - 数据库：db_query 只读 SQL（data/acumen.db、search.db）；写入或复杂脚本用 bash + sqlite3/python3。\n\
         - 聊天与平台：satori_context/read/history/history_search/group/api/action/memo、acumen_command、schedule、note、sticker、delegate（子助手拥有同样完整工具且可继续委派）、acumen_plugins、view_image、image_generate、web_search/web_fetch/image_search。\n\
         - 画图/改图/合成：直接调用 image_generate。默认省略 images，工具会自动按「当前消息附图 → 引用图片 → 被 @ 用户头像」的顺序附带参考图（消息里的 [参考图顺序] 已标出 图1/图2）；编辑或合成时按这个顺序在 prompt 里用「图1/图2」指代，写清保留什么、改动什么。一次画多张不同画面用 prompts 数组（最多 4 条，并行生成），同一画面多个变体用 n；画面文字用引号写原样。成功图片会直接发到当前会话，正文只用一两句自然的话简短说明，不要复述工具结果、提示词参数、路径或内部报错；工具失败时也不要原样转述报错。不要自行下载、缩放、裁剪或拼接参考图。\n\
         - 任务会持续执行到模型给出最终答复、被用户取消（! / 新消息）或 24 小时任务截止；工具失败就换方法重试。",
        data.display()
    );
    let cli = cli_prompt(ctx);
    if !cli.trim().is_empty() {
        out.push_str("\n\n");
        out.push_str(cli.trim());
    }
    let skills = skills_prompt(ctx);
    if !skills.trim().is_empty() {
        out.push_str("\n\n");
        out.push_str(skills.trim());
    }
    let context = context_files_prompt(ctx);
    if !context.trim().is_empty() {
        out.push_str("\n\n");
        out.push_str(context.trim());
    }
    out.push_str("\n\n原则：需要事实、记录、文件、执行或验证时先调用工具拿真实结果，不猜测不编造；能用命令/代码解决的直接用 CLI 解决；完成后直接给最终答复。");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_parses_name_and_description() {
        let text = "---\nname: pdf-tools\ndescription: \"Extract text from PDFs\"\n---\n# Body\n";
        let (fm, body) = parse_frontmatter(text);
        assert_eq!(fm.get("name").map(String::as_str), Some("pdf-tools"));
        assert_eq!(
            fm.get("description").map(String::as_str),
            Some("Extract text from PDFs")
        );
        assert!(body.contains("# Body"));
        let (fm2, body2) = parse_frontmatter("plain markdown");
        assert!(fm2.is_empty());
        assert_eq!(body2, "plain markdown");
    }

    #[test]
    fn cli_manifest_parsing_validates_schema_name_and_executable() {
        let dir = std::env::temp_dir().join(format!("acumen-cli-tool-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("demo"), "#!/bin/sh\ncat\n").unwrap();
        let tool = parse_cli_tool_manifest(
            &json!({
                "schema": CLI_TOOL_SCHEMA,
                "name": "demo",
                "description": "demo cli",
                "parameters": {"type": "object", "properties": {"x": {"type": "string"}}}
            }),
            "fallback",
            &dir,
        )
        .expect("valid manifest");
        assert_eq!(tool.name, "demo");
        assert_eq!(tool.timeout_seconds, 0);
        // 内置工具名不可覆盖
        assert!(
            parse_cli_tool_manifest(
                &json!({"schema": CLI_TOOL_SCHEMA, "name": "bash", "description": "x"}),
                "bash",
                &dir
            )
            .is_none()
        );
        // 错误 schema
        assert!(
            parse_cli_tool_manifest(
                &json!({"schema": "acumen-cli-tool/v999", "name": "demo2", "description": "x"}),
                "demo2",
                &dir
            )
            .is_none()
        );
        // 缺少可执行文件
        assert!(
            parse_cli_tool_manifest(
                &json!({"schema": CLI_TOOL_SCHEMA, "name": "missing", "description": "x"}),
                "missing",
                &dir
            )
            .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
