//! 宿主包安装/卸载/回滚编排；包格式、签名与信任校验核心位于 acumen-package。
#![allow(clippy::too_many_arguments, dead_code)]

use crate::config::HostConfig;
use crate::crypto::TrustEnvelope;
use crate::instance::Instance;
use crate::util::{atomic_write, ensure_dir, fsync_dir, now_secs, sha256_hex};
use acumen_package::pkg::{self as core, PlatformEnv};
use acumen_proto::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};

pub use acumen_package::pkg::{InstalledPackage, PackFile, VerifiedPackage};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct InstalledState(pub acumen_package::InstalledState);

impl Deref for InstalledState {
    type Target = acumen_package::InstalledState;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl DerefMut for InstalledState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl From<acumen_package::InstalledState> for InstalledState {
    fn from(value: acumen_package::InstalledState) -> Self {
        Self(value)
    }
}

impl InstalledState {
    pub fn load(instance: &Instance) -> Result<Self, String> {
        acumen_package::InstalledState::load_at(&instance.state_dir().join("packages.json"))
            .map(Self)
    }
    pub fn save(&self, instance: &Instance) -> Result<(), String> {
        self.0.save_at(&instance.state_dir().join("packages.json"))
    }
    pub fn version_dir(&self, instance: &Instance, id: &str, version: &str) -> std::path::PathBuf {
        acumen_package::InstalledState::version_dir_at(&instance.packages_dir(), id, version)
    }
    pub fn package_for_feature(&self, feature: &str) -> Option<&InstalledPackage> {
        self.0.package_for_feature(feature)
    }
    pub fn packages_map(&self) -> &BTreeMap<String, InstalledPackage> {
        &self.0.packages
    }
}

fn platform_env() -> PlatformEnv {
    PlatformEnv {
        arch: std::env::consts::ARCH.to_string(),
        os: if cfg!(target_os = "android") {
            "android".into()
        } else {
            std::env::consts::OS.to_string()
        },
        page_size: crate::doctor::page_size(),
        android_api: crate::doctor::android_api(),
    }
}

pub fn pack(
    source: &Manifest,
    files: Vec<PackFile>,
    publisher_key_id: &str,
    signer_seed_hex: &str,
) -> Result<Vec<u8>, String> {
    core::pack(source, files, publisher_key_id, signer_seed_hex)
}

pub fn verify_package<'a>(
    bytes: &'a [u8],
    trust: &TrustEnvelope,
) -> Result<VerifiedPackage<'a>, String> {
    core::verify_package(bytes, trust, &platform_env())
}

pub fn verify_package_any_platform<'a>(
    bytes: &'a [u8],
    trust: &TrustEnvelope,
) -> Result<VerifiedPackage<'a>, String> {
    core::verify_package_any_platform(bytes, trust, &platform_env())
}

pub fn check_platform(manifest: &Manifest) -> Result<(), String> {
    core::check_platform(manifest, &platform_env())
}

pub fn check_platform_req(req: &acumen_proto::PlatformReq) -> Result<(), String> {
    core::check_platform_req(req, &platform_env())
}

#[derive(Debug, Clone, Serialize)]
pub struct InstallOutcome {
    pub id: String,
    pub version: String,
    pub version_epoch: u32,
    pub previous: Option<String>,
    pub features: Vec<String>,
    pub permissions_added: Vec<String>,
    pub config_seeded: Vec<String>,
    pub generation: u64,
    pub changed: bool,
    pub warnings: Vec<String>,
}

pub fn install_bytes(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    bytes: &[u8],
    trust: &TrustEnvelope,
    source: &str,
    allow_downgrade: bool,
) -> Result<InstallOutcome, String> {
    install_bytes_inner(
        instance,
        state,
        config,
        bytes,
        trust,
        source,
        allow_downgrade,
        true,
        false,
    )
}

/// 批量安装：所有包共用一次 config/packages 持久化，避免逐包重写 O(n²)。
/// 中途失败时先落盘已成功的包，再返回错误，保持单包安装的崩溃语义。
pub fn install_batch(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    entries: &[(String, Vec<u8>)],
    trust: &TrustEnvelope,
    allow_downgrade: bool,
) -> Result<Vec<InstallOutcome>, String> {
    let mut outcomes = Vec::new();
    let mut state_changed = false;
    let mut config_changed = false;
    for (source, bytes) in entries {
        match install_bytes_inner(
            instance,
            state,
            config,
            bytes,
            trust,
            source,
            allow_downgrade,
            false,
            true,
        ) {
            Ok(outcome) => {
                if outcome.changed {
                    state_changed = true;
                }
                if !outcome.config_seeded.is_empty() {
                    config_changed = true;
                }
                outcomes.push(outcome);
            }
            Err(err) => {
                if config_changed {
                    config.save(&instance.config_path())?;
                }
                if state_changed {
                    state.save(instance)?;
                }
                return Err(err);
            }
        }
    }
    if state_changed {
        for outcome in outcomes.iter().filter(|o| o.changed) {
            if let Some(pkg) = state.packages.get(&outcome.id) {
                let dir = state.version_dir(instance, &outcome.id, &pkg.version);
                sync_tree(&dir);
                if let Some(parent) = dir.parent() {
                    fsync_dir(parent);
                }
            }
        }
        fsync_dir(&instance.packages_dir());
    }
    if config_changed {
        config.save(&instance.config_path())?;
    }
    if state_changed {
        state.save(instance)?;
    }
    Ok(outcomes)
}

/// 批量安装但逐项返回结果：单个包失败不会中断其它包的安装，全部完成后统一落盘并同步文件系统。
/// 返回 (逐项结果, 是否有包发生变化)，供宿主在一次事务与一次 reconcile 内完成批量安装。
pub fn install_batch_each(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    entries: &[(String, Vec<u8>)],
    trust: &TrustEnvelope,
    allow_downgrade: bool,
) -> Result<(Vec<Result<InstallOutcome, String>>, bool), String> {
    let mut results: Vec<Result<InstallOutcome, String>> = Vec::with_capacity(entries.len());
    let mut state_changed = false;
    let mut config_changed = false;
    for (source, bytes) in entries {
        match install_bytes_inner(
            instance,
            state,
            config,
            bytes,
            trust,
            source,
            allow_downgrade,
            false,
            true,
        ) {
            Ok(outcome) => {
                if outcome.changed {
                    state_changed = true;
                }
                if !outcome.config_seeded.is_empty() {
                    config_changed = true;
                }
                results.push(Ok(outcome));
            }
            Err(err) => results.push(Err(err)),
        }
    }
    if state_changed {
        for outcome in results
            .iter()
            .filter_map(|r| r.as_ref().ok())
            .filter(|o| o.changed)
        {
            if let Some(pkg) = state.packages.get(&outcome.id) {
                let dir = state.version_dir(instance, &outcome.id, &pkg.version);
                sync_tree(&dir);
                if let Some(parent) = dir.parent() {
                    fsync_dir(parent);
                }
            }
        }
        fsync_dir(&instance.packages_dir());
    }
    if config_changed {
        config.save(&instance.config_path())?;
    }
    if state_changed {
        state.save(instance)?;
    }
    Ok((results, state_changed))
}

fn sync_tree(dir: &std::path::Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Ok(file) = std::fs::File::open(&path) {
                    let _ = file.sync_all();
                }
            } else if path.is_dir() {
                sync_tree(&path);
            }
        }
    }
    fsync_dir(dir);
}

pub(crate) fn install_bytes_inner(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    bytes: &[u8],
    trust: &TrustEnvelope,
    source: &str,
    allow_downgrade: bool,
    persist: bool,
    deferred_sync: bool,
) -> Result<InstallOutcome, String> {
    let verified = verify_package(bytes, trust)?;
    let manifest = verified.manifest.clone();
    let package_sha = sha256_hex(bytes);
    let mut warnings = Vec::new();
    let own_features = manifest.feature_ids();
    for req in &manifest.requires {
        if own_features.contains(&req.id) {
            continue;
        }
        let satisfied = state
            .package_for_feature(&req.id)
            .filter(|pkg| version_satisfies(&pkg.version, &req.version))
            .is_some();
        if !satisfied {
            if req.optional {
                warnings.push(format!(
                    "缺少可选依赖 {}（{}），将降级：{}",
                    req.id, req.reason, req.fallback
                ));
            } else {
                return Err(format!("缺少必需依赖 {} {}", req.id, req.version));
            }
        }
    }

    let old = state.packages.get(&manifest.id).cloned();
    if let Some(prev) = &old {
        if prev.version == manifest.version
            && prev.version_epoch == manifest.version_epoch
            && prev.package_sha256 == package_sha
        {
            return Ok(InstallOutcome {
                id: manifest.id.clone(),
                version: manifest.version.clone(),
                version_epoch: manifest.version_epoch,
                previous: Some(prev.version.clone()),
                features: own_features,
                permissions_added: vec![],
                config_seeded: vec![],
                generation: state.generation,
                changed: false,
                warnings,
            });
        }
        let new_ver = Semver::parse(&manifest.version).ok_or("invalid package version")?;
        let old_ver = Semver::parse(&prev.version).ok_or("invalid installed version")?;
        if (manifest.version_epoch < prev.version_epoch
            || (manifest.version_epoch == prev.version_epoch && new_ver < old_ver))
            && !allow_downgrade
        {
            return Err(format!(
                "拒绝降级：已装 {}，包为 {}；如确需降级请显式加 --allow-downgrade",
                prev.version, manifest.version
            ));
        }
    }
    let fast_sync = crate::util::env_var("ACUMEN_FAST_INSTALL").ok().as_deref() == Some("1");
    let staging = instance.packages_dir().join(format!(
        ".staging-{}-{}",
        manifest.id,
        crate::util::random_hex(4)
    ));
    let _ = std::fs::remove_dir_all(&staging);
    ensure_dir(&staging).map_err(|e| format!("create staging: {e}"))?;
    for (decl, data) in &verified.files {
        let path = staging.join(&decl.path);
        if let Some(parent) = path.parent() {
            ensure_dir(parent).map_err(|e| format!("create dir: {e}"))?;
        }
        let mode = if decl.mode & 0o111 != 0 { 0o755 } else { 0o644 };
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(mode);
        }
        #[cfg(not(unix))]
        let _ = mode;
        let mut file = opts
            .open(&path)
            .map_err(|e| format!("write {}: {e}", decl.path))?;
        use std::io::Write;
        file.write_all(data)
            .map_err(|e| format!("write {}: {e}", decl.path))?;
        if !fast_sync && !deferred_sync {
            file.sync_all()
                .map_err(|e| format!("sync {}: {e}", decl.path))?;
        }
    }
    let manifest_json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    if deferred_sync {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o644);
        }
        let mut mf = opts
            .open(staging.join("manifest.json"))
            .map_err(|e| format!("write manifest: {e}"))?;
        mf.write_all(&manifest_json)
            .map_err(|e| format!("write manifest: {e}"))?;
    } else {
        atomic_write(&staging.join("manifest.json"), &manifest_json, 0o644)
            .map_err(|e| e.to_string())?;
        if !fast_sync {
            fsync_dir(&staging);
        }
    }
    let pkg_parent = instance.packages_dir().join(&manifest.id);
    ensure_dir(&pkg_parent).map_err(|e| format!("create package dir: {e}"))?;
    let target = pkg_parent.join(&manifest.version);
    if target.exists() {
        let existing: Option<Manifest> = std::fs::read_to_string(target.join("manifest.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Manifest>(&t).ok());
        if existing.as_ref() == Some(&manifest) {
            let files_ok = verified.files.iter().all(|(decl, _)| {
                std::fs::metadata(target.join(&decl.path))
                    .map(|m| m.len() == decl.size)
                    .unwrap_or(false)
            });
            if files_ok {
                let _ = std::fs::remove_dir_all(&staging);
            } else {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(format!(
                    "已存在的 {} {} 目录不完整，请先卸载或移除后重试",
                    manifest.id, manifest.version
                ));
            }
        } else {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(format!(
                "版本 {} 的目录已存在但内容不同，请提升版本号",
                manifest.version
            ));
        }
    } else {
        std::fs::rename(&staging, &target).map_err(|e| format!("commit version dir: {e}"))?;
        if !fast_sync && !deferred_sync {
            fsync_dir(&pkg_parent);
        }
    }
    let defaults = schema_defaults(&manifest.config);
    // 配置版本升级时的默认值迁移：仅当用户当前值仍等于旧版默认值（未自定义）时，
    // 才迁移到新版默认值；用户主动改过的值保持不变。
    let migrate_defaults = old
        .as_ref()
        .is_some_and(|prev| manifest.config_version > prev.manifest.config_version);
    let old_defaults: BTreeMap<String, serde_json::Value> = if migrate_defaults {
        old.as_ref()
            .map(|prev| {
                prev.manifest
                    .config
                    .iter()
                    .filter(|field| !field.default.is_null())
                    .map(|field| (field.key.clone(), field.default.clone()))
                    .collect()
            })
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let mut config_seeded = Vec::new();
    for feature in &own_features {
        let mut table = config.plugin_table(feature);
        let mut changed = !config.plugins.contains_key(feature);
        if let Some(obj) = defaults.as_object() {
            for (key, value) in obj {
                if value.is_null() {
                    continue;
                }
                if !table.contains_key(key) {
                    if let Some(t) = json_to_toml(value) {
                        table.insert(key.clone(), t);
                        changed = true;
                    }
                } else if migrate_defaults
                    && let Some(old_default) = old_defaults.get(key)
                    && old_default != value
                    && json_to_toml(old_default).as_ref() == table.get(key)
                    && let Some(new_default) = json_to_toml(value)
                {
                    table.insert(key.clone(), new_default);
                    changed = true;
                }
            }
        }
        if !table.contains_key("enabled") {
            table.insert("enabled".into(), toml::Value::Boolean(true));
            changed = true;
        }
        if changed {
            config.set_plugin_config(feature, table);
            config_seeded.push(feature.clone());
        }
    }
    if persist && !config_seeded.is_empty() {
        config.save(&instance.config_path())?;
    }
    let permissions_added: Vec<String> = manifest
        .permissions
        .iter()
        .filter(|p| {
            old.as_ref()
                .is_none_or(|o| !o.manifest.permissions.contains(p))
        })
        .cloned()
        .collect();
    let mut previous_versions = old
        .as_ref()
        .map(|o| o.previous_versions.clone())
        .unwrap_or_default();
    if let Some(prev) = &old
        && prev.version != manifest.version
        && !previous_versions.contains(&prev.version)
    {
        previous_versions.push(prev.version.clone());
    }
    let pkg_id = manifest.id.clone();
    let pkg_version = manifest.version.clone();
    let pkg_epoch = manifest.version_epoch;
    let package = InstalledPackage {
        id: pkg_id.clone(),
        version: pkg_version.clone(),
        version_epoch: pkg_epoch,
        manifest,
        package_sha256: package_sha,
        file_size: bytes.len() as u64,
        installed_at: now_secs() as u64,
        previous_versions,
        source: source.to_string(),
        features: own_features.clone(),
        pinned: old.as_ref().is_some_and(|o| o.pinned),
    };
    let previous = old.as_ref().map(|o| o.version.clone());
    state.packages.insert(pkg_id.clone(), package);
    state.generation += 1;
    if persist {
        state.save(instance)?;
    }
    Ok(InstallOutcome {
        id: pkg_id,
        version: pkg_version,
        version_epoch: pkg_epoch,
        previous,
        features: own_features,
        permissions_added,
        config_seeded,
        generation: state.generation,
        changed: true,
        warnings,
    })
}

fn json_to_toml(value: &serde_json::Value) -> Option<toml::Value> {
    Some(match value {
        serde_json::Value::Null => return None,
        serde_json::Value::Bool(b) => toml::Value::Boolean(*b),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                toml::Value::Integer(i)
            } else {
                toml::Value::Float(n.as_f64()?)
            }
        }
        serde_json::Value::String(s) => toml::Value::String(s.clone()),
        serde_json::Value::Array(items) => {
            toml::Value::Array(items.iter().filter_map(json_to_toml).collect())
        }
        serde_json::Value::Object(map) => {
            let mut table = toml::Table::new();
            for (k, v) in map {
                if let Some(t) = json_to_toml(v) {
                    table.insert(k.clone(), t);
                }
            }
            toml::Value::Table(table)
        }
    })
}

fn remove_package(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    id: &str,
) -> Result<String, String> {
    let package_id = if state.packages.contains_key(id) {
        id.to_string()
    } else {
        state
            .packages
            .iter()
            .find_map(|(key, pkg)| {
                pkg.manifest
                    .feature_ids()
                    .iter()
                    .any(|f| f == id)
                    .then(|| key.clone())
            })
            .ok_or_else(|| format!("package {id} is not installed"))?
    };
    let Some(pkg) = state.packages.remove(&package_id) else {
        return Err(format!("package {package_id} is not installed"));
    };
    state.generation += 1;
    for feature in pkg.manifest.feature_ids() {
        config.set_plugin_enabled(&feature, false);
    }
    let dir = instance.packages_dir().join(&package_id);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(format!(
        "uninstalled {package_id} {} (data and config preserved)",
        pkg.version
    ))
}

pub fn uninstall(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    id: &str,
) -> Result<String, String> {
    let message = remove_package(instance, state, config, id)?;
    state.save(instance)?;
    config.save(&instance.config_path())?;
    Ok(message)
}

/// 批量卸载：所有成功项共用一次状态与配置落盘，避免逐包原子写造成的 O(n²) I/O。
/// 单个 ID 失败不会中断其他项；返回逐项结果，保持与单包卸载相同的配置/数据保留语义。
pub fn uninstall_batch(
    instance: &Instance,
    state: &mut InstalledState,
    config: &mut HostConfig,
    ids: &[String],
) -> Result<Vec<(String, Result<String, String>)>, String> {
    let mut unique: Vec<String> = Vec::new();
    for id in ids {
        let id = id.trim();
        if !id.is_empty() && !unique.iter().any(|x| x == id) {
            unique.push(id.to_string());
        }
    }
    let mut results = Vec::with_capacity(unique.len());
    let mut changed = false;
    for id in unique {
        match remove_package(instance, state, config, &id) {
            Ok(message) => {
                changed = true;
                results.push((id, Ok(message)));
            }
            Err(error) => results.push((id, Err(error))),
        }
    }
    if changed {
        if let Err(error) = state.save(instance) {
            return Err(error);
        }
        if let Err(error) = config.save(&instance.config_path()) {
            return Err(error);
        }
    }
    Ok(results)
}

pub fn rollback_package(
    instance: &Instance,
    state: &mut InstalledState,
    id: &str,
    recorded_schema: u32,
) -> Result<InstallOutcome, String> {
    let pkg = state
        .packages
        .get(id)
        .cloned()
        .ok_or_else(|| format!("package {id} is not installed"))?;
    let target = pkg
        .previous_versions
        .last()
        .cloned()
        .ok_or("no previous version to roll back to")?;
    let dir = state.version_dir(instance, id, &target);
    let manifest_path = dir.join("manifest.json");
    if !manifest_path.exists() {
        return Err(format!(
            "rollback target {id} {target} is missing from disk"
        ));
    }
    let manifest: Manifest =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    manifest.validate().map_err(|e| e.join("; "))?;
    if recorded_schema > 0 && manifest.state_schema < recorded_schema {
        return Err(format!(
            "rollback refused: data schema {recorded_schema} is newer than {id} {target} understands ({}); export data or upgrade the host first",
            manifest.state_schema
        ));
    }
    let mut updated = pkg.clone();
    updated.previous_versions.pop();
    updated.previous_versions.push(pkg.version.clone());
    updated.version = target.clone();
    updated.version_epoch = manifest.version_epoch;
    updated.manifest = manifest;
    updated.source = "rollback".into();
    let features = updated.manifest.feature_ids();
    updated.features = features.clone();
    let previous = Some(pkg.version);
    let rollback_epoch = updated.version_epoch;
    state.packages.insert(id.to_string(), updated);
    state.generation += 1;
    state.save(instance)?;
    Ok(InstallOutcome {
        id: id.to_string(),
        version: target,
        version_epoch: rollback_epoch,
        previous,
        features,
        permissions_added: vec![],
        config_seeded: vec![],
        generation: state.generation,
        changed: true,
        warnings: vec![],
    })
}
