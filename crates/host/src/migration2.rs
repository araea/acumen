use crate::config::HostConfig;
use crate::db::Db;
use crate::instance::Instance;
use crate::util::{atomic_write, copy_tree, ensure_dir, now_secs, sha256_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureState {
    pub feature: String,
    pub package: String,
    pub version: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V2Plan {
    pub kind: String,
    pub plan_id: String,
    pub created_at: i64,
    pub from: String,
    pub config_sha256: String,
    pub config_size: u64,
    pub packages_sha256: String,
    pub packages_count: usize,
    pub features: Vec<FeatureState>,
    pub data_summary: Vec<crate::migration::DirSummary>,
    pub top_files: Vec<String>,
    pub acumen_db_counts: serde_json::Map<String, Value>,
    pub legacy_records: i64,
    pub legacy_size: u64,
    pub space_required: u64,
    pub space_available: u64,
    pub running_pids: Vec<u32>,
    pub conflicts: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct V2State {
    pub plan_id: String,
    pub status: String,
    pub from: String,
    pub applied_at: i64,
    pub plan_dir: String,
    pub pre_migration_dir: String,
}

fn db_counts(path: &Path) -> Result<serde_json::Map<String, Value>, String> {
    let mut out = serde_json::Map::new();
    if !path.exists() {
        return Ok(out);
    }
    let db = Db::open_readonly(path)?;
    let tables = db.query("SELECT name FROM sqlite_master WHERE type='table'", &[])?;
    for row in tables {
        let name = row.first().map(|v| v.as_str().to_string()).unwrap_or_default();
        if name.is_empty() || name.starts_with("sqlite_") { continue; }
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') { continue; }
        let count = db.query(&format!("SELECT COUNT(*) FROM \"{name}\""), &[])
            .ok().and_then(|rows| rows.first().and_then(|r| r.first().map(|v| v.as_i64()))).unwrap_or(0);
        out.insert(name, json!(count));
    }
    Ok(out)
}

fn legacy_count(path: &Path) -> i64 {
    if !path.exists() { return 0; }
    let Ok(db) = Db::open_readonly(path) else { return 0; };
    db.query("SELECT COUNT(*) FROM message_records", &[])
        .ok().and_then(|rows| rows.first().and_then(|r| r.first().map(|v| v.as_i64()))).unwrap_or(0)
}

fn parse_source(from: &Path) -> Result<(String, String, String, Vec<FeatureState>), String> {
    let config_text = std::fs::read_to_string(from.join("config.toml")).map_err(|e| format!("读取源配置失败: {e}"))?;
    let cfg: HostConfig = toml::from_str(&config_text).map_err(|e| format!("源配置解析失败: {e}"))?;
    let _ = HostConfig::load(&from.join("config.toml"))?;
    let packages_text = std::fs::read_to_string(from.join("state/packages.json")).map_err(|e| format!("源不是 2.x 实例（缺少 state/packages.json）: {e}"))?;
    let packages_sha = sha256_hex(packages_text.as_bytes());
    let state_val: Value = serde_json::from_str(&packages_text).map_err(|e| format!("源 packages.json 解析失败: {e}"))?;
    let mut features = Vec::new();
    if let Some(pkgs) = state_val.get("packages").and_then(Value::as_object) {
        for (pid, pkg) in pkgs {
            let version = pkg.get("version").and_then(Value::as_str).unwrap_or("").to_string();
            let mut feats: Vec<String> = pkg.get("manifest").and_then(|m| m.get("features")).and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
            if feats.is_empty() { feats.push(pid.clone()); }
            for f in feats {
                features.push(FeatureState { feature: f.clone(), package: pid.clone(), version: version.clone(), enabled: cfg.plugin_enabled(&f) });
            }
        }
    }
    features.sort_by(|a, b| a.feature.cmp(&b.feature));
    let config_sha = sha256_hex(config_text.as_bytes());
    Ok((config_text, config_sha, packages_sha, features))
}

fn source_data(root: &Path) -> Result<(Vec<crate::migration::DirSummary>, Vec<String>), String> {
    let data = root.join("data");
    let mut summaries = Vec::new();
    let mut top = Vec::new();
    if data.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(&data).map_err(|e| e.to_string())?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if path.is_dir() {
                summaries.push(crate::migration::dir_summary(&path, &name, false)?);
            } else if path.is_file() {
                top.push(format!("{name}:{}", entry.metadata().map(|m| m.len()).unwrap_or(0)));
            }
        }
    }
    Ok((summaries, top))
}

pub fn plan(instance: &Instance, from: &Path) -> Result<Value, String> {
    let from_abs = from.canonicalize().map_err(|e| format!("源实例目录 {} 无法访问: {e}", from.display()))?;
    let target_abs = instance.root.canonicalize().unwrap_or_else(|_| instance.root.clone());
    if from_abs == target_abs {
        return Err("源实例与目标实例不能相同".into());
    }
    let (config_text, config_sha, packages_sha, features) = parse_source(&from_abs)?;
    let (data_summary, top_files) = source_data(&from_abs)?;
    let source_db = from_abs.join("data/acumen2.db");
    let db_counts = db_counts(&source_db)?;
    let legacy_path = from_abs.join("data/legacy/bot.db");
    let legacy_size = std::fs::metadata(&legacy_path).map(|m| m.len()).unwrap_or(0);
    let legacy_records = legacy_count(&legacy_path);
    let packages_count = features.iter().map(|f| f.package.clone()).collect::<std::collections::BTreeSet<_>>().len();
    let running_pids = crate::migration::processes_under(&from_abs);
    let mut conflicts = Vec::new();
    if !running_pids.is_empty() {
        conflicts.push(format!("源实例仍有进程运行（PID {:?}）；切换前需要先停服务，迁移只读取已停止实例", running_pids));
    }
    let mut space_required = config_text.len() as u64 + 8 * 1024 * 1024;
    let mut space_for_copy = 0u64;
    for d in &data_summary {
        if d.name == "legacy" {
            // legacy/bot.db 在同文件系统用硬链接（只读快照）；跨文件系统才复制。
            space_for_copy += d.bytes.saturating_sub(legacy_size);
        } else {
            space_for_copy += d.bytes;
        }
        space_required += d.bytes;
    }
    if let Ok(entries) = std::fs::read_dir(from_abs.join("packages")) {
        for entry in entries.flatten() {
            if let Ok((_, bytes, _)) = crate::migration::dir_digest(&entry.path(), false) {
                space_for_copy += bytes;
            }
        }
    }
    let space_available = crate::migration::free_bytes(&instance.root);
    if space_available > 0 && space_available < space_for_copy + 8 * 1024 * 1024 {
        conflicts.push(format!("磁盘空间不足：需复制约 {space_for_copy} 字节，可用 {space_available} 字节"));
    }
    let seed = format!("v2|{}|{}|{}|{:?}|{:?}", from_abs.display(), config_sha, packages_sha, data_summary.iter().map(|d| (&d.name, d.files, d.bytes)).collect::<Vec<_>>(), top_files);
    let plan_id = sha256_hex(seed.as_bytes())[..16].to_string();
    let plan = V2Plan {
        kind: "v2".into(), plan_id: plan_id.clone(), created_at: now_secs(),
        from: from_abs.to_string_lossy().to_string(), config_sha256: config_sha, config_size: config_text.len() as u64,
        packages_sha256: packages_sha, packages_count, features,
        data_summary, top_files, acumen_db_counts: db_counts, legacy_records, legacy_size,
        space_required, space_available, running_pids, conflicts,
    };
    let plans_dir = instance.migration_dir().join("plans");
    ensure_dir(&plans_dir).map_err(|e| e.to_string())?;
    atomic_write(&plans_dir.join(format!("{plan_id}.json")), serde_json::to_string_pretty(&plan).unwrap_or_default().as_bytes(), 0o600).map_err(|e| e.to_string())?;
    Ok(serde_json::to_value(&plan).unwrap_or_default())
}

fn read_v2_state(instance: &Instance) -> Option<V2State> {
    std::fs::read_to_string(instance.state_dir().join("migration2.json")).ok().and_then(|t| serde_json::from_str(&t).ok())
}

fn copy_entry(src: &Path, dst: &Path, hardlink: bool) -> Result<(), String> {
    if let Some(parent) = dst.parent() { ensure_dir(parent).map_err(|e| e.to_string())?; }
    if src.is_dir() {
        copy_tree(src, dst).map_err(|e| format!("复制 {}: {e}", src.display()))
    } else if hardlink {
        let _ = std::fs::remove_file(dst);
        if std::fs::hard_link(src, dst).is_err() {
            std::fs::copy(src, dst).map_err(|e| format!("复制 {}: {e}", src.display()))?;
        }
        Ok(())
    } else {
        let _ = std::fs::remove_file(dst);
        std::fs::copy(src, dst).map_err(|e| format!("复制 {}: {e}", src.display()))?;
        Ok(())
    }
}

fn copy_data(src_root: &Path, dst_root: &Path) -> Result<(), String> {
    ensure_dir(dst_root).map_err(|e| e.to_string())?;
    let entries = std::fs::read_dir(src_root).map_err(|e| e.to_string())?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let src = entry.path();
        let dst = dst_root.join(&name);
        let is_legacy_db = name == "legacy" && src.is_dir();
        if is_legacy_db {
            ensure_dir(&dst).map_err(|e| e.to_string())?;
            for item in std::fs::read_dir(&src).map_err(|e| e.to_string())?.flatten() {
                let n = item.file_name().to_string_lossy().to_string();
                // 只硬链接不可变的 bot.db 正文；WAL/SHM 独立复制，避免目标与源共享 SQLite 共享内存。
                let hard = n == "bot.db";
                copy_entry(&item.path(), &dst.join(&n), hard)?;
            }
        } else {
            copy_entry(&src, &dst, false)?;
        }
    }
    Ok(())
}

fn verify_target(instance: &Instance, plan: &V2Plan, allow_growth: bool) -> Result<Value, String> {
    let mut errors: Vec<String> = Vec::new();
    let cfg = HostConfig::load(&instance.config_path())?;
    let cfg_bytes = std::fs::read(instance.config_path()).map_err(|e| e.to_string())?;
    let config_now_sha = sha256_hex(&cfg_bytes);
    let config_changed = config_now_sha != plan.config_sha256;
    if config_changed && !allow_growth { errors.push("目标 config.toml 与源配置摘要不一致".into()); }
    let state = crate::pkg::InstalledState::load(instance)?;
    if (allow_growth && state.packages.len() < plan.packages_count) || (!allow_growth && state.packages.len() != plan.packages_count) {
        errors.push(format!("已装包数量不一致: 目标 {} vs 源 {}", state.packages.len(), plan.packages_count));
    }
    for feature in &plan.features {
        if !state.packages.contains_key(&feature.package) {
            errors.push(format!("迁移时的包 {} 已缺失", feature.package));
        }
    }
    for pkg in state.packages.values() {
        let dir = instance.packages_dir().join(&pkg.id).join(&pkg.version);
        let entry = dir.join(&pkg.manifest.entry);
        if !entry.is_file() { errors.push(format!("缺少包入口 {} {}", pkg.id, pkg.version)); continue; }
        if let Ok(bytes) = std::fs::read(&entry) {
            if let Some(decl) = pkg.manifest.files.iter().find(|f| f.path == pkg.manifest.entry) {
                if sha256_hex(&bytes) != decl.sha256 { errors.push(format!("包入口摘要不符 {} {}", pkg.id, pkg.version)); }
            }
        }
    }
    let db_path = instance.db_path();
    let counts = db_counts(&db_path).unwrap_or_default();
    let integrity = Db::open_readonly(&db_path).ok().and_then(|db| db.query("PRAGMA integrity_check", &[]).ok())
        .map(|rows| rows.first().and_then(|r| r.first().map(|v| v.as_str().to_string())).unwrap_or_default()).unwrap_or_default();
    if integrity != "ok" { errors.push(format!("目标数据库 integrity_check={integrity}")); }
    for (table, before) in &plan.acumen_db_counts {
        let want = before.as_i64().unwrap_or(0);
        let got = counts.get(table).and_then(Value::as_i64).unwrap_or(0);
        if (allow_growth && got < want) || (!allow_growth && got != want) {
            errors.push(format!("表 {table} 条数不符：目标 {got} 源 {want}"));
        }
    }
    let legacy = instance.data_dir().join("legacy/bot.db");
    let legacy_now = legacy_count(&legacy);
    if legacy_now != plan.legacy_records { errors.push(format!("legacy 历史条数不符：目标 {legacy_now} 源 {}", plan.legacy_records)); }
    let mut data_growth: Vec<Value> = Vec::new();
    for summary in &plan.data_summary {
        let dst = instance.data_dir().join(&summary.name);
        if !dst.exists() { errors.push(format!("缺少数据目录 data/{}", summary.name)); continue; }
        let (files, bytes, _) = crate::migration::dir_digest(&dst, false)?;
        let strict = summary.name == "legacy" || !allow_growth;
        if strict {
            if files != summary.files || bytes != summary.bytes {
                errors.push(format!("数据目录 data/{} 不一致：目标 {files} 文件/{bytes} 字节，源 {} 文件/{} 字节", summary.name, summary.files, summary.bytes));
            }
        } else if (files != summary.files || bytes != summary.bytes) && files == 0 && summary.files > 0 {
            errors.push(format!("数据目录 data/{} 被清空（迁移时 {} 文件/{} 字节）", summary.name, summary.files, summary.bytes));
        } else if files != summary.files || bytes != summary.bytes {
            data_growth.push(json!({"name": summary.name, "files": files, "bytes": bytes, "baseline_files": summary.files, "baseline_bytes": summary.bytes}));
        }
    }
    let from = Path::new(&plan.from);
    let source_present = from.exists();
    let source_ok = {
        match parse_source(from) {
            Ok((_, cfg_sha, pkg_sha, _)) => cfg_sha == plan.config_sha256 && pkg_sha == plan.packages_sha256,
            Err(_) => false,
        }
    };
    let mut warnings: Vec<String> = Vec::new();
    if !source_present {
        // 用户清理旧实例后，源目录不再存在：目标数据与回退备份仍完整即可通过核验，但明确标注无法再从源回退。
        warnings.push("源实例目录已移除；目标数据完整性通过，但无法再从源实例回退（仍可从迁移前备份恢复）".into());
    } else if !source_ok {
        errors.push("源实例配置或包状态已变化/不可访问（源应保持原样供回退）".into());
    }
    Ok(json!({
        "ok": errors.is_empty(), "errors": errors, "warnings": warnings, "plan_id": plan.plan_id, "from": plan.from,
        "config_prefixes": cfg.command_prefix, "config_changed": config_changed, "config_sha256": config_now_sha, "packages": state.packages.len(),
        "features_enabled": plan.features.iter().filter(|f| f.enabled).count(),
        "db_counts": counts, "legacy_records": legacy_now, "legacy_expected": plan.legacy_records,
        "integrity": integrity, "source_intact": source_ok, "source_present": source_present, "data_growth": data_growth,
    }))
}

pub fn apply(instance: &Instance, plan_id: &str, stop_old: bool) -> Result<Value, String> {
    let _lock = instance.lock()?;
    let plan_path = instance.migration_dir().join("plans").join(format!("{plan_id}.json"));
    let plan: V2Plan = serde_json::from_str(&std::fs::read_to_string(&plan_path).map_err(|e| format!("找不到计划 {plan_id}: {e}"))?)
        .map_err(|e| format!("计划文件损坏: {e}"))?;
    if plan.kind != "v2" { return Err("不是 2.x 迁移计划".into()); }
    if let Some(state) = read_v2_state(instance) {
        if state.plan_id == plan.plan_id && state.status == "applied" {
            let check = verify_target(instance, &plan, true)?;
            return Ok(json!({"ok": check["ok"], "already_applied": true, "plan_id": plan.plan_id, "verify": check}));
        }
    }
    let from = PathBuf::from(&plan.from);
    let (_, config_sha, packages_sha, _) = parse_source(&from)?;
    if config_sha != plan.config_sha256 || packages_sha != plan.packages_sha256 {
        return Err("源实例配置或已装包在预览后发生变化，请重新执行 --plan".into());
    }
    let (summaries, _) = source_data(&from)?;
    for d in &plan.data_summary {
        let now = summaries.iter().find(|s| s.name == d.name);
        if now.map(|s| (s.files, s.bytes)) != Some((d.files, d.bytes)) {
            return Err(format!("源实例 data/{} 在预览后发生变化，请重新执行 --plan", d.name));
        }
    }
    let pids = crate::migration::processes_under(&from);
    if !pids.is_empty() {
        if !stop_old {
            return Err(format!("源实例仍在运行（PID {:?}）；请先停止旧服务后再执行 --apply（或加 --stop-old，服务名默认 acumen2）", pids));
        }
        let service = std::env::var("ACUMEN2_OLD_SERVICE").unwrap_or_else(|_| "acumen2".into());
        let _ = std::process::Command::new("sv").args(["down", &service]).output();
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let left = crate::migration::processes_under(&from);
        if !left.is_empty() {
            return Err(format!("源实例进程仍在运行（PID {left:?}），拒绝继续；请手动停止 {service} 后重试"));
        }
    }
    let plan_dir = instance.migration_dir().join(&plan.plan_id);
    ensure_dir(&plan_dir).map_err(|e| e.to_string())?;
    let pre_dir = instance.backups_dir().join(format!("pre-migration2-{}", plan.plan_id));
    if pre_dir.exists() { let _ = std::fs::remove_dir_all(&pre_dir); }
    ensure_dir(&pre_dir).map_err(|e| e.to_string())?;
    for (name, path) in [("config.toml", instance.config_path()), ("state", instance.state_dir()), ("data", instance.data_dir()), ("packages", instance.packages_dir()), ("resources", instance.root.join("resources")), ("trust", instance.root.join("trust"))] {
        if path.exists() {
            if path.is_dir() { let _ = copy_tree(&path, &pre_dir.join(name)); let _ = std::fs::copy(&path, pre_dir.join(name)); }
            else { let _ = std::fs::copy(&path, pre_dir.join(name)); }
        }
    }
    // 复制配置、状态、包、资源与信任材料
    let config_bytes = std::fs::read(from.join("config.toml")).map_err(|e| e.to_string())?;
    atomic_write(&instance.config_path(), &config_bytes, 0o600).map_err(|e| e.to_string())?;
    copy_tree(&from.join("packages"), &instance.packages_dir()).map_err(|e| format!("复制 packages: {e}"))?;
    for dir in ["resources", "trust"] {
        let src = from.join(dir);
        if src.is_dir() { copy_tree(&src, &instance.root.join(dir)).map_err(|e| format!("复制 {dir}: {e}"))?; }
    }
    ensure_dir(&instance.state_dir()).map_err(|e| e.to_string())?;
    for file in ["packages.json", "catalog.json"] {
        let src = from.join("state").join(file);
        if src.is_file() { std::fs::copy(&src, instance.state_dir().join(file)).map_err(|e| e.to_string())?; }
    }
    let src_tuf = from.join("state/tuf");
    if src_tuf.is_dir() { copy_tree(&src_tuf, &instance.state_dir().join("tuf")).map_err(|e| e.to_string())?; }
    copy_data(&from.join("data"), &instance.data_dir())?;
    // 目标宿主数据库用 v3 schema 打开（含 jobs 表），不改变数据
    let _ = Db::open(&instance.db_path())?;
    let verify = verify_target(instance, &plan, false)?;
    if verify["ok"].as_bool() != Some(true) {
        return Err(format!("迁移后校验失败：{}", verify["errors"]));
    }
    let state = V2State { plan_id: plan.plan_id.clone(), status: "applied".into(), from: plan.from.clone(), applied_at: now_secs(), plan_dir: plan_dir.to_string_lossy().to_string(), pre_migration_dir: pre_dir.to_string_lossy().to_string() };
    atomic_write(&instance.state_dir().join("migration2.json"), serde_json::to_string_pretty(&state).unwrap_or_default().as_bytes(), 0o600).map_err(|e| e.to_string())?;
    let report = json!({"ok": true, "plan_id": plan.plan_id, "already_applied": false, "verify": verify, "plan_dir": plan_dir, "pre_migration_dir": pre_dir});
    let _ = atomic_write(&plan_dir.join("report.json"), serde_json::to_string_pretty(&report).unwrap_or_default().as_bytes(), 0o600);
    Ok(report)
}

pub fn verify(instance: &Instance) -> Result<Value, String> {
    let Some(state) = read_v2_state(instance) else {
        return Ok(json!({"ok": false, "kind": "v2", "error": "目标实例没有 2.x 迁移记录"}));
    };
    let plan_path = instance.migration_dir().join("plans").join(format!("{}.json", state.plan_id));
    let plan: V2Plan = match std::fs::read_to_string(&plan_path).ok().and_then(|t| serde_json::from_str(&t).ok()) {
        Some(plan) => plan,
        None => return Ok(json!({"ok": false, "error": "找不到迁移计划文件", "plan_id": state.plan_id})),
    };
    let mut report = verify_target(instance, &plan, true)?;
    report["kind"] = json!("v2");
    report["applied_at"] = json!(state.applied_at);
    Ok(report)
}

pub fn rollback(instance: &Instance, force: bool) -> Result<Value, String> {
    let Some(state) = read_v2_state(instance) else {
        return Err("目标实例没有 2.x 迁移记录可回退".into());
    };
    let pids = crate::migration::processes_under(&instance.root);
    if !pids.is_empty() {
        return Err(format!("目标实例仍在运行（PID {pids:?}），请先停止服务再回退"));
    }
    let plan_path = instance.migration_dir().join("plans").join(format!("{}.json", state.plan_id));
    let plan: V2Plan = serde_json::from_str(&std::fs::read_to_string(&plan_path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let counts = db_counts(&instance.db_path()).unwrap_or_default();
    let mut grown = Vec::new();
    for table in ["messages", "receipts", "audit"] {
        let baseline = plan.acumen_db_counts.get(table).and_then(Value::as_i64).unwrap_or(0);
        let now = counts.get(table).and_then(Value::as_i64).unwrap_or(0);
        if now > baseline { grown.push(format!("{table}: {baseline} -> {now}")); }
    }
    if !grown.is_empty() && !force {
        return Err(format!("迁移后已写入新数据（{}）；确认丢弃请加 --force 再执行回退（会先暂存到 backups/post-rollback2-*）", grown.join("，")));
    }
    let stamp = now_secs();
    let post = instance.backups_dir().join(format!("post-rollback2-{stamp}"));
    ensure_dir(&post).map_err(|e| e.to_string())?;
    for (name, path) in [("config.toml", instance.config_path()), ("state", instance.state_dir()), ("data", instance.data_dir()), ("packages", instance.packages_dir()), ("resources", instance.root.join("resources")), ("trust", instance.root.join("trust"))] {
        if path.exists() {
            if path.is_dir() { let _ = copy_tree(&path, &post.join(name)); }
            else { let _ = std::fs::copy(&path, post.join(name)); }
        }
    }
    for path in [instance.config_path(), instance.state_dir().join("migration2.json"), instance.state_dir().join("packages.json"), instance.state_dir().join("catalog.json"), instance.state_dir().join("tuf")] {
        if path.is_dir() { let _ = std::fs::remove_dir_all(&path); } else { let _ = std::fs::remove_file(&path); }
    }
    for dir in [instance.data_dir(), instance.packages_dir(), instance.root.join("resources"), instance.root.join("trust")] {
        if dir.exists() { let _ = std::fs::remove_dir_all(&dir); }
    }
    let pre = PathBuf::from(&state.pre_migration_dir);
    for (name, path) in [("config.toml", instance.config_path()), ("state", instance.state_dir()), ("data", instance.data_dir()), ("packages", instance.packages_dir()), ("resources", instance.root.join("resources")), ("trust", instance.root.join("trust"))] {
        let src = pre.join(name);
        if src.is_dir() { let _ = copy_tree(&src, &path); } else if src.is_file() { let _ = std::fs::copy(&src, &path); }
    }
    let _ = std::fs::remove_file(instance.state_dir().join("migration2.json"));
    Ok(json!({"ok": true, "rolled_back": true, "plan_id": state.plan_id, "stashed_to": post, "forced": force, "grown": grown}))
}
