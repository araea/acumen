//! 智能体房间的文件工具：只在 data/oai/workspace 内读写，拒绝绝对路径、.. 与符号链接。
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WRITE_BYTES: usize = 256 * 1024;
const MAX_OUTPUT_CHARS: usize = 24_000;

pub fn definitions(terminal: bool) -> Value {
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
        }}
    ]);
    if terminal {
        if let Some(arr) = defs.as_array_mut() {
            arr.push(json!({"type": "function", "function": {
                "name": "run_terminal",
                "description": "在隔离沙箱里运行一条 shell 命令：只读系统工具（sh/toybox），可读写工作区 /work 与私有 /tmp，看不到宿主家目录、配置与令牌。适合脚本计算、格式转换、列目录与运行工作区程序；单次最多 10 秒。",
                "parameters": {"type": "object", "properties": {"command": {"type": "string", "description": "要执行的 shell 命令（≤4000 字）"}}, "required": ["command"]}
            }}));
        }
    }
    defs
}

fn workspace_root(ctx: &PluginContext) -> Result<PathBuf, String> {
    let root = ctx.data_dir().join("workspace");
    std::fs::create_dir_all(&root).map_err(|e| format!("工作区目录建不出来：{e}"))?;
    std::fs::canonicalize(&root).map_err(|e| format!("工作区目录不可用：{e}"))
}

fn resolve_inside(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let raw = raw.trim();
    if raw.len() > 240 || raw.contains('\0') { return Err("路径不合法".into()); }
    if raw.is_empty() { return Ok(root.to_path_buf()); }
    let path = Path::new(raw);
    if path.is_absolute() { return Err("只能使用工作区内的相对路径".into()); }
    let mut out = root.to_path_buf();
    for comp in path.components() {
        match comp {
            Component::Normal(seg) => {
                let text = seg.to_str().ok_or("路径包含无法识别的字符")?;
                if text == "." || text == ".." { return Err("路径不能走出工作区".into()); }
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
                Ok(meta) if meta.file_type().is_symlink() => return Err("工作区内不允许符号链接".into()),
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(format!("检查路径失败：{error}")),
            }
        }
    }
    let mut probe = out.clone();
    loop {
        if let Ok(canon) = std::fs::canonicalize(&probe) {
            if !canon.starts_with(root) { return Err("路径越出工作区".into()); }
            break;
        }
        let Some(parent) = probe.parent() else { break; };
        if !parent.starts_with(root) { break; }
        probe = parent.to_path_buf();
    }
    Ok(out)
}
fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars { return text.to_string(); }
    let mut out: String = text.chars().take(max_chars).collect();
    out.push_str("\n...（已截断，内容太长）");
    out
}

fn list(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let dir = resolve_inside(root, raw)?;
    let meta = std::fs::symlink_metadata(&dir).map_err(|e| format!("目录不存在：{e}"))?;
    if !meta.is_dir() { return Err("这不是目录".into()); }
    let mut rows: Vec<(bool, String, u64)> = Vec::new();
    for entry in std::fs::read_dir(&dir).map_err(|e| format!("列目录失败：{e}"))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') { continue; }
        let Ok(kind) = entry.file_type() else { continue; };
        if kind.is_symlink() { continue; }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        rows.push((!kind.is_dir(), name, size));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let total = rows.len();
    rows.truncate(200);
    if rows.is_empty() { return Ok(format!("目录 {} 是空的", if raw.is_empty() { "." } else { raw })); }
    let mut out = format!("目录 {}（{} 项）：\n", if raw.is_empty() { "." } else { raw }, total);
    for (is_file, name, size) in rows {
        if is_file { out.push_str(&format!("- {} （{} 字节）\n", name, size)); }
        else { out.push_str(&format!("- {}/\n", name)); }
    }
    Ok(clip(&out, MAX_OUTPUT_CHARS))
}

fn read(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let path = resolve_inside(root, raw)?;
    let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("文件不存在：{e}"))?;
    if !meta.is_file() { return Err("这不是普通文件".into()); }
    if meta.len() > MAX_READ_BYTES { return Err("文件超过 2 MB，不能整份读取".into()); }
    let bytes = std::fs::read(&path).map_err(|e| format!("读文件失败：{e}"))?;
    let head = &bytes[..bytes.len().min(4096)];
    if head.contains(&0) { return Err("这是二进制文件，不能按文本读取".into()); }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
    let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(200).clamp(1, 400) as usize;
    let picked: Vec<&str> = lines.iter().skip(offset.saturating_sub(1)).take(limit).copied().collect();
    if picked.is_empty() && total > 0 { return Ok(format!("文件 {} 共 {} 行，没有第 {} 行起的内容", raw, total, offset)); }
    let mut out = format!("文件 {}（共 {} 行，第 {} 行起{}）：\n", raw, total, offset, if total > offset.saturating_sub(1) + limit { format!("，显示 {} 行", picked.len()) } else { String::new() });
    out.push_str(&picked.join("\n"));
    Ok(clip(&out, MAX_OUTPUT_CHARS))
}

fn write(root: &Path, args: &Value) -> Result<String, String> {
    let raw = args.get("path").and_then(Value::as_str).unwrap_or("");
    let content = args.get("content").and_then(Value::as_str).unwrap_or("");
    if raw.trim().is_empty() { return Err("要写入的文件路径不能为空".into()); }
    if content.len() > MAX_WRITE_BYTES { return Err(format!("内容超过 {} KB 上限", MAX_WRITE_BYTES / 1024)); }
    let path = resolve_inside(root, raw)?;
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir()) { return Err("目标是一个目录".into()); }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let path = resolve_inside(root, raw)?;
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("写文件失败：{e}"))?;
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(format!("已写入 {}（{} 字节）", raw, content.len()))
}

const TERMINAL_APPLETS: &[&str] = &[
    "ls","cat","head","tail","grep","egrep","fgrep","find","wc","sort","uniq","cut","tr","sed",
    "mkdir","rmdir","rm","cp","mv","touch","chmod","ln","readlink","realpath","pwd","env","date",
    "sleep","seq","stat","du","diff","cmp","sha256sum","md5sum","base64","tar","gzip","gunzip",
    "tee","xargs","printf","whoami","id","uname","truncate","mktemp","expr","basename","dirname",
    "fold","nl","rev","od","hexdump","cksum","comm","join","paste","split","tac","timeout","yes","true","false",
];

fn find_proot() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("ACUMEN_PROOT_BIN").or_else(|_| std::env::var("ACUMEN2_PROOT_BIN")) {
        let p = PathBuf::from(raw);
        if p.is_file() { return Some(p); }
    }
    if let Ok(prefix) = std::env::var("PREFIX") {
        let p = PathBuf::from(prefix).join("bin/proot");
        if p.is_file() { return Some(p); }
    }
    let fallback = PathBuf::from("/data/data/com.termux/files/usr/bin/proot");
    if fallback.is_file() { return Some(fallback); }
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
            let bytes = std::fs::read(&system).map_err(|e| format!("读取 /system/bin/toybox 失败：{e}"))?;
            std::fs::write(&toybox, bytes).map_err(|e| format!("复制 toybox 失败：{e}"))?;
            let _ = std::fs::set_permissions(&toybox, std::fs::Permissions::from_mode(0o755));
        }
        for applet in TERMINAL_APPLETS {
            let path = root.join("bin").join(applet);
            if path.exists() { continue; }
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
            if path.is_dir() { let _ = std::fs::remove_dir_all(path); }
            else { let _ = std::fs::remove_file(path); }
        }
    }
}

async fn run_terminal(ctx: &PluginContext, args: &Value) -> Result<String, String> {
    let raw_cfg = ctx.config();
    if raw_cfg.get("terminal_enabled").and_then(Value::as_bool) == Some(false) {
        return Err("终端沙箱已关闭（配置 terminal_enabled）".into());
    }
    let timeout_secs = raw_cfg.get("terminal_timeout_seconds").and_then(Value::as_u64).unwrap_or(10).clamp(3, 60);
    let command = args.get("command").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if command.is_empty() { return Err("command 不能为空".into()); }
    if command.chars().count() > 4000 { return Err("command 超过 4000 字".into()); }
    let proot = find_proot().ok_or("宿主机缺少 proot，终端沙箱不可用（拒绝无沙箱执行）")?;
    let (root, workspace) = ensure_sandbox(ctx)?;
    clean_tmp(&root);
    let mut cmd = tokio::process::Command::new(&proot);
    cmd.arg("-r").arg(&root)
        .arg("-b").arg("/system:/system")
        .arg("-b").arg("/apex:/apex")
        .arg("-b").arg(format!("{}:/work", workspace.display()))
        .arg("-b").arg(format!("{}:/tmp", root.join("tmp").display()))
        .arg("-b").arg("/dev/null:/dev/null")
        .arg("-b").arg("/dev/zero:/dev/zero")
        .arg("-b").arg("/dev/urandom:/dev/urandom")
        .arg("-w").arg("/work")
        .arg("/system/bin/sh").arg("-c").arg(&command)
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
        String::from_utf8_lossy(bytes).lines()
            .filter(|line| !line.contains("/linkerconfig/ld.config.txt") && !line.starts_with("WARNING: linker:") && !line.starts_with("linker: Warning:"))
            .collect::<Vec<_>>().join("\n")
    };
    let mut text = clean(&output.stdout);
    let err = clean(&output.stderr);
    if !err.trim().is_empty() {
        if !text.is_empty() { text.push('\n'); }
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

pub async fn execute(ctx: &PluginContext, name: &str, args: &Value) -> Result<String, String> {
    let root = workspace_root(ctx)?;
    match name {
        "list_dir" => list(&root, args),
        "read_file" => read(&root, args),
        "write_file" => write(&root, args),
        "run_terminal" => run_terminal(ctx, args).await,
        other => Err(format!("未知文件工具：{other}")),
    }
}
