//! 智能体房间的文件工具：只在 data/oai/workspace 内读写，拒绝绝对路径、.. 与符号链接。
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;
const MAX_WRITE_BYTES: usize = 256 * 1024;
const MAX_OUTPUT_CHARS: usize = 24_000;

pub fn definitions() -> Value {
    json!([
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
    ])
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

pub fn execute(ctx: &PluginContext, name: &str, args: &Value) -> Result<String, String> {
    let root = workspace_root(ctx)?;
    match name {
        "list_dir" => list(&root, args),
        "read_file" => read(&root, args),
        "write_file" => write(&root, args),
        other => Err(format!("未知文件工具：{other}")),
    }
}
