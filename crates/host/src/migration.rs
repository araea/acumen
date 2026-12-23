use crate::config::{BotConfig, ChannelPolicy, GlobalFilter, HostConfig};
use crate::db::Db;
use crate::instance::Instance;
use crate::pkg;
use crate::util::{atomic_write, copy_tree, ensure_dir, now_secs, random_hex, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const V2_FEATURES: &[(&str, &str)] = &[("echo", "echo"), ("repeater", "repeater"), ("ai_news", "ai_news"), ("help", "help"), ("gles", "gles"), ("welcome", "welcome"), ("keyword_guard", "keyword_guard"), ("anti_recall", "anti_recall"), ("stats", "stats"), ("channel_info", "channel_info"), ("group_title", "group_title"), ("essence", "essence"), ("sticker", "sticker"), ("recall", "recall"), ("autoreply", "autoreply"), ("live_remind", "live_remind"), ("media", "media"), ("image_split", "image_split"), ("gif", "gif"), ("lurker", "lurker"), ("wordcloud", "wordcloud"), ("qr_scan", "qr_scan"), ("markdown", "markdown"), ("webshot", "webshot"), ("video_parse", "video_parse"), ("song", "song"), ("oai", "oai"), ("ambient", "ambient")];
const HOST_BUILTIN: &[&str] = &["meta_filter", "ctl", "console", "logger", "recorder", "help", "restart", "channel_info"];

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
}

pub(crate) fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, u64, u64)>) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
            let mtime = meta.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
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
    Ok(DirSummary { name: name.to_string(), files, bytes, digest })
}

pub(crate) fn free_bytes(path: &Path) -> u64 {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        let Ok(cpath) = CString::new(path.to_string_lossy().as_bytes()) else { return 0; };
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(cpath.as_ptr(), &mut stat) } == 0 {
            return (stat.f_bavail as u64).saturating_mul(stat.f_frsize as u64);
        }
        return 0;
    }
    #[cfg(not(unix))]
    { let _ = path; 0 }
}

pub(crate) fn processes_under(root: &Path) -> Vec<u32> {
    let prefix = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let prefix = prefix.to_string_lossy().to_string();
    let mut pids = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else { return pids; };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(pid) = name.parse::<u32>() else { continue; };
        if pid == std::process::id() { continue; }
        if let Ok(exe) = std::fs::read_link(entry.path().join("exe")) {
            let exe = exe.to_string_lossy().replace(" (deleted)", "");
            if exe.starts_with(&prefix) {
                pids.push(pid);
            }
        }
    }
    pids
}

const HOST_KEYS: &[&str] = &["command_prefix", "browser_path", "global_filter", "bots", "channels"];

pub fn plan(instance: &Instance, from: &Path) -> Result<MigratePlan, String> {
    let from_abs = from.canonicalize().map_err(|e| format!("旧实例目录 {} 无法访问: {e}", from.display()))?;
    let config_path = from_abs.join("config.toml");
    let config_text = std::fs::read_to_string(&config_path).map_err(|e| format!("读取旧配置失败: {e}"))?;
    let config_sha256 = sha256_hex(config_text.as_bytes());
    let table: toml::Table = toml::from_str(&config_text).map_err(|e| format!("旧配置解析失败，拒绝迁移：{e}"))?;
    let mut conflicts = Vec::new();
    let mut features = Vec::new();
    for (key, value) in &table {
        if HOST_KEYS.contains(&key.as_str()) {
            continue;
        }
        let Some(section) = value.as_table() else {
            conflicts.push(format!("顶层非表配置 [{key}] 将原样保留在备份中"));
            continue;
        };
        let old_enabled = section.get("enabled").and_then(toml::Value::as_bool).unwrap_or(false);
        if let Some((_, pkg_id)) = V2_FEATURES.iter().find(|(id, _)| id == key) {
            features.push(FeaturePlan {
                id: key.clone(),
                old_enabled,
                v2_package: Some(pkg_id.to_string()),
                status: "migrated".into(),
                notes: vec!["旧配置键原样保留到 [plugins.".to_string() + key + "]，未知字段不丢弃"],
            });
        } else if HOST_BUILTIN.contains(&key.as_str()) {
            features.push(FeaturePlan {
                id: key.clone(),
                old_enabled,
                v2_package: None,
                status: "builtin".into(),
                notes: vec!["2.0 宿主内置或管理面接管，旧配置保留供核对".into()],
            });
        } else {
            features.push(FeaturePlan {
                id: key.clone(),
                old_enabled,
                v2_package: None,
                status: "preserved_unmigrated".into(),
                notes: vec!["2.0 尚无对应插件包，配置与数据原样保留；安装对应包后可再启用".into()],
            });
        }
    }
    if let Some(bots) = table.get("bots").and_then(toml::Value::as_array) {
        for (i, bot) in bots.iter().enumerate() {
            let Some(t) = bot.as_table() else { continue; };
            let url = t.get("url").and_then(toml::Value::as_str).unwrap_or("");
            let protocol = t.get("protocol").and_then(toml::Value::as_str).unwrap_or("satori");
            if protocol == "satori" && url.trim().is_empty() {
                let module = t.get("module").and_then(toml::Value::as_str).unwrap_or("?");
                conflicts.push(format!("bots[{i}] 使用本机模块 {module} 未写 url；2.0 需显式填写实现端地址（配置已保留为占位）"));
            }
        }
    }
    if let Some(channels) = table.get("channels").and_then(toml::Value::as_table) {
        for (name, value) in channels {
            if ChannelPolicy::deserialize(value.clone()).is_err() {
                conflicts.push(format!("旧 [channels.{name}] 结构无法直接映射，已备份原文"));
            }
        }
    }
    let data_dir = from_abs.join("data");
    let mut data_summary = Vec::new();
    let mut top_files = Vec::new();
    if data_dir.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(&data_dir).map_err(|e| e.to_string())?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                data_summary.push(dir_summary(&path, &name, false)?);
            } else if path.is_file() {
                top_files.push(format!("{name}:{}", entry.metadata().map(|m| m.len()).unwrap_or(0)));
            }
        }
    }
    let db_path = data_dir.join("bot.db");
    let db = if db_path.exists() {
        let size = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        let wal = std::fs::metadata(data_dir.join("bot.db-wal")).map(|m| m.len()).unwrap_or(0);
        let shm = std::fs::metadata(data_dir.join("bot.db-shm")).map(|m| m.len()).unwrap_or(0);
        Some(json!({"path": db_path, "size": size, "wal": wal, "shm": shm, "backup": "sqlite3_backup_api"}))
    } else {
        None
    };
    let v2_state = pkg::InstalledState::load(instance).unwrap_or_default();
    let mut present = Vec::new();
    let mut missing = Vec::new();
    for (_, pkg_id) in V2_FEATURES {
        if v2_state.packages.contains_key(*pkg_id) || v2_state.package_for_feature(pkg_id).is_some() {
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
        space_required += db["size"].as_u64().unwrap_or(0) + db["wal"].as_u64().unwrap_or(0);
    }
    let space_available = free_bytes(&instance.root);
    if space_available > 0 && space_available < space_required {
        conflicts.push(format!("磁盘空间不足：需要约 {space_required} 字节，可用 {space_available} 字节"));
    }
    let summary_digest = sha256_hex(format!("{}|{}|{:?}|{:?}", from_abs.display(), config_sha256, data_summary, top_files).as_bytes());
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
    };
    let plans_dir = instance.migration_dir().join("plans");
    ensure_dir(&plans_dir).map_err(|e| e.to_string())?;
    atomic_write(&plans_dir.join(format!("{plan_id}.json")), serde_json::to_string_pretty(&plan).unwrap_or_default().as_bytes(), 0o600).map_err(|e| e.to_string())?;
    Ok(plan)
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
}

fn migration_dir(instance: &Instance, plan_id: &str) -> PathBuf {
    instance.migration_dir().join(plan_id)
}

fn read_state(instance: &Instance) -> Option<MigrationState> {
    std::fs::read_to_string(instance.state_dir().join("migration.json")).ok()
        .and_then(|t| serde_json::from_str(&t).ok())
}

pub fn apply(instance: &Instance, plan_id: &str, stop_old: bool) -> Result<Value, String> {
    let _lock = instance.lock()?;
    let plans_dir = instance.migration_dir().join("plans");
    let plan_path = plans_dir.join(format!("{plan_id}.json"));
    let plan: MigratePlan = serde_json::from_str(&std::fs::read_to_string(&plan_path).map_err(|e| format!("找不到计划 {plan_id}: {e}"))?)
        .map_err(|e| format!("计划文件损坏: {e}"))?;
    if let Some(state) = read_state(instance) {
        if state.plan_id == plan.plan_id && state.status == "applied" {
            return Ok(json!({"ok": true, "already_applied": true, "plan_id": plan.plan_id, "report_dir": state.plan_dir}));
        }
    }
    let from = PathBuf::from(&plan.from);
    let config_text = std::fs::read_to_string(from.join("config.toml")).map_err(|e| format!("读取旧配置失败: {e}"))?;
    if sha256_hex(config_text.as_bytes()) != plan.config_sha256 {
        return Err("源实例 config.toml 在预览后发生变化，请重新执行 --plan".into());
    }
    for d in &plan.data_summary {
        let (_, _, now_digest) = dir_digest(&from.join("data").join(&d.name), false)?;
        if now_digest != d.digest {
            return Err(format!("源实例 data/{} 在预览后发生变化，请重新执行 --plan", d.name));
        }
    }
    let pids = processes_under(&from);
    if !pids.is_empty() {
        if !stop_old {
            return Err(format!("旧实例仍在运行（PID {:?}）；确认停写后再加 --stop-old 重试", pids));
        }
        let prefix = std::env::var("PREFIX").unwrap_or_else(|_| "/data/data/com.termux/files/usr".into());
        let cli = PathBuf::from(&prefix).join("bin/acumen");
        if cli.exists() {
            let out = std::process::Command::new(&cli).arg("stop").output().map_err(|e| format!("调用旧管理命令失败: {e}"))?;
            if !out.status.success() {
                return Err(format!("停止旧实例失败: {}", String::from_utf8_lossy(&out.stderr)));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let left = processes_under(&from);
        if !left.is_empty() {
            return Err(format!("旧实例进程仍在（PID {:?}），拒绝继续", left));
        }
    }
    let plan_dir = migration_dir(instance, &plan.plan_id);
    ensure_dir(&plan_dir).map_err(|e| e.to_string())?;
    let pre_dir = instance.backups_dir().join(format!("pre-migration-{}", plan.plan_id));
    if pre_dir.exists() {
        let _ = std::fs::remove_dir_all(&pre_dir);
    }
    ensure_dir(&pre_dir).map_err(|e| e.to_string())?;
    if instance.config_path().exists() {
        std::fs::copy(instance.config_path(), pre_dir.join("config.toml")).map_err(|e| e.to_string())?;
    }
    if instance.state_dir().exists() {
        copy_tree(&instance.state_dir(), &pre_dir.join("state")).map_err(|e| e.to_string())?;
    }
    if instance.data_dir().exists() {
        copy_tree(&instance.data_dir(), &pre_dir.join("data")).map_err(|e| e.to_string())?;
    }
    atomic_write(&plan_dir.join("old_config.toml"), config_text.as_bytes(), 0o600).map_err(|e| e.to_string())?;
    {
        let mut acc = Vec::new();
        let mut files = Vec::new();
        collect_files(&from.join("data"), &from.join("data"), &mut files).map_err(|e| e.to_string())?;
        acc.extend_from_slice(format!("{files:?}").as_bytes());
        atomic_write(&plan_dir.join("old_data_listing.txt"), acc.as_slice(), 0o600).map_err(|e| e.to_string())?;
    }
    let legacy_data = instance.data_dir().join("legacy");
    ensure_dir(&legacy_data).map_err(|e| e.to_string())?;
    let old_data = from.join("data");
    let db_backup = if old_data.join("bot.db").exists() {
        let dest = legacy_data.join("bot.db");
        let _ = std::fs::remove_file(&dest);
        let _ = std::fs::remove_file(legacy_data.join("bot.db-wal"));
        let _ = std::fs::remove_file(legacy_data.join("bot.db-shm"));
        let src = Db::open_readonly(&old_data.join("bot.db"))?;
        src.backup_to(&dest)?;
        Some(json!({
            "path": dest,
            "size": std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0),
            "method": "sqlite3_backup_api",
        }))
    } else {
        None
    };
    for summary in &plan.data_summary {
        let src = old_data.join(&summary.name);
        if !src.is_dir() {
            continue;
        }
        let dst = legacy_data.join(&summary.name);
        copy_tree(&src, &dst).map_err(|e| format!("备份目录 {}: {e}", summary.name))?;
        if V2_FEATURES.iter().any(|(id, _)| *id == summary.name) {
            let plugin_dst = instance.plugin_data_dir(&summary.name);
            copy_tree(&src, &plugin_dst).map_err(|e| format!("迁移插件数据 {}: {e}", summary.name))?;
        }
    }
    if old_data.is_dir() {
        let root_copy = legacy_data.join("root");
        if let Ok(entries) = std::fs::read_dir(&old_data) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("bot.db") {
                    continue;
                }
                if entry.path().is_file() {
                    ensure_dir(&root_copy).map_err(|e| e.to_string())?;
                    let _ = std::fs::copy(entry.path(), root_copy.join(&name));
                }
            }
        }
    }
    let old_table: toml::Table = toml::from_str(&config_text).map_err(|e| format!("旧配置解析失败: {e}"))?;
    let mut cfg = HostConfig::load(&instance.config_path()).unwrap_or_default();
    let strings = |v: Option<&toml::Value>| -> Vec<String> {
        v.and_then(toml::Value::as_array).map(|a| a.iter().filter_map(toml::Value::as_str).map(str::to_string).collect()).unwrap_or_default()
    };
    let prefixes = strings(old_table.get("command_prefix"));
    if !prefixes.is_empty() {
        cfg.command_prefix = prefixes;
    }
    if let Some(gf) = old_table.get("global_filter").and_then(toml::Value::as_table) {
        cfg.global_filter = GlobalFilter {
            enable_blacklist: gf.get("enable_blacklist").and_then(toml::Value::as_bool).unwrap_or(false),
            blacklist: strings(gf.get("blacklist")),
            enable_whitelist: gf.get("enable_whitelist").and_then(toml::Value::as_bool).unwrap_or(false),
            whitelist: strings(gf.get("whitelist")),
        };
    }
    if let Some(channels) = old_table.get("channels").and_then(toml::Value::as_table) {
        let mut map = std::collections::HashMap::new();
        for (name, value) in channels {
            let policy = ChannelPolicy::deserialize(value.clone()).unwrap_or_else(|_| {
                let white = value.get("white").and_then(toml::Value::as_array).map(|a| a.iter().filter_map(toml::Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                let black = value.get("black").and_then(toml::Value::as_array).map(|a| a.iter().filter_map(toml::Value::as_str).map(str::to_string).collect()).unwrap_or_default();
                ChannelPolicy { white, black }
            });
            map.insert(name.clone(), policy);
        }
        cfg.channels = map;
    }
    if let Some(bots) = old_table.get("bots").and_then(toml::Value::as_array) {
        let mut mapped = Vec::new();
        for (i, bot) in bots.iter().enumerate() {
            let Some(t) = bot.as_table() else { continue; };
            let module = t.get("module").and_then(toml::Value::as_str).map(str::to_string);
            mapped.push(BotConfig {
                id: t.get("id").and_then(toml::Value::as_str).map(str::to_string)
                    .or_else(|| module.clone()).unwrap_or_else(|| format!("legacy-{i}")),
                enabled: t.get("enabled").and_then(toml::Value::as_bool).unwrap_or(false),
                protocol: t.get("protocol").and_then(toml::Value::as_str).unwrap_or("satori").to_string(),
                url: t.get("url").and_then(toml::Value::as_str).unwrap_or("").to_string(),
                token: t.get("token").or_else(|| t.get("access_token")).and_then(toml::Value::as_str).unwrap_or("").to_string(),
                module,
            });
        }
        cfg.bots = mapped;
        cfg.extra.insert("legacy_bots_raw".into(), toml::Value::Array(bots.clone()));
    }
    for (key, value) in &old_table {
        if HOST_KEYS.contains(&key.as_str()) {
            continue;
        }
        if let Some(section) = value.as_table() {
            cfg.plugins.insert(key.clone(), toml::Value::Table(section.clone()));
        }
    }
    cfg.extra.insert("legacy_migration".into(), toml::Value::String(plan_dir.to_string_lossy().to_string()));
    cfg.save(&instance.config_path())?;
    let baseline_messages = {
        let db = Db::open(&instance.db_path())?;
        db.query("SELECT COUNT(*) FROM messages", &[]).ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(0)
    };
    let state = MigrationState {
        plan_id: plan.plan_id.clone(),
        status: "applied".into(),
        from: plan.from.clone(),
        applied_at: now_secs(),
        plan_dir: plan_dir.to_string_lossy().to_string(),
        pre_migration_dir: pre_dir.to_string_lossy().to_string(),
        baseline_messages,
    };
    atomic_write(&instance.state_dir().join("migration.json"), serde_json::to_string_pretty(&state).unwrap_or_default().as_bytes(), 0o600).map_err(|e| e.to_string())?;
    let report = json!({
        "plan_id": plan.plan_id,
        "status": "applied",
        "from": plan.from,
        "config_sha256": plan.config_sha256,
        "db_backup": db_backup,
        "copied_data_dirs": plan.data_summary.iter().map(|d| json!({"name": d.name, "files": d.files, "bytes": d.bytes})).collect::<Vec<_>>(),
        "features": plan.features,
        "warnings": plan.conflicts,
        "v2_packages_present": plan.v2_packages_present,
        "v2_packages_missing": plan.v2_packages_missing,
        "pre_migration_backup": state.pre_migration_dir,
        "baseline_messages": baseline_messages,
    });
    atomic_write(&plan_dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap_or_default().as_bytes(), 0o600).map_err(|e| e.to_string())?;
    Ok(json!({"ok": true, "already_applied": false, "state": state, "report": report}))
}

pub fn verify(instance: &Instance) -> Result<Value, String> {
    let state = read_state(instance).ok_or("该实例没有已执行的迁移记录")?;
    let plan_path = instance.migration_dir().join("plans").join(format!("{}.json", state.plan_id));
    let plan: MigratePlan = serde_json::from_str(&std::fs::read_to_string(&plan_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let plan_dir = PathBuf::from(&state.plan_dir);
    let mut checks = Vec::new();
    let mut push = |name: &str, ok: bool, detail: String| checks.push(json!({"name": name, "ok": ok, "detail": detail}));
    let old_cfg = std::fs::read(plan_dir.join("old_config.toml")).unwrap_or_default();
    push("old_config_backup", sha256_hex(&old_cfg) == plan.config_sha256, format!("{} bytes", old_cfg.len()));
    let new_cfg = HostConfig::load(&instance.config_path());
    push("new_config_parse", new_cfg.is_ok(), new_cfg.err().unwrap_or_else(|| "ok".into()));
    if let Some(db) = plan.db.as_ref() {
        let dest = PathBuf::from(db.get("path").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| plan.from.clone() + "/data/bot.db"));
        let backup = instance.data_dir().join("legacy/bot.db");
        let mut ok = backup.exists();
        let mut detail = format!("{} bytes", std::fs::metadata(&backup).map(|m| m.len()).unwrap_or(0));
        if ok {
            match Db::open_readonly(&backup).and_then(|d| d.query("SELECT COUNT(*) FROM sqlite_master", &[])) {
                Ok(rows) => detail.push_str(&format!(", {} schema objects", rows.first().and_then(|r| r.first()).map(|v| v.as_i64()).unwrap_or(0))),
                Err(error) => { ok = false; detail = error; }
            }
        }
        let _ = dest;
        push("sqlite_backup", ok, detail);
    }
    for summary in &plan.data_summary {
        let dst = instance.data_dir().join("legacy").join(&summary.name);
        let server = dir_summary(&dst, &summary.name, false).unwrap_or_default();
        let ok = server.files >= summary.files && server.bytes >= summary.bytes;
        push(&format!("legacy_data:{}", summary.name), ok, format!("{} files / {} bytes (source {} / {})", server.files, server.bytes, summary.files, summary.bytes));
    }
    let all_ok = checks.iter().all(|c| c.get("ok").and_then(Value::as_bool).unwrap_or(false));
    Ok(json!({"ok": all_ok, "plan_id": state.plan_id, "checks": checks}))
}

pub fn rollback(instance: &Instance, force: bool) -> Result<Value, String> {
    let _lock = instance.lock()?;
    let state = read_state(instance).ok_or("该实例没有可回退的迁移记录")?;
    let pids = processes_under(&instance.root);
    if !pids.is_empty() {
        return Err(format!("2.0 宿主仍在运行（PID {:?}），先停止后再回退", pids));
    }
    let pre = PathBuf::from(&state.pre_migration_dir);
    if !pre.is_dir() {
        return Err(format!("找不到迁移前快照：{}", pre.display()));
    }
    let current_messages = {
        let path = instance.db_path();
        if path.exists() {
            Db::open_readonly(&path).and_then(|d| d.query("SELECT COUNT(*) FROM messages", &[]))
                .ok().and_then(|r| r.first().and_then(|row| row.first()).map(|v| v.as_i64())).unwrap_or(0)
        } else {
            0
        }
    };
    if !force && current_messages > state.baseline_messages {
        return Err(format!(
            "迁移后已写入新记录（消息 {} > 基线 {}），禁止用旧快照覆盖；确认丢弃请加 --force",
            current_messages, state.baseline_messages
        ));
    }
    let post = instance.backups_dir().join(format!("post-rollback-{}", now_secs()));
    ensure_dir(&post).map_err(|e| e.to_string())?;
    if instance.config_path().exists() {
        std::fs::copy(instance.config_path(), post.join("config.toml")).map_err(|e| e.to_string())?;
    }
    for sub in ["state", "data"] {
        let src = instance.root.join(sub);
        if src.exists() {
            std::fs::rename(&src, post.join(sub)).map_err(|e| format!("暂存当前 {sub}: {e}"))?;
        }
    }
    if pre.join("state").exists() {
        copy_tree(&pre.join("state"), &instance.state_dir()).map_err(|e| e.to_string())?;
    } else {
        ensure_dir(&instance.state_dir()).map_err(|e| e.to_string())?;
    }
    if pre.join("data").exists() {
        copy_tree(&pre.join("data"), &instance.data_dir()).map_err(|e| e.to_string())?;
    } else {
        ensure_dir(&instance.data_dir()).map_err(|e| e.to_string())?;
    }
    if pre.join("config.toml").exists() {
        std::fs::copy(pre.join("config.toml"), instance.config_path()).map_err(|e| e.to_string())?;
    } else {
        let _ = std::fs::remove_file(instance.config_path());
    }
    Ok(json!({
        "ok": true,
        "rolled_back_plan": state.plan_id,
        "post_rollback_backup": post,
        "current_messages_before": current_messages,
        "baseline_messages": state.baseline_messages,
    }))
}

pub fn new_plan_id_suffix() -> String {
    random_hex(4)
}
