#![allow(dead_code)]
use crate::config::{BotConfig, ChannelPolicy, GlobalFilter, HostConfig};
use crate::db::Db;
use crate::instance::Instance;
use crate::pkg;
use crate::util::{atomic_write, copy_tree, ensure_dir, now_secs, random_hex, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PLUGIN_PACKAGES: &[&str] = &[
    "echo",
    "repeater",
    "ai_news",
    "help",
    "gles",
    "welcome",
    "keyword_guard",
    "anti_recall",
    "stats",
    "channel_info",
    "group_title",
    "essence",
    "sticker",
    "recall",
    "autoreply",
    "live_remind",
    "media",
    "image_split",
    "gif",
    "lurker",
    "wordcloud",
    "qr_scan",
    "markdown",
    "webshot",
    "video_parse",
    "song",
    "oai",
    "ambient",
];
// V1 内置系统模块：在 V3 已内化为宿主事件过滤、CLI/控制台配置通道、控制台、宿主日志、消息库与更新器，不再作为插件包存在。
const SYSTEM_MODULES: &[&str] = &[
    "meta_filter",
    "ctl",
    "console",
    "logger",
    "recorder",
    "restart",
];
const HOST_KEYS: &[&str] = &[
    "command_prefix",
    "browser_path",
    "global_filter",
    "bots",
    "channels",
    "instance_name",
    "console",
    "update",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeaturePlan {
    pub id: String,
    pub old_enabled: bool,
    pub v2_package: Option<String>,
    pub status: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DirSummary {
    pub name: String,
    pub files: u64,
    pub bytes: u64,
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MigratePlan {
    pub plan_id: String,
    pub created_at: i64,
    pub from: String,
    pub config_sha256: String,
    pub config_size: u64,
    pub data_summary: Vec<DirSummary>,
    pub top_files: Vec<String>,
    pub db: Option<Value>,
    pub features: Vec<FeaturePlan>,
    pub conflicts: Vec<String>,
    pub space_required: u64,
    pub space_available: u64,
    pub v2_packages_present: Vec<String>,
    pub v2_packages_missing: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

pub(crate) fn collect_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, u64, u64)>,
) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .to_string();
            let mtime = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            out.push((rel, meta.len(), mtime));
        }
    }
    Ok(())
}

pub(crate) fn dir_digest(dir: &Path, content: bool) -> Result<(u64, u64, String), String> {
    if !dir.exists() {
        return Ok((0, 0, String::new()));
    }
    let mut files = Vec::new();
    collect_files(dir, dir, &mut files).map_err(|e| e.to_string())?;
    let mut acc = Vec::new();
    let mut total = 0u64;
    for (rel, size, mtime) in &files {
        total += size;
        if content {
            let bytes = std::fs::read(dir.join(rel)).map_err(|e| e.to_string())?;
            acc.extend_from_slice(rel.as_bytes());
            acc.extend_from_slice(&bytes);
        } else {
            acc.extend_from_slice(format!("{rel}|{size}|{mtime}\n").as_bytes());
        }
    }
    Ok((files.len() as u64, total, sha256_hex(&acc)))
}

pub(crate) fn dir_summary(dir: &Path, name: &str, content: bool) -> Result<DirSummary, String> {
    let (files, bytes, digest) = dir_digest(dir, content)?;
    Ok(DirSummary {
        name: name.to_string(),
        files,
        bytes,
        digest,
    })
}

pub(crate) fn free_bytes(path: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let Ok(cpath) = CString::new(path.to_string_lossy().as_bytes()) else {
            return 0;
        };
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) } == 0 {
            return (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
        }
        0
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        0
    }
}

pub(crate) fn processes_under(root: &Path) -> Vec<u32> {
    let prefix = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let prefix = prefix.to_string_lossy().to_string();
    let mut pids = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return pids;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        if pid == std::process::id() {
            continue;
        }
        if let Ok(exe) = std::fs::read_link(entry.path().join("exe")) {
            let exe = exe.to_string_lossy().replace(" (deleted)", "");
            if exe.starts_with(&prefix) {
                pids.push(pid);
            }
        }
    }
    pids
}

fn strings_from_toml(v: Option<&toml::Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push_str = |s: &str, out: &mut Vec<String>| {
        for part in s.split([',', '，', ';', '；', '\n', '\t', ' ']) {
            let t = part.trim();
            if !t.is_empty() && !out.iter().any(|x| x == t) {
                out.push(t.to_string());
            }
        }
    };
    match v {
        Some(toml::Value::String(s)) => push_str(s, &mut out),
        Some(toml::Value::Integer(n)) => out.push(n.to_string()),
        Some(toml::Value::Array(items)) => {
            for item in items {
                match item {
                    toml::Value::String(s) => push_str(s, &mut out),
                    toml::Value::Integer(n) => {
                        let t = n.to_string();
                        if !out.contains(&t) {
                            out.push(t);
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    out
}

fn norm_platform(p: &str) -> String {
    match p.trim().to_ascii_lowercase().as_str() {
        "qq" => "red".into(),
        "wx" => "wechat".into(),
        other => other.to_string(),
    }
}

fn is_target_kind(k: &str) -> bool {
    matches!(
        k.trim().to_ascii_lowercase().as_str(),
        "group" | "user" | "private"
    )
}

/// 将 V1 目标写法统一转为 V3 显式目标字符串：platform:group:ID 或 platform:private:ID（可带 |login_id）。
/// group:ID / user:ID / private:ID 均支持；user:/private: 表示私聊；wxid_/gh_ 自动识别为微信私聊；
/// @chatroom 识别为微信群；未写类型的裸值按 default_kind（推送目标默认群号）。
pub(crate) fn normalize_target_string(
    raw: &str,
    default_platform: &str,
    default_kind: &str,
) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (body_raw, login_part) = match raw.rsplit_once('|') {
        Some((h, t)) if !t.trim().is_empty() => (h.trim(), t.trim()),
        _ => (raw, ""),
    };
    let parts: Vec<&str> = body_raw.splitn(3, ':').collect();
    let (mut plat, mut kind, mut ch) = match parts.as_slice() {
        [p, k, id] if is_target_kind(k) => {
            let kind = if k.trim().eq_ignore_ascii_case("group") {
                "group"
            } else {
                "private"
            };
            (norm_platform(p), kind.to_string(), id.trim().to_string())
        }
        [k, id] if is_target_kind(k) => {
            let kind = if k.trim().eq_ignore_ascii_case("group") {
                "group"
            } else {
                "private"
            };
            (
                norm_platform(default_platform),
                kind.to_string(),
                id.trim().to_string(),
            )
        }
        [p, id]
            if matches!(
                p.trim().to_ascii_lowercase().as_str(),
                "red" | "qq" | "wechat" | "wx"
            ) && !id.contains(':') =>
        {
            (
                norm_platform(p),
                default_kind.to_string(),
                id.trim().to_string(),
            )
        }
        _ => (
            norm_platform(default_platform),
            default_kind.to_string(),
            body_raw.trim().to_string(),
        ),
    };
    if kind == "private" {
        if let Some(rest) = ch.strip_prefix("private:") {
            ch = rest.trim().to_string();
        }
        if let Some(rest) = ch.strip_prefix("user:") {
            ch = rest.trim().to_string();
        }
    } else if let Some(rest) = ch.strip_prefix("group:") {
        ch = rest.trim().to_string();
    }
    if ch.ends_with("@chatroom") {
        kind = "group".into();
        plat = "wechat".into();
    } else if ch.starts_with("wxid_") || ch.starts_with("gh_") {
        kind = "private".into();
        plat = "wechat".into();
    }
    if plat.is_empty() {
        plat = "red".into();
    }
    if ch.is_empty() || ch.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if login_part.is_empty() {
        Some(format!("{plat}:{kind}:{ch}"))
    } else {
        Some(format!("{plat}:{kind}:{ch}|{login_part}"))
    }
}

fn normalize_many(
    v: Option<&toml::Value>,
    default_platform: &str,
    default_kind: &str,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in strings_from_toml(v) {
        if let Some(norm) = normalize_target_string(&raw, default_platform, default_kind)
            && !out.contains(&norm)
        {
            out.push(norm);
        }
    }
    out
}

fn toml_str_array(items: Vec<String>) -> toml::Value {
    toml::Value::Array(items.into_iter().map(toml::Value::String).collect())
}

fn convert_plugin_targets(
    key: &str,
    table: &mut toml::Table,
    channels: &std::collections::HashMap<String, ChannelPolicy>,
    notes: &mut Vec<String>,
) {
    let default_platform = table
        .get("platform")
        .and_then(toml::Value::as_str)
        .map(norm_platform)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "red".into());
    match key {
        "anti_recall" => {
            let mut merged = normalize_many(table.get("target"), &default_platform, "group");
            for t in normalize_many(table.get("targets"), &default_platform, "group") {
                if !merged.contains(&t) {
                    merged.push(t);
                }
            }
            table.insert("targets".into(), toml_str_array(merged.clone()));
            table.insert("target".into(), toml::Value::String(String::new()));
            let mut exclude = strings_from_toml(table.get("exclude_users"));
            for u in strings_from_toml(table.get("ignore_users")) {
                if !exclude.contains(&u) {
                    exclude.push(u);
                }
            }
            if !exclude.is_empty() {
                table.insert("exclude_users".into(), toml_str_array(exclude));
            }
            notes.push(format!(
                "防撤回目标已转换 {} 个为显式 targets（空则默认发号主私聊）",
                merged.len()
            ));
        }
        "ai_news" => {
            let mut merged: Vec<String> = Vec::new();
            for s in normalize_many(table.get("groups"), &default_platform, "group") {
                if !merged.contains(&s) {
                    merged.push(s);
                }
            }
            for s in normalize_many(table.get("private_users"), &default_platform, "private") {
                if !merged.contains(&s) {
                    merged.push(s);
                }
            }
            for s in normalize_many(table.get("targets"), &default_platform, "group") {
                if !merged.contains(&s) {
                    merged.push(s);
                }
            }
            for s in normalize_many(table.get("target"), &default_platform, "group") {
                if !merged.contains(&s) {
                    merged.push(s);
                }
            }
            let count = merged.len();
            table.insert("targets".into(), toml_str_array(merged));
            table.insert("groups".into(), toml_str_array(Vec::new()));
            table.insert("private_users".into(), toml_str_array(Vec::new()));
            table.insert("target".into(), toml::Value::String(String::new()));
            notes.push(format!(
                "AI 资讯 groups/private_users/target 已合并去重为 {} 个显式 targets",
                count
            ));
        }
        "stats" => {
            let mut merged = normalize_many(table.get("targets"), &default_platform, "group");
            for s in normalize_many(table.get("target"), &default_platform, "group") {
                if !merged.contains(&s) {
                    merged.push(s);
                }
            }
            if merged.is_empty() {
                if let Some(ch) = channels.get("stats") {
                    for w in &ch.white {
                        if let Some(norm) = normalize_target_string(w, &default_platform, "group")
                            && !merged.contains(&norm)
                        {
                            merged.push(norm);
                        }
                    }
                }
                if !merged.is_empty() {
                    notes.push(
                        "统计推送目标为空，已将旧 channels.stats 白名单群号填入 stats.targets"
                            .into(),
                    );
                }
            }
            if !merged.is_empty() || table.contains_key("targets") || table.contains_key("target") {
                table.insert("targets".into(), toml_str_array(merged));
            }
            table.remove("target");
        }
        _ => {}
    }
}

fn field_value_valid(field: &acumen_proto::ConfigField, value: &serde_json::Value) -> bool {
    let type_ok = match field.kind.as_str() {
        "bool" => value.is_boolean(),
        "int" => value.is_i64() || value.is_u64(),
        "float" => value.is_number(),
        "string" | "secret" | "text" => value.is_string(),
        "enum" => value
            .as_str()
            .is_some_and(|s| field.choices.is_empty() || field.choices.iter().any(|c| c == s)),
        "list" => value.is_array(),
        "table" => value.is_object(),
        _ => true,
    };
    if !type_ok {
        return false;
    }
    if let Some(n) = value.as_f64() {
        if let Some(min) = field.min
            && n < min
        {
            return false;
        }
        if let Some(max) = field.max
            && n > max
        {
            return false;
        }
    }
    true
}

/// 旧版配置里可能有新版已删除或类型已变化的字段：删除会让当前校验失败的旧值，其余未知键原样保留。
fn sanitize_plugin_table(
    instance: &Instance,
    feature: &str,
    table: &mut toml::Table,
    warnings: &mut Vec<String>,
) {
    let Ok(state) = crate::pkg::InstalledState::load(instance) else {
        return;
    };
    let Some(pkg) = state
        .packages
        .values()
        .find(|pkg| pkg.manifest.feature_ids().iter().any(|id| id == feature))
    else {
        return;
    };
    let Ok(serde_json::Value::Object(json_table)) =
        serde_json::to_value(toml::Value::Table(table.clone()))
    else {
        return;
    };
    let mut drop_keys = Vec::new();
    for field in &pkg.manifest.config {
        let Some(value) = json_table.get(&field.key) else {
            continue;
        };
        if !field_value_valid(field, value) {
            drop_keys.push(field.key.clone());
        }
    }
    for key in drop_keys {
        if table.remove(&key).is_some() {
            warnings.push(format!(
                "插件 [{feature}] 的旧字段 {key} 与当前版本不兼容，已跳过并使用新默认值"
            ));
        }
    }
}

pub fn plan(instance: &Instance, from: &Path) -> Result<MigratePlan, String> {
    let from_abs = from
        .canonicalize()
        .map_err(|e| format!("旧实例目录 {} 无法访问: {e}", from.display()))?;
    let target_abs = instance
        .root
        .canonicalize()
        .unwrap_or_else(|_| instance.root.clone());
    if from_abs == target_abs {
        return Err("源实例与目标实例不能相同".into());
    }
    let config_path = from_abs.join("config.toml");
    let config_text =
        std::fs::read_to_string(&config_path).map_err(|e| format!("读取旧配置失败: {e}"))?;
    let config_sha256 = sha256_hex(config_text.as_bytes());
    let table: toml::Table =
        toml::from_str(&config_text).map_err(|e| format!("旧配置解析失败，拒绝迁移：{e}"))?;
    let mut conflicts = Vec::new();
    let mut warnings = Vec::new();
    let mut features = Vec::new();
    let mut builtin_found: Vec<String> = Vec::new();
    let mut unknown_tables: Vec<String> = Vec::new();
    for (key, value) in &table {
        if HOST_KEYS.contains(&key.as_str()) && !SYSTEM_MODULES.contains(&key.as_str()) {
            continue;
        }
        let Some(section) = value.as_table() else {
            warnings.push(format!(
                "顶层非表配置 {key} 未写入插件表，已保留在迁移备份 old_config.toml 中"
            ));
            continue;
        };
        let old_enabled = section
            .get("enabled")
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        if PLUGIN_PACKAGES.contains(&key.as_str()) {
            features.push(FeaturePlan {
                id: key.clone(),
                old_enabled,
                v2_package: Some(key.clone()),
                status: "migrated".into(),
                notes: vec![format!(
                    "映射到 [plugins.{key}]，推送目标按 V3 插件格式转换"
                )],
            });
        } else if SYSTEM_MODULES.contains(&key.as_str()) {
            builtin_found.push(key.clone());
            features.push(FeaturePlan {
                id: key.clone(),
                old_enabled,
                v2_package: None,
                status: "builtin".into(),
                notes: vec![
                    "该模块已内化为 V3 宿主/控制台/CLI 能力，不写入插件表；原配置已备份供核对"
                        .into(),
                ],
            });
        } else {
            unknown_tables.push(key.clone());
            features.push(FeaturePlan {
                id: key.clone(),
                old_enabled,
                v2_package: None,
                status: "preserved_unmigrated".into(),
                notes: vec!["没有同名官方插件包，未写入 [plugins]；原配置已备份供核对".into()],
            });
        }
    }
    if !builtin_found.is_empty() {
        warnings.push(format!(
            "旧系统模块 {} 已内化为知微的宿主/控制台/CLI 功能，不会生成垃圾插件配置节",
            builtin_found.join("、")
        ));
    }
    for name in &unknown_tables {
        warnings.push(format!("配置节 [{}] 没有对应的官方插件包，未写入插件配置；原文已完整保存在迁移目录 old_config.toml", name));
    }
    for key in PLUGIN_PACKAGES {
        if matches!(*key, "anti_recall" | "ai_news" | "stats") {
            continue;
        }
        if let Some(t) = table.get(*key).and_then(toml::Value::as_table) {
            let present: Vec<&str> = ["target", "targets", "groups", "private_users"]
                .iter()
                .filter(|k| {
                    t.get(**k).is_some_and(|v| {
                        v.as_str().is_some_and(|s| !s.trim().is_empty())
                            || v.as_array().is_some_and(|a| !a.is_empty())
                    })
                })
                .copied()
                .collect();
            if !present.is_empty() {
                warnings.push(format!(
                    "插件 [{}] 含 {} 配置，已原样保留，请迁移后在控制台对应插件页核对目标格式",
                    key,
                    present.join("/")
                ));
            }
        }
    }

    let existing_bots = HostConfig::load(&instance.config_path())
        .map(|c| c.bots)
        .unwrap_or_default();
    if let Some(bots) = table.get("bots").and_then(toml::Value::as_array) {
        for (i, bot) in bots.iter().enumerate() {
            let Some(t) = bot.as_table() else { continue };
            let url = t.get("url").and_then(toml::Value::as_str).unwrap_or("");
            let protocol = t
                .get("protocol")
                .and_then(toml::Value::as_str)
                .unwrap_or("satori");
            if protocol == "satori" && url.trim().is_empty() {
                let module = t.get("module").and_then(toml::Value::as_str).unwrap_or("");
                if crate::satori_module::known_module(module).is_none() {
                    let guessed = infer_bot_url(module, "", &existing_bots, i);
                    conflicts.push(format!("bots[{i}]（模块 {module}）未写 url，已按本机模块默认/现有连接推断为 {guessed}，请核对实现端地址与令牌"));
                }
            }
        }
    }
    if let Some(channels) = table.get("channels").and_then(toml::Value::as_table) {
        for (name, value) in channels {
            if !value.is_table() {
                conflicts.push(format!("旧 [channels.{name}] 不是表结构，已备份原文未映射"));
            }
        }
    }
    let data_dir = from_abs.join("data");
    let mut data_summary = Vec::new();
    let mut top_files = Vec::new();
    if data_dir.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(&data_dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                data_summary.push(dir_summary(&path, &name, false)?);
            } else if path.is_file() {
                top_files.push(format!(
                    "{name}:{}",
                    entry.metadata().map(|m| m.len()).unwrap_or(0)
                ));
            }
        }
    }
    let db_path = data_dir.join("bot.db");
    let db = if db_path.exists() {
        let size = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        let wal = std::fs::metadata(data_dir.join("bot.db-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
        let shm = std::fs::metadata(data_dir.join("bot.db-shm"))
            .map(|m| m.len())
            .unwrap_or(0);
        let records = Db::open_readonly(&db_path)
            .ok()
            .and_then(|d| d.query("SELECT COUNT(*) FROM message_records", &[]).ok())
            .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()));
        Some(
            json!({"path": db_path, "size": size, "wal": wal, "shm": shm, "backup": "sqlite3_backup_api", "message_records": records}),
        )
    } else {
        None
    };
    let v3_state = pkg::InstalledState::load(instance).unwrap_or_default();
    let mut present = Vec::new();
    let mut missing = Vec::new();
    for pkg_id in PLUGIN_PACKAGES {
        if v3_state.packages.contains_key(*pkg_id) || v3_state.package_for_feature(pkg_id).is_some()
        {
            present.push(pkg_id.to_string());
        } else {
            missing.push(pkg_id.to_string());
        }
    }
    let mut space_required = config_text.len() as u64 + 8 * 1024 * 1024;
    for d in &data_summary {
        space_required += d.bytes;
    }
    if let Some(db) = &db {
        let sz = db["size"].as_u64().unwrap_or(0);
        space_required += sz * 2 + db["wal"].as_u64().unwrap_or(0);
    }
    let space_available = free_bytes(&instance.root);
    if space_available > 0 && space_available < space_required {
        conflicts.push(format!(
            "磁盘空间不足：需要约 {space_required} 字节，可用 {space_available} 字节"
        ));
    }
    let summary_digest = sha256_hex(
        format!(
            "v3m1|{}|{}|{:?}|{:?}",
            from_abs.display(),
            config_sha256,
            data_summary,
            top_files
        )
        .as_bytes(),
    );
    let plan_id = summary_digest[..16].to_string();
    let plan = MigratePlan {
        plan_id: plan_id.clone(),
        created_at: now_secs(),
        from: from_abs.to_string_lossy().to_string(),
        config_sha256,
        config_size: config_text.len() as u64,
        data_summary,
        top_files,
        db,
        features,
        conflicts,
        space_required,
        space_available,
        v2_packages_present: present,
        v2_packages_missing: missing,
        warnings,
    };
    let plans_dir = instance.migration_dir().join("plans");
    ensure_dir(&plans_dir).map_err(|e| e.to_string())?;
    atomic_write(
        &plans_dir.join(format!("{plan_id}.json")),
        serde_json::to_string_pretty(&plan)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    Ok(plan)
}

fn infer_bot_url(module: &str, explicit: &str, existing: &[BotConfig], idx: usize) -> String {
    if !explicit.trim().is_empty() {
        return explicit.trim().to_string();
    }
    if crate::satori_module::known_module(module).is_some() {
        return String::new();
    }
    if let Some(found) = existing.iter().find(|b| {
        (!module.is_empty() && b.module.as_deref() == Some(module))
            || (!module.is_empty() && b.id == module)
    }) && !found.url.trim().is_empty()
    {
        return found.url.clone();
    }
    if let Some(found) = existing.get(idx).filter(|b| {
        !b.url.trim().is_empty()
            && (module.is_empty() || b.module.as_deref() == Some(module) || b.module.is_none())
    }) {
        return found.url.clone();
    }
    let m = module.to_ascii_lowercase();
    if m.contains("satori_wx") || m == "wx" || m.contains("wechat") {
        "http://127.0.0.1:5601".into()
    } else if m.contains("satori_qq") || m == "qq" {
        "http://127.0.0.1:3001".into()
    } else {
        String::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct MigrationState {
    plan_id: String,
    status: String,
    from: String,
    applied_at: i64,
    plan_dir: String,
    pre_migration_dir: String,
    baseline_messages: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    error: String,
    #[serde(default)]
    discard_old: bool,
}

fn state_file(instance: &Instance) -> PathBuf {
    instance.state_dir().join("migration.json")
}

fn write_state(instance: &Instance, state: &MigrationState) -> Result<(), String> {
    ensure_dir(&instance.state_dir()).map_err(|e| e.to_string())?;
    atomic_write(
        &state_file(instance),
        serde_json::to_string_pretty(state)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())
}

fn migration_dir(instance: &Instance, plan_id: &str) -> PathBuf {
    instance.migration_dir().join(plan_id)
}

fn read_state(instance: &Instance) -> Option<MigrationState> {
    std::fs::read_to_string(state_file(instance))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

pub fn apply(instance: &Instance, plan_id: &str, stop_old: bool) -> Result<Value, String> {
    let _lock = instance.lock()?;
    let plans_dir = instance.migration_dir().join("plans");
    let plan_path = plans_dir.join(format!("{plan_id}.json"));
    let plan: MigratePlan = serde_json::from_str(
        &std::fs::read_to_string(&plan_path).map_err(|e| format!("找不到计划 {plan_id}: {e}"))?,
    )
    .map_err(|e| format!("计划文件损坏: {e}"))?;
    if let Some(state) = read_state(instance)
        && state.plan_id == plan.plan_id
        && state.status == "applied"
    {
        return Ok(
            json!({"ok": true, "already_applied": true, "plan_id": plan.plan_id, "report_dir": state.plan_dir}),
        );
    }
    let from = PathBuf::from(&plan.from);
    let config_text = std::fs::read_to_string(from.join("config.toml"))
        .map_err(|e| format!("读取旧配置失败: {e}"))?;
    if sha256_hex(config_text.as_bytes()) != plan.config_sha256 {
        return Err("源实例 config.toml 在预览后发生变化，请重新执行 --plan".into());
    }
    for d in &plan.data_summary {
        let (_, _, now_digest) = dir_digest(&from.join("data").join(&d.name), false)?;
        if now_digest != d.digest {
            return Err(format!(
                "源实例 data/{} 在预览后发生变化，请重新执行 --plan",
                d.name
            ));
        }
    }
    let pids = processes_under(&from);
    if !pids.is_empty() {
        if !stop_old {
            return Err(format!(
                "旧实例仍在运行（PID {pids:?}）；确认停写后再加 --stop-old 重试"
            ));
        }
        for pid in &pids {
            #[cfg(unix)]
            unsafe {
                libc::kill(*pid as libc::pid_t, libc::SIGTERM);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let left = processes_under(&from);
        if !left.is_empty() {
            return Err(format!("旧实例进程仍在（PID {left:?}），拒绝继续"));
        }
    }

    let native_count_before = {
        let p = instance.db_path();
        if p.exists() {
            Db::open_readonly(&p)
                .and_then(|d| d.query("SELECT COUNT(*) FROM messages WHERE event_id NOT LIKE 'hist:%' AND event_id NOT LIKE 'legacy:%'", &[]))
                .ok()
                .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
                .unwrap_or(0)
        } else {
            0
        }
    };

    let discard_old = std::env::var("ACUMEN_MIGRATE_DISCARD_OLD").as_deref() == Ok("1");
    let plan_dir = migration_dir(instance, &plan.plan_id);
    ensure_dir(&plan_dir).map_err(|e| e.to_string())?;
    let pre_dir = if discard_old {
        PathBuf::new()
    } else {
        let pre_dir = instance.backups_dir().join(format!(
            "pre-migration-{}-{}-{}",
            plan.plan_id,
            now_secs(),
            random_hex(4)
        ));
        ensure_dir(&pre_dir).map_err(|e| e.to_string())?;
        let items: Vec<(&str, PathBuf)> = vec![
            ("config.toml", instance.config_path()),
            ("state", instance.state_dir()),
            ("data", instance.data_dir()),
            ("packages", instance.packages_dir()),
            ("resources", instance.root.join("resources")),
            ("trust", instance.root.join("trust")),
        ];
        for (name, path) in &items {
            if path.exists() {
                if path.is_dir() {
                    copy_tree(path, &pre_dir.join(name))
                        .map_err(|e| format!("备份 {name} 失败: {e}"))?;
                } else {
                    std::fs::copy(path, pre_dir.join(name))
                        .map_err(|e| format!("备份 {name} 失败: {e}"))?;
                }
            }
        }
        atomic_write(
            &pre_dir.join(".backup-complete"),
            now_secs().to_string().as_bytes(),
            0o600,
        )
        .map_err(|e| e.to_string())?;
        pre_dir
    };
    atomic_write(
        &plan_dir.join("old_config.toml"),
        config_text.as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    {
        let mut files = Vec::new();
        if from.join("data").exists() {
            collect_files(&from.join("data"), &from.join("data"), &mut files)
                .map_err(|e| e.to_string())?;
        }
        atomic_write(
            &plan_dir.join("old_data_listing.txt"),
            format!("{files:?}").as_bytes(),
            0o600,
        )
        .map_err(|e| e.to_string())?;
    }

    let mut state = MigrationState {
        plan_id: plan.plan_id.clone(),
        status: "applying".into(),
        from: plan.from.clone(),
        applied_at: now_secs(),
        plan_dir: plan_dir.to_string_lossy().to_string(),
        pre_migration_dir: pre_dir.to_string_lossy().to_string(),
        baseline_messages: native_count_before,
        error: String::new(),
        discard_old,
    };
    write_state(instance, &state)?;

    let core: Result<Value, String> = (|| {
        let old_table: toml::Table =
            toml::from_str(&config_text).map_err(|e| format!("旧配置解析失败: {e}"))?;
        let old_data = from.join("data");
        let legacy_data = instance.data_dir().join("legacy");
        if !discard_old {
            ensure_dir(&legacy_data).map_err(|e| e.to_string())?;
        }

        for summary in &plan.data_summary {
            let src = old_data.join(&summary.name);
            if !src.is_dir() {
                continue;
            }
            if !discard_old {
                let dst = legacy_data.join(&summary.name);
                copy_tree(&src, &dst).map_err(|e| format!("备份目录 {}: {e}", summary.name))?;
            }
            if PLUGIN_PACKAGES.contains(&summary.name.as_str()) {
                let plugin_dst = instance.plugin_data_dir(&summary.name);
                copy_tree(&src, &plugin_dst)
                    .map_err(|e| format!("迁移插件数据 {}: {e}", summary.name))?;
            }
        }
        if !discard_old && old_data.is_dir() {
            let root_copy = legacy_data.join("root");
            if let Ok(entries) = std::fs::read_dir(&old_data) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with("bot.db") {
                        continue;
                    }
                    if entry.path().is_file() {
                        ensure_dir(&root_copy).map_err(|e| e.to_string())?;
                        std::fs::copy(entry.path(), root_copy.join(&name))
                            .map_err(|e| e.to_string())?;
                    }
                }
            }
        }

        let legacy_db_staged = legacy_data.join("bot.db");
        let mut history_import: Option<Value> = None;
        let mut history_archive: Option<Value> = None;
        let old_bot_db = old_data.join("bot.db");
        if old_bot_db.exists() {
            let import_db = if discard_old {
                // 一次性迁移不保留旧版备份：直接从只读源库导入，避免再复制一份大库。
                old_bot_db.clone()
            } else {
                for suffix in ["", "-wal", "-shm"] {
                    let p = PathBuf::from(format!("{}{}", legacy_db_staged.to_string_lossy(), suffix));
                    if p.exists() {
                        std::fs::remove_file(&p).map_err(|e| e.to_string())?;
                    }
                }
                let src = Db::open_readonly(&old_bot_db)?;
                src.backup_to(&legacy_db_staged)?;
                drop(src);
                legacy_db_staged.clone()
            };

            // 把旧库 message_records 与日聚合承接到目标 acumen.db，核验通过后归档（或按一次性模式直接丢弃源目录）。
            let imp_args = vec![
                "--file".to_string(),
                import_db.to_string_lossy().to_string(),
                "--batch".to_string(),
                "50000".to_string(),
            ];
            let imp = crate::history::import(instance, &imp_args)?;
            if !imp
                .get("complete")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                return Err(format!("历史记录导入未完成: {imp}"));
            }
            let ver = crate::history::verify_file(instance, import_db.clone())?;
            if ver.get("ok").and_then(Value::as_bool) != Some(true) {
                return Err(format!("历史导入校验未通过: {ver}"));
            }
            if discard_old {
                history_archive = Some(json!({"archived": false, "discarded": true}));
            } else {
                let arch = crate::history::archive_file(instance, &legacy_db_staged, None)?;
                history_archive = Some(arch);
            }
            history_import = Some(imp);
        }

        let mut cfg = HostConfig::load(&instance.config_path()).unwrap_or_default();
        let existing_bots = cfg.bots.clone();
        if let Some(prefixes_raw) = old_table.get("command_prefix") {
            let prefixes = strings_from_toml(Some(prefixes_raw));
            if !prefixes.is_empty() {
                cfg.command_prefix = prefixes;
            }
        }
        if let Some(gf) = old_table
            .get("global_filter")
            .and_then(toml::Value::as_table)
        {
            cfg.global_filter = GlobalFilter {
                enable_blacklist: gf
                    .get("enable_blacklist")
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false),
                blacklist: strings_from_toml(gf.get("blacklist")),
                enable_whitelist: gf
                    .get("enable_whitelist")
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false),
                whitelist: strings_from_toml(gf.get("whitelist")),
            };
        }
        if let Some(name) = old_table
            .get("instance_name")
            .and_then(toml::Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            cfg.instance_name = name.to_string();
        }
        if let Some(bp) = old_table.get("browser_path") {
            cfg.extra.insert("browser_path".into(), bp.clone());
        }
        if let Some(channels) = old_table.get("channels").and_then(toml::Value::as_table) {
            let mut map = std::collections::HashMap::new();
            for (name, value) in channels {
                let Some(t) = value.as_table() else { continue };
                map.insert(
                    name.clone(),
                    ChannelPolicy {
                        white: strings_from_toml(t.get("white")),
                        black: strings_from_toml(t.get("black")),
                    },
                );
            }
            cfg.channels = map;
        }
        if let Some(bots) = old_table.get("bots").and_then(toml::Value::as_array) {
            let mut mapped = Vec::new();
            for (i, bot) in bots.iter().enumerate() {
                let Some(t) = bot.as_table() else { continue };
                let module = t
                    .get("module")
                    .and_then(toml::Value::as_str)
                    .map(str::to_string);
                let id = t
                    .get("id")
                    .and_then(toml::Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .or_else(|| module.clone())
                    .unwrap_or_else(|| format!("bot-{i}"));
                let url_explicit = t.get("url").and_then(toml::Value::as_str).unwrap_or("");
                let url = infer_bot_url(
                    module.as_deref().unwrap_or(""),
                    url_explicit,
                    &existing_bots,
                    i,
                );
                let token = t
                    .get("token")
                    .or_else(|| t.get("access_token"))
                    .and_then(toml::Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        existing_bots
                            .iter()
                            .find(|b| (module.is_some() && b.module == module) || b.id == id)
                            .map(|b| b.token.clone())
                            .filter(|s| !s.is_empty())
                    })
                    .unwrap_or_default();
                mapped.push(BotConfig {
                    id,
                    enabled: t
                        .get("enabled")
                        .and_then(toml::Value::as_bool)
                        .unwrap_or(true),
                    protocol: t
                        .get("protocol")
                        .and_then(toml::Value::as_str)
                        .unwrap_or("satori")
                        .to_string(),
                    url,
                    token,
                    module,
                });
            }
            cfg.bots = mapped;
        }

        let mut target_notes = Vec::new();
        for (key, value) in &old_table {
            if HOST_KEYS.contains(&key.as_str()) {
                continue;
            }
            if !PLUGIN_PACKAGES.contains(&key.as_str()) {
                continue;
            }
            if let Some(section) = value.as_table() {
                let mut t = section.clone();
                convert_plugin_targets(key, &mut t, &cfg.channels, &mut target_notes);
                sanitize_plugin_table(instance, key, &mut t, &mut target_notes);
                cfg.plugins.insert(key.clone(), toml::Value::Table(t));
            }
        }
        for sys in SYSTEM_MODULES {
            cfg.plugins.remove(*sys);
        }
        cfg.extra.remove("legacy_bots_raw");
        cfg.extra.remove("legacy_migration");
        cfg.save(&instance.config_path())?;

        let mut warnings = plan.warnings.clone();
        for w in &plan.conflicts {
            warnings.push(w.clone());
        }
        let report = json!({
            "plan_id": plan.plan_id,
            "status": "applied",
            "from": plan.from,
            "config_sha256": plan.config_sha256,
            "history_import": history_import,
            "history_archive": history_archive,
            "copied_data_dirs": plan.data_summary.iter().map(|d| json!({"name": d.name, "files": d.files, "bytes": d.bytes})).collect::<Vec<_>>(),
            "features": plan.features,
            "warnings": warnings,
            "target_conversions": target_notes,
            "v3_packages_present": plan.v2_packages_present,
            "v3_packages_missing": plan.v2_packages_missing,
            "pre_migration_backup": state.pre_migration_dir,
            "baseline_messages": state.baseline_messages,
        });
        state.status = "applied".into();
        state.applied_at = now_secs();
        write_state(instance, &state)?;
        atomic_write(
            &plan_dir.join("report.json"),
            serde_json::to_string_pretty(&report)
                .unwrap_or_default()
                .as_bytes(),
            0o600,
        )
        .map_err(|e| e.to_string())?;
        Ok(json!({"ok": true, "already_applied": false, "state": state, "report": report}))
    })();

    match core {
        Ok(v) => Ok(v),
        Err(e) => {
            state.status = "apply_failed".into();
            state.error = e.clone();
            let _ = write_state(instance, &state);
            Err(e)
        }
    }
}

pub fn verify(instance: &Instance) -> Result<Value, String> {
    let state = read_state(instance).ok_or("该实例没有已执行的迁移记录")?;
    if state.status != "applied" {
        return Ok(
            json!({"ok": false, "plan_id": state.plan_id, "status": state.status, "error": format!("迁移状态为 {}，尚未成功完成，可执行回退", state.status)}),
        );
    }
    let plan_path = instance
        .migration_dir()
        .join("plans")
        .join(format!("{}.json", state.plan_id));
    let plan: MigratePlan =
        serde_json::from_str(&std::fs::read_to_string(&plan_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let plan_dir = PathBuf::from(&state.plan_dir);
    let mut checks = Vec::new();
    let mut push = |name: &str, ok: bool, detail: String| {
        checks.push(json!({"name": name, "ok": ok, "detail": detail}))
    };
    let old_cfg = std::fs::read(plan_dir.join("old_config.toml")).unwrap_or_default();
    push(
        "old_config_backup",
        sha256_hex(&old_cfg) == plan.config_sha256,
        format!("{} bytes", old_cfg.len()),
    );
    let new_cfg = HostConfig::load(&instance.config_path());
    push(
        "new_config_parse",
        new_cfg.is_ok(),
        new_cfg.err().unwrap_or_else(|| "ok".into()),
    );
    if let Ok(cfg) = HostConfig::load(&instance.config_path()) {
        for sys in SYSTEM_MODULES {
            if cfg.plugins.contains_key(*sys) {
                push(
                    &format!("no_builtin_plugin_section:{sys}"),
                    false,
                    format!("系统模块 {sys} 不应出现在 plugins 表"),
                );
            }
        }
    }
    if plan.db.is_some() && state.discard_old {
        let source = PathBuf::from(&plan.from).join("data/bot.db");
        let ok = if source.exists() {
            crate::history::verify_file(instance, source)
                .ok()
                .and_then(|v| v.get("ok").and_then(Value::as_bool))
                .unwrap_or(false)
        } else {
            true
        };
        push(
            "sqlite_backup",
            ok,
            "一次性迁移：历史已直接导入并核验，旧库随旧实例清理".into(),
        );
    } else if plan.db.is_some() {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(instance.backups_dir().join("history-archive")) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("bot") && n.ends_with(".db"))
                {
                    candidates.push(p);
                }
            }
        }
        candidates.sort_by_key(|p| {
            std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok())
        });
        let staged = instance.data_dir().join("legacy/bot.db");
        if staged.exists() {
            candidates.insert(0, staged);
        }
        let mut ok = false;
        let mut detail = "未找到迁移后的历史库备份".to_string();
        for cand in &candidates {
            if let Ok(d) = Db::open_readonly(cand)
                && d.query("SELECT COUNT(*) FROM sqlite_master", &[]).is_ok()
            {
                let has_records = d.query("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='message_records'", &[])
                        .ok()
                        .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
                        .unwrap_or(0)
                        > 0;
                if has_records {
                    match crate::history::verify_file(instance, cand.clone()) {
                        Ok(v) if v.get("ok").and_then(Value::as_bool) == Some(true) => {
                            ok = true;
                            detail = format!("{} 历史导入与归档核验一致", cand.display());
                            break;
                        }
                        Ok(_) => {
                            detail = format!("{} 历史核验未通过", cand.display());
                        }
                        Err(e) => detail = format!("历史核验出错: {e}"),
                    }
                } else {
                    ok = true;
                    detail = format!("{} 已归档（无 message_records 表）", cand.display());
                    break;
                }
            }
        }
        push("sqlite_backup", ok, detail);
    }
    for summary in &plan.data_summary {
        if state.discard_old {
            if PLUGIN_PACKAGES.contains(&summary.name.as_str()) {
                let dst = instance.plugin_data_dir(&summary.name);
                let server = dir_summary(&dst, &summary.name, false).unwrap_or_default();
                push(
                    &format!("plugin_data:{}", summary.name),
                    server.files > 0 || summary.files == 0,
                    format!("{} files / {} bytes", server.files, server.bytes),
                );
            }
            continue;
        }
        let dst = instance.data_dir().join("legacy").join(&summary.name);
        let server = dir_summary(&dst, &summary.name, false).unwrap_or_default();
        let ok = server.files >= summary.files && server.bytes >= summary.bytes;
        push(
            &format!("legacy_data:{}", summary.name),
            ok,
            format!(
                "{} files / {} bytes (source {} / {})",
                server.files, server.bytes, summary.files, summary.bytes
            ),
        );
    }
    let all_ok = checks
        .iter()
        .all(|c| c.get("ok").and_then(Value::as_bool).unwrap_or(false));
    Ok(json!({"ok": all_ok, "plan_id": state.plan_id, "checks": checks}))
}

fn remove_path_if_exists(path: &Path) -> Result<(), String> {
    if path.is_dir() {
        std::fs::remove_dir_all(path).map_err(|e| format!("清理 {} 失败: {e}", path.display()))?;
    } else if path.exists() {
        std::fs::remove_file(path).map_err(|e| format!("清理 {} 失败: {e}", path.display()))?;
    }
    Ok(())
}

pub fn rollback(instance: &Instance, force: bool) -> Result<Value, String> {
    let _lock = instance.lock()?;
    let state = read_state(instance).ok_or("该实例没有可回退的迁移记录")?;
    if !matches!(
        state.status.as_str(),
        "" | "applying" | "apply_failed" | "applied"
    ) {
        return Err(format!("当前迁移状态 {} 不可回退", state.status));
    }
    let pids = processes_under(&instance.root);
    if !pids.is_empty() {
        return Err(format!("知微宿主仍在运行（PID {pids:?}），先停止后再回退"));
    }
    let pre = PathBuf::from(&state.pre_migration_dir);
    let pre_ready =
        pre.is_dir() && (pre.join(".backup-complete").exists() || state.status == "applied");
    if !pre_ready {
        return Err(format!("找不到完整迁移前快照：{}", pre.display()));
    }
    let current_messages = {
        let path = instance.db_path();
        if path.exists() {
            Db::open_readonly(&path)
                .and_then(|d| d.query("SELECT COUNT(*) FROM messages WHERE event_id NOT LIKE 'hist:%' AND event_id NOT LIKE 'legacy:%'", &[]))
                .ok()
                .and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64()))
                .unwrap_or(0)
        } else {
            0
        }
    };
    if !force && state.status == "applied" && current_messages > state.baseline_messages {
        return Err(format!(
            "迁移后已写入新记录（消息 {} > 基线 {}），禁止用旧快照覆盖；确认丢弃请加 --force",
            current_messages, state.baseline_messages
        ));
    }
    let post =
        instance
            .backups_dir()
            .join(format!("post-rollback-{}-{}", now_secs(), random_hex(4)));
    ensure_dir(&post).map_err(|e| e.to_string())?;
    let items: Vec<(&str, PathBuf)> = vec![
        ("config.toml", instance.config_path()),
        ("state", instance.state_dir()),
        ("data", instance.data_dir()),
        ("packages", instance.packages_dir()),
        ("resources", instance.root.join("resources")),
        ("trust", instance.root.join("trust")),
    ];
    for (name, path) in &items {
        if path.exists() {
            if path.is_dir() {
                copy_tree(path, &post.join(name))
                    .map_err(|e| format!("暂存当前 {name} 失败: {e}"))?;
            } else {
                std::fs::copy(path, post.join(name))
                    .map_err(|e| format!("暂存当前 {name} 失败: {e}"))?;
            }
        }
    }
    for (name, path) in &items {
        remove_path_if_exists(path)?;
        let src = pre.join(name);
        if src.is_dir() {
            copy_tree(&src, path).map_err(|e| format!("从快照恢复 {name} 失败: {e}"))?;
        } else if src.is_file() {
            if let Some(parent) = path.parent() {
                ensure_dir(parent).map_err(|e| e.to_string())?;
            }
            std::fs::copy(&src, path).map_err(|e| format!("从快照恢复 {name} 失败: {e}"))?;
        }
    }
    let _ = std::fs::remove_file(state_file(instance));
    Ok(json!({
        "ok": true,
        "rolled_back_plan": state.plan_id,
        "post_rollback_backup": post,
        "current_messages_before": current_messages,
        "baseline_messages": state.baseline_messages,
        "status_before": state.status,
    }))
}

pub fn new_plan_id_suffix() -> String {
    random_hex(4)
}
