#![allow(clippy::type_complexity, dead_code)]
use crate::app::App;
use crate::util::{atomic_write, now_secs, sha256_hex};
use acumen_proto::{Semver, canonical_json};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

fn parse_expires(text: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(text)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| format!("bad expires {text}: {e}"))
}

fn check_expiry(signed: &Value, what: &str) -> Result<(), String> {
    let expires = signed
        .get("expires")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{what} missing expires"))?;
    let when = parse_expires(expires)?;
    if when <= Utc::now() {
        return Err(format!("{what} metadata expired at {expires}"));
    }
    Ok(())
}

fn role_keys(
    root_signed: &Value,
    role: &str,
) -> Result<(Map<String, Value>, Vec<String>, usize), String> {
    let keys = root_signed
        .pointer("/keys")
        .and_then(Value::as_object)
        .cloned()
        .ok_or("root has no keys")?;
    let role_obj = root_signed
        .pointer(&format!("/roles/{role}"))
        .ok_or_else(|| format!("root has no role {role}"))?;
    let keyids: Vec<String> = role_obj
        .get("keyids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let threshold = role_obj
        .get("threshold")
        .and_then(Value::as_u64)
        .unwrap_or(1) as usize;
    Ok((keys, keyids, threshold))
}

fn verify_meta(
    meta: &Value,
    keys: &Map<String, Value>,
    keyids: &[String],
    threshold: usize,
    what: &str,
) -> Result<(), String> {
    let signed = meta
        .get("signed")
        .ok_or_else(|| format!("{what} has no signed body"))?;
    let signatures = meta
        .get("signatures")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{what} has no signatures"))?;
    let payload = canonical_json(signed).into_bytes();
    let mut valid: HashSet<String> = HashSet::new();
    for sig in signatures {
        let Some(keyid) = sig.get("keyid").and_then(Value::as_str) else {
            continue;
        };
        if !keyids.iter().any(|k| k == keyid) || valid.contains(keyid) {
            continue;
        }
        let Some(public) = keys
            .get(keyid)
            .and_then(|k| k.pointer("/keyval/public"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if crate::crypto::key_id(public) != keyid {
            continue;
        }
        if let Some(sig_hex) = sig.get("sig").and_then(Value::as_str)
            && crate::crypto::verify_bytes(public, &payload, sig_hex).is_ok()
        {
            valid.insert(keyid.to_string());
        }
    }
    if valid.len() >= threshold.max(1) {
        Ok(())
    } else {
        Err(format!(
            "{what}: signature threshold not met ({}/{})",
            valid.len(),
            threshold
        ))
    }
}

fn verify_role_meta(
    meta: &Value,
    root_signed: &Value,
    role: &str,
    what: &str,
) -> Result<(), String> {
    let (keys, keyids, threshold) = role_keys(root_signed, role)?;
    verify_meta(meta, &keys, &keyids, threshold, what)
}

pub(crate) fn repo_list(app: &App) -> Vec<String> {
    let repos = app
        .config
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .update
        .repositories
        .clone();
    if !repos.is_empty() {
        return repos;
    }
    if let Ok(env_repo) = crate::util::env_var("ACUMEN_REPO")
        && !env_repo.trim().is_empty()
    {
        return vec![env_repo.trim().to_string()];
    }
    Vec::new()
}

pub(crate) async fn fetch_from(
    base: &str,
    rel: &str,
    max: usize,
    timeout_secs: u64,
) -> Result<Vec<u8>, String> {
    let base = base.trim_end_matches('/');
    if let Some(root) = base.strip_prefix("file://") {
        let path = PathBuf::from(root).join(rel);
        let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        if bytes.len() > max {
            return Err("content too large".into());
        }
        return Ok(bytes);
    }
    if base.starts_with('/') {
        let path = PathBuf::from(base).join(rel);
        let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        if bytes.len() > max {
            return Err("content too large".into());
        }
        return Ok(bytes);
    }
    let url = format!("{base}/{rel}");
    let client = crate::http::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("GET {url}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {} for {url}", status.as_u16()));
    }
    if let Some(len) = response.content_length()
        && len > max as u64
    {
        return Err(format!("{url} too large ({len})"));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("read {url}: {e}"))?;
    if bytes.len() > max {
        return Err(format!("{url} too large"));
    }
    Ok(bytes.to_vec())
}

async fn fetch_first(repos: &[String], rel: &str, max: usize) -> Result<(Vec<u8>, String), String> {
    if repos.is_empty() {
        return Err("没有配置更新源（update.repositories）".into());
    }
    let mut last = String::new();
    for base in repos {
        match fetch_from(base, rel, max, 20).await {
            Ok(bytes) => return Ok((bytes, base.clone())),
            Err(error) => last = format!("{base}: {error}"),
        }
    }
    Err(last)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct TufState {
    pub root_version: u64,
    pub timestamp_version: u64,
    pub snapshot_version: u64,
    pub targets_version: u64,
    pub updated_at: i64,
}

fn tuf_dir(app: &App) -> PathBuf {
    app.instance.state_dir().join("tuf")
}

fn read_tuf_state(app: &App) -> TufState {
    std::fs::read_to_string(tuf_dir(app).join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn cached_root_meta(app: &App) -> Option<Value> {
    std::fs::read_to_string(tuf_dir(app).join("root.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| v.get("signed").is_some())
}

fn cached_root_matches_trust(app: &App) -> bool {
    cached_root_meta(app)
        .map(|candidate| {
            candidate.pointer("/signed/roles/root/keyids")
                == app.trust.tuf.pointer("/signed/roles/root/keyids")
        })
        .unwrap_or(true)
}

fn trusted_root_meta(app: &App) -> Value {
    let embedded = app.trust.tuf.clone();
    match cached_root_meta(app) {
        Some(candidate) if cached_root_matches_trust(app) => candidate,
        _ => embedded,
    }
}

fn targets_entries(targets_signed: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let Some(map) = targets_signed.get("targets").and_then(Value::as_object) else {
        return out;
    };
    for (name, entry) in map {
        let custom = entry.get("custom").cloned().unwrap_or(Value::Null);
        let kind = custom.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind != "package" {
            continue;
        }
        let sha = entry
            .pointer("/hashes/sha256")
            .and_then(Value::as_str)
            .unwrap_or("");
        if sha.len() != 64 {
            continue;
        }
        out.push(json!({
            "id": custom.get("package_id").and_then(Value::as_str).unwrap_or(name),
            "version": custom.get("version").and_then(Value::as_str).unwrap_or("0.0.0"),
            "version_epoch": custom.get("version_epoch").and_then(Value::as_u64).unwrap_or(0),
            "display_name": custom.get("display_name").and_then(Value::as_str).unwrap_or(""),
            "summary": custom.get("summary").and_then(Value::as_str).unwrap_or(""),
            "tagline": custom.get("tagline").and_then(Value::as_str).unwrap_or(""),
            "section": custom.get("section").and_then(Value::as_str).unwrap_or(""),
            "rank": custom.get("rank").and_then(Value::as_u64).unwrap_or(50),
            "panel_count": custom.get("panel_count").and_then(Value::as_u64).unwrap_or(0),
            "features": custom.get("features").cloned().unwrap_or(json!([])),
            "permissions": custom.get("permissions").cloned().unwrap_or(json!([])),
            "requires": custom.get("requires").cloned().unwrap_or(json!([])),
            "channel": custom.get("channel").and_then(Value::as_str).unwrap_or("stable"),
            "config_version": custom.get("config_version").cloned().unwrap_or(json!(1)),
            "state_schema": custom.get("state_schema").cloned().unwrap_or(json!(1)),
            "min_host": custom.get("min_host").cloned().unwrap_or(Value::Null),
            "platform": custom.get("platform").cloned().unwrap_or(Value::Null),
            "protocol": custom.get("protocol").cloned().unwrap_or(Value::Null),
            "size": entry.get("length").and_then(Value::as_u64).unwrap_or(0),
            "sha256": sha,
            "filename": custom.get("filename").and_then(Value::as_str).unwrap_or(name),
            "target": name,
        }));
    }
    out
}

fn is_not_found(error: &str) -> bool {
    error.contains("404") || error.contains("No such file") || error.contains("os error 2")
}

fn check_meta_bytes(bytes: &[u8], meta: &Value, what: &str) -> Result<(), String> {
    if let Some(len) = meta.get("length").and_then(Value::as_u64)
        && bytes.len() as u64 != len
    {
        return Err(format!("{what}: length mismatch {} != {len}", bytes.len()));
    }
    if let Some(hash) = meta.pointer("/hashes/sha256").and_then(Value::as_str)
        && sha256_hex(bytes) != hash
    {
        return Err(format!("{what}: sha256 mismatch"));
    }
    Ok(())
}

pub async fn refresh(app: &App) -> Result<Value, String> {
    let repos = repo_list(app);
    if repos.is_empty() {
        return Err("没有配置更新源（update.repositories 或 ACUMEN_REPO）".into());
    }
    let mut root_meta = trusted_root_meta(app);
    let mut root_signed = root_meta
        .get("signed")
        .cloned()
        .ok_or("trusted root has no signed body")?;
    if root_signed.get("_type").and_then(Value::as_str) != Some("root") {
        return Err("trusted root is not root metadata".into());
    }
    check_expiry(&root_signed, "root")?;
    verify_role_meta(&root_meta, &root_signed, "root", "trusted root")?;
    for _ in 0..10 {
        let current_version = root_signed
            .get("version")
            .and_then(Value::as_u64)
            .unwrap_or(1);
        let next = current_version + 1;
        let rel = format!("metadata/{next}.root.json");
        match fetch_first(&repos, &rel, 256 * 1024).await {
            Ok((bytes, _)) => {
                let candidate: Value =
                    serde_json::from_slice(&bytes).map_err(|e| format!("root {next}: {e}"))?;
                let signed = candidate
                    .get("signed")
                    .cloned()
                    .ok_or("new root missing signed")?;
                if signed.get("_type").and_then(Value::as_str) != Some("root")
                    || signed.get("version").and_then(Value::as_u64) != Some(next)
                {
                    return Err(format!("root {next}: bad type/version"));
                }
                check_expiry(&signed, &format!("root {next}"))?;
                verify_role_meta(
                    &candidate,
                    &root_signed,
                    "root",
                    &format!("root {next} (old keys)"),
                )?;
                verify_role_meta(
                    &candidate,
                    &signed,
                    "root",
                    &format!("root {next} (new keys)"),
                )?;
                root_meta = candidate;
                root_signed = signed;
            }
            Err(error) if is_not_found(&error) => break,
            Err(error) => return Err(error),
        }
    }
    // 信任根轮换后旧缓存中的版本号会高于新仓库，清空本地 TUF 进度避免误判回滚。
    let mut tstate = if cached_root_matches_trust(app) {
        read_tuf_state(app)
    } else {
        TufState::default()
    };
    let (ts_bytes, _) = fetch_first(&repos, "metadata/timestamp.json", 256 * 1024).await?;
    let timestamp: Value =
        serde_json::from_slice(&ts_bytes).map_err(|e| format!("timestamp: {e}"))?;
    let ts_signed = timestamp
        .get("signed")
        .cloned()
        .ok_or("timestamp missing signed")?;
    if ts_signed.get("_type").and_then(Value::as_str) != Some("timestamp") {
        return Err("timestamp: bad type".into());
    }
    verify_role_meta(&timestamp, &root_signed, "timestamp", "timestamp")?;
    check_expiry(&ts_signed, "timestamp")?;
    let ts_ver = ts_signed
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("timestamp version missing")?;
    if ts_ver < tstate.timestamp_version {
        return Err(format!(
            "timestamp rollback refused: {ts_ver} < {}",
            tstate.timestamp_version
        ));
    }
    let snap_meta = ts_signed
        .pointer("/meta/snapshot.json")
        .cloned()
        .ok_or("timestamp has no snapshot meta")?;
    let snap_ver = snap_meta
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("snapshot meta version missing")?;
    let snap_rel = format!("metadata/{snap_ver}.snapshot.json");
    let (snap_bytes, _) = fetch_first(&repos, &snap_rel, 4 * 1024 * 1024).await?;
    check_meta_bytes(&snap_bytes, &snap_meta, "snapshot")?;
    let snapshot: Value =
        serde_json::from_slice(&snap_bytes).map_err(|e| format!("snapshot: {e}"))?;
    let snap_signed = snapshot
        .get("signed")
        .cloned()
        .ok_or("snapshot missing signed")?;
    if snap_signed.get("_type").and_then(Value::as_str) != Some("snapshot")
        || snap_signed.get("version").and_then(Value::as_u64) != Some(snap_ver)
    {
        return Err("snapshot: bad type/version".into());
    }
    verify_role_meta(&snapshot, &root_signed, "snapshot", "snapshot")?;
    check_expiry(&snap_signed, "snapshot")?;
    if snap_ver < tstate.snapshot_version {
        return Err(format!(
            "snapshot rollback refused: {snap_ver} < {}",
            tstate.snapshot_version
        ));
    }
    let tgt_meta = snap_signed
        .pointer("/meta/targets.json")
        .cloned()
        .ok_or("snapshot has no targets meta")?;
    let tgt_ver = tgt_meta
        .get("version")
        .and_then(Value::as_u64)
        .ok_or("targets meta version missing")?;
    let tgt_rel = format!("metadata/{tgt_ver}.targets.json");
    let (tgt_bytes, _) = fetch_first(&repos, &tgt_rel, 8 * 1024 * 1024).await?;
    check_meta_bytes(&tgt_bytes, &tgt_meta, "targets")?;
    let targets_meta: Value =
        serde_json::from_slice(&tgt_bytes).map_err(|e| format!("targets: {e}"))?;
    let targets_signed = targets_meta
        .get("signed")
        .cloned()
        .ok_or("targets missing signed")?;
    if targets_signed.get("_type").and_then(Value::as_str) != Some("targets")
        || targets_signed.get("version").and_then(Value::as_u64) != Some(tgt_ver)
    {
        return Err("targets: bad type/version".into());
    }
    verify_role_meta(&targets_meta, &root_signed, "targets", "targets")?;
    check_expiry(&targets_signed, "targets")?;
    if tgt_ver < tstate.targets_version {
        return Err(format!(
            "targets rollback refused: {tgt_ver} < {}",
            tstate.targets_version
        ));
    }
    let entries = targets_entries(&targets_signed);
    let visible = converge_entries(
        entries.clone(),
        &app.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .update
            .channel,
        &host_version(),
    );
    let dir = tuf_dir(app);
    let _ = std::fs::create_dir_all(&dir);
    let root_ver = root_signed
        .get("version")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    atomic_write(
        &dir.join("root.json"),
        serde_json::to_string_pretty(&root_meta)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    atomic_write(
        &dir.join("timestamp.json"),
        serde_json::to_string_pretty(&timestamp)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    atomic_write(
        &dir.join("snapshot.json"),
        serde_json::to_string_pretty(&snapshot)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    atomic_write(
        &dir.join("targets.json"),
        serde_json::to_string_pretty(&targets_meta)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    let new_state = TufState {
        root_version: root_ver.max(tstate.root_version),
        timestamp_version: ts_ver.max(tstate.timestamp_version),
        snapshot_version: snap_ver.max(tstate.snapshot_version),
        targets_version: tgt_ver.max(tstate.targets_version),
        updated_at: now_secs(),
    };
    atomic_write(
        &dir.join("state.json"),
        serde_json::to_string_pretty(&new_state)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    tstate = new_state;
    let catalog =
        json!({"updated_at": tstate.updated_at, "repositories": repos, "packages": entries});
    atomic_write(
        &app.instance.state_dir().join("catalog.json"),
        serde_json::to_string_pretty(&catalog)
            .unwrap_or_default()
            .as_bytes(),
        0o600,
    )
    .map_err(|e| e.to_string())?;
    let remote = crate::coreupdate::refresh_remote(app).await;
    Ok(json!({
        "updated": true,
        "root_version": tstate.root_version,
        "timestamp_version": tstate.timestamp_version,
        "snapshot_version": tstate.snapshot_version,
        "targets_version": tstate.targets_version,
        "packages": visible,
        "history_count": entries.len(),
        "console": remote.get("console").cloned().unwrap_or(Value::Null),
        "core": remote.get("core").cloned().unwrap_or(Value::Null),
    }))
}

fn catalog_all(app: &App) -> Result<Vec<Value>, String> {
    let path = app.instance.state_dir().join("catalog.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return Ok(Vec::new()),
    };
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("parse catalog: {e}"))?;
    Ok(value
        .get("packages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn host_version() -> Semver {
    Semver::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Semver {
        major: 3,
        minor: 0,
        patch: 0,
    })
}

fn entry_platform_compatible(entry: &Value) -> bool {
    match entry.get("platform").filter(|v| !v.is_null()) {
        Some(platform) => serde_json::from_value::<acumen_proto::PlatformReq>(platform.clone())
            .map(|req| crate::pkg::check_platform_req(&req).is_ok())
            .unwrap_or(false),
        None => true,
    }
}

fn entry_protocol_compatible(entry: &Value) -> bool {
    match entry.get("protocol").filter(|v| !v.is_null()) {
        Some(protocol) => {
            let pmin = protocol.get("min").and_then(Value::as_u64).unwrap_or(1) as u32;
            let pmax = protocol.get("max").and_then(Value::as_u64).unwrap_or(1) as u32;
            !(pmax < acumen_proto::PROTOCOL_MIN || pmin > acumen_proto::PROTOCOL_MAX)
        }
        None => true,
    }
}

fn entry_min_host_compatible(entry: &Value, host: &Semver) -> bool {
    let Some(min_host) = entry
        .get("min_host")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    Semver::parse(min_host).is_none_or(|need| host >= &need)
}

fn entry_epoch_version(entry: &Value) -> (u64, Semver) {
    let epoch = entry
        .get("version_epoch")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let semver = Semver::parse(entry.get("version").and_then(Value::as_str).unwrap_or("0"))
        .unwrap_or(Semver {
            major: 0,
            minor: 0,
            patch: 0,
        });
    (epoch, semver)
}

/// 把 TUF targets 的原始条目收敛成当前宿主可见的最新目录：
/// 只保留兼容当前平台 / 协议 / min_host / 通道的条目，并按
/// `(version_epoch, semver)` 为每个包 id 取最高版本。历史全量仍可从
/// `catalog.json` 或 `update catalog --all` 读取。
pub fn converge_entries(entries: Vec<Value>, channel: &str, host: &Semver) -> Vec<Value> {
    let mut latest: std::collections::BTreeMap<String, ((u64, Semver), Value)> =
        std::collections::BTreeMap::new();
    for entry in entries {
        let entry_channel = entry
            .get("channel")
            .and_then(Value::as_str)
            .unwrap_or("stable");
        if entry_channel != channel {
            continue;
        }
        if !entry_platform_compatible(&entry)
            || !entry_protocol_compatible(&entry)
            || !entry_min_host_compatible(&entry, host)
        {
            continue;
        }
        let id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if id.is_empty() {
            continue;
        }
        let key = entry_epoch_version(&entry);
        match latest.get(&id) {
            Some((current, _)) if *current >= key => {}
            _ => {
                latest.insert(id, (key, entry));
            }
        }
    }
    latest.into_values().map(|(_, entry)| entry).collect()
}

struct CatalogCacheEntry {
    stamp: (u128, u64),
    channel: String,
    entries: Vec<Value>,
}

fn catalog_cache() -> &'static std::sync::Mutex<Option<CatalogCacheEntry>> {
    static C: std::sync::OnceLock<std::sync::Mutex<Option<CatalogCacheEntry>>> =
        std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(None))
}

fn catalog_stamp(app: &App) -> (u128, u64) {
    let path = app.instance.state_dir().join("catalog.json");
    std::fs::metadata(path)
        .ok()
        .map(|m| {
            let ns = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            (ns, m.len())
        })
        .unwrap_or((0, 0))
}

pub fn catalog(app: &App) -> Result<Vec<Value>, String> {
    let channel = app
        .config
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .update
        .channel
        .clone();
    let stamp = catalog_stamp(app);
    {
        let cache = catalog_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(hit) = cache.as_ref()
            && hit.stamp == stamp
            && hit.channel == channel
        {
            return Ok(hit.entries.clone());
        }
    }
    let raw = catalog_all(app)?;
    let entries = if raw.is_empty() {
        Vec::new()
    } else {
        converge_entries(raw, &channel, &host_version())
    };
    // 读取期间若发生原子替换则不缓存这一轮，避免旧内容顶新指纹。
    if catalog_stamp(app) == stamp {
        let mut cache = catalog_cache().lock().unwrap_or_else(|e| e.into_inner());
        *cache = Some(CatalogCacheEntry {
            stamp,
            channel,
            entries: entries.clone(),
        });
    }
    Ok(entries)
}

pub fn catalog_history(app: &App) -> Result<Vec<Value>, String> {
    catalog_all(app)
}

pub fn in_window(start: &str, end: &str) -> bool {
    if start.is_empty() || end.is_empty() {
        return true;
    }
    let now = chrono::Local::now().format("%H:%M").to_string();
    if start <= end {
        now.as_str() >= start && now.as_str() < end
    } else {
        now.as_str() >= start || now.as_str() < end
    }
}

fn parse_target_timeout(raw: Option<String>) -> u64 {
    raw.and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(600)
}

fn target_timeout_secs() -> u64 {
    parse_target_timeout(crate::util::env_var("ACUMEN_UPDATE_TARGET_TIMEOUT_SECS").ok())
}

async fn download_target(repos: &[String], entry: &Value) -> Result<Vec<u8>, String> {
    let sha = entry
        .get("sha256")
        .and_then(Value::as_str)
        .ok_or("target has no sha256")?;
    let filename = entry
        .get("filename")
        .and_then(Value::as_str)
        .ok_or("target has no filename")?;
    let size = entry.get("size").and_then(Value::as_u64).unwrap_or(0) as usize;
    let max = (size + 1024).min(96 * 1024 * 1024);
    let rel = format!("targets/{sha}.{filename}");
    let mut last = String::new();
    for base in repos {
        match fetch_from(base, &rel, max, target_timeout_secs()).await {
            Ok(bytes) => {
                if bytes.len() != size {
                    last = format!("{base}: size mismatch {} != {size}", bytes.len());
                    continue;
                }
                if sha256_hex(&bytes) != sha {
                    last = format!("{base}: sha256 mismatch");
                    continue;
                }
                return Ok(bytes);
            }
            Err(error) => last = format!("{base}: {error}"),
        }
    }
    Err(format!("download {rel} failed: {last}"))
}

pub async fn apply(
    app: &Arc<App>,
    id_filter: Option<&str>,
    accept_major: bool,
) -> Result<Value, String> {
    let ids = id_filter.map(|s| vec![s.to_string()]);
    apply_many(app, ids.as_deref(), accept_major, None, 0).await
}

/// 批量应用更新/安装：同一批下载完成后共用一次事务与一次 reconcile。
/// `defer_id` 命中的包（通常是正在执行聊天指令的更新插件自身）会延迟到回复发出后再安装。
pub async fn apply_many(
    app: &Arc<App>,
    ids: Option<&[String]>,
    accept_major: bool,
    defer_id: Option<&str>,
    defer_secs: u64,
) -> Result<Value, String> {
    let entries = catalog(app)?;
    if entries.is_empty() {
        return Err("更新目录为空，请先检查更新".into());
    }
    let repos = repo_list(app);
    if repos.is_empty() {
        return Err("没有配置更新源".into());
    }
    let cfg = app.config.read().unwrap_or_else(|e| e.into_inner()).clone();
    let state = app.state.read().unwrap_or_else(|e| e.into_inner()).clone();
    let wanted: Option<HashSet<String>> = ids.map(|list| {
        list.iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    });
    let catalog_ids: HashSet<String> = entries
        .iter()
        .filter_map(|e| e.get("id").and_then(Value::as_str).map(str::to_string))
        .collect();
    let names: std::collections::HashMap<String, String> = entries
        .iter()
        .filter_map(|e| {
            let id = e.get("id").and_then(Value::as_str)?;
            let name = e
                .get("display_name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(id);
            Some((id.to_string(), name.to_string()))
        })
        .collect();
    let mut sorted = entries;
    sorted.sort_by(|a, b| {
        let ea = a["version_epoch"].as_u64().unwrap_or(0);
        let eb = b["version_epoch"].as_u64().unwrap_or(0);
        let va = Semver::parse(a["version"].as_str().unwrap_or("0")).unwrap_or(Semver {
            major: 0,
            minor: 0,
            patch: 0,
        });
        let vb = Semver::parse(b["version"].as_str().unwrap_or("0")).unwrap_or(Semver {
            major: 0,
            minor: 0,
            patch: 0,
        });
        eb.cmp(&ea).then_with(|| vb.cmp(&va))
    });
    let mut seen = HashSet::new();
    let mut applied = Vec::new();
    let mut skipped = Vec::new();
    let mut pending: Vec<(String, String, Vec<u8>)> = Vec::new();
    let mut deferred_plan: Vec<(String, String, Option<String>, Vec<u8>)> = Vec::new();
    let mut deferred_info = Vec::new();
    for entry in sorted {
        let pkg_id = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if let Some(wanted) = &wanted
            && !wanted.contains(&pkg_id)
        {
            continue;
        }
        let version = entry
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0")
            .to_string();
        let epoch = entry
            .get("version_epoch")
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let channel = entry
            .get("channel")
            .and_then(Value::as_str)
            .unwrap_or("stable");
        if channel != cfg.update.channel {
            skipped.push(json!({"id": pkg_id, "version": version, "reason": "channel_mismatch"}));
            continue;
        }
        if let Some(platform) = entry.get("platform").filter(|v| !v.is_null())
            && let Ok(req) = serde_json::from_value::<acumen_proto::PlatformReq>(platform.clone())
            && let Err(detail) = crate::pkg::check_platform_req(&req)
        {
            skipped.push(json!({"id": pkg_id, "version": version, "reason": "platform_mismatch", "detail": detail}));
            continue;
        }
        if let Some(protocol) = entry.get("protocol").filter(|v| !v.is_null()) {
            let pmin = protocol.get("min").and_then(Value::as_u64).unwrap_or(1) as u32;
            let pmax = protocol.get("max").and_then(Value::as_u64).unwrap_or(1) as u32;
            if pmax < acumen_proto::PROTOCOL_MIN || pmin > acumen_proto::PROTOCOL_MAX {
                skipped.push(json!({"id": pkg_id, "version": version, "reason": "protocol_incompatible", "detail": format!("package protocol {pmin}..{pmax}")}));
                continue;
            }
        }
        if let Some(min_host) = entry
            .get("min_host")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            let host = Semver::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Semver {
                major: 3,
                minor: 0,
                patch: 0,
            });
            if let Some(need) = Semver::parse(min_host)
                && host < need
            {
                skipped.push(json!({"id": pkg_id, "version": version, "reason": "host_too_old", "detail": format!("requires host >= {min_host}")}));
                continue;
            }
        }
        if !seen.insert(pkg_id.clone()) {
            continue;
        }
        let installed = state
            .packages
            .get(&pkg_id)
            .cloned()
            .or_else(|| state.package_for_feature(&pkg_id).cloned());
        if let Some(pkg) = &installed {
            if pkg.pinned {
                skipped.push(json!({"id": pkg_id, "version": version, "reason": "pinned"}));
                continue;
            }
            let target = Semver::parse(&version).ok_or("bad target version")?;
            let current = Semver::parse(&pkg.version).ok_or("bad installed version")?;
            let newer =
                epoch > pkg.version_epoch || (epoch == pkg.version_epoch && target > current);
            if !newer {
                skipped.push(json!({"id": pkg_id, "version": version, "reason": "up_to_date"}));
                continue;
            }
            if epoch == pkg.version_epoch && target.major != current.major && !accept_major {
                skipped.push(json!({"id": pkg_id, "version": version, "reason": "major_upgrade_requires_confirmation"}));
                continue;
            }
            let added = entry_added_permissions(&entry, pkg);
            if !added.is_empty() && !accept_major {
                skipped.push(json!({"id": pkg_id, "version": version, "reason": "permission_change_requires_confirmation", "added_permissions": added}));
                continue;
            }
            let schema_target = entry
                .get("state_schema")
                .and_then(Value::as_u64)
                .unwrap_or(1) as u32;
            let mut recorded = 0u32;
            for feature in pkg.manifest.feature_ids() {
                let rows = app
                    .db
                    .query(
                        "SELECT value FROM meta WHERE key = ?",
                        &[crate::db::SqlVal::Text(format!("schema:{feature}"))],
                    )
                    .unwrap_or_default();
                if let Some(v) = rows
                    .first()
                    .and_then(|r| r.first())
                    .map(|v| v.as_str().parse::<u32>().unwrap_or(0))
                {
                    recorded = recorded.max(v);
                }
            }
            if recorded > schema_target {
                skipped.push(
                    json!({"id": pkg_id, "version": version, "reason": "schema_irreversible"}),
                );
                continue;
            }
        } else if wanted.is_none() {
            skipped.push(json!({"id": pkg_id, "version": version, "reason": "not_installed"}));
            continue;
        }
        let is_deferred =
            installed.is_some() && defer_id.is_some_and(|target| target == pkg_id.as_str());
        match download_target(&repos, &entry).await {
            Ok(bytes) => {
                if is_deferred {
                    let previous = installed.as_ref().map(|p| p.version.clone());
                    deferred_plan.push((pkg_id, version, previous, bytes));
                } else {
                    pending.push((pkg_id, version, bytes));
                }
            }
            Err(error) => skipped.push(json!({"id": pkg_id, "version": version, "reason": "download_failed", "detail": error})),
        }
    }
    if let Some(wanted) = &wanted {
        for id in wanted {
            if !catalog_ids.contains(id) {
                skipped.push(json!({"id": id, "version": "", "reason": "not_in_catalog"}));
            }
        }
    }
    if !pending.is_empty() {
        let pending_info: Vec<(String, String)> = pending
            .iter()
            .map(|(id, version, _)| (id.clone(), version.clone()))
            .collect();
        let packages: Vec<(String, Vec<u8>)> = pending
            .into_iter()
            .map(|(id, _version, bytes)| (id, bytes))
            .collect();
        match app.install_packages_batch(&packages, false).await {
            Ok(results) => {
                for ((pkg_id, version), result) in pending_info.into_iter().zip(results) {
                    match result {
                        Ok(outcome) => applied.push(json!({"id": outcome.id, "version": outcome.version, "previous": outcome.previous, "permissions_added": outcome.permissions_added})),
                        Err(error) => skipped.push(json!({"id": pkg_id, "version": version, "reason": "install_failed", "detail": error})),
                    }
                }
            }
            Err(error) => {
                for (pkg_id, version) in pending_info {
                    skipped.push(json!({"id": pkg_id, "version": version, "reason": "install_failed", "detail": error.clone()}));
                }
            }
        }
    }
    for (pkg_id, version, previous, bytes) in deferred_plan {
        let delay = defer_secs.clamp(1, 60);
        let app_c = app.clone();
        let pid = pkg_id.clone();
        let ver = version.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(delay)).await;
            match app_c.install_package(&bytes, "repo", false).await {
                Ok(outcome) => app_c.log_line(&format!(
                    "deferred update installed {} {} (from {})",
                    outcome.id,
                    outcome.version,
                    outcome.previous.unwrap_or_default()
                )),
                Err(error) => {
                    app_c.log_line(&format!("deferred update failed {pid} {ver}: {error}"))
                }
            }
        });
        deferred_info.push(json!({
            "id": pkg_id, "version": version, "previous": previous,
            "scheduled": true, "delay_seconds": delay
        }));
    }
    for item in applied.iter_mut().chain(skipped.iter_mut()) {
        if let Some(id) = item.get("id").and_then(Value::as_str).map(str::to_string)
            && let Some(obj) = item.as_object_mut()
        {
            let name = names.get(&id).cloned().unwrap_or_else(|| id.clone());
            obj.insert("name".into(), json!(name));
        }
    }
    Ok(json!({"applied": applied, "skipped": skipped, "deferred": deferred_info}))
}

/// 某个更新条目是否比已安装版本更新（版本代次优先，其次语义版本）。
pub(crate) fn entry_is_newer_for(entry: &Value, pkg: &crate::pkg::InstalledPackage) -> bool {
    let epoch = entry
        .get("version_epoch")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let Some(target) = entry
        .get("version")
        .and_then(Value::as_str)
        .and_then(Semver::parse)
    else {
        return false;
    };
    let Some(current) = Semver::parse(&pkg.version) else {
        return false;
    };
    epoch > pkg.version_epoch || (epoch == pkg.version_epoch && target > current)
}

/// 条目相对已安装包新增的权限列表。
pub(crate) fn entry_added_permissions(
    entry: &Value,
    pkg: &crate::pkg::InstalledPackage,
) -> Vec<String> {
    entry
        .get("permissions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|p| !pkg.manifest.permissions.contains(&p.to_string()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 更新在应用到已安装插件前是否需要额外确认：跨主版本或新增权限。
pub(crate) fn entry_needs_confirmation(
    entry: &Value,
    pkg: &crate::pkg::InstalledPackage,
) -> (bool, Vec<String>) {
    let epoch = entry
        .get("version_epoch")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let mut reasons = Vec::new();
    if let (Some(target), Some(current)) = (
        entry
            .get("version")
            .and_then(Value::as_str)
            .and_then(Semver::parse),
        Semver::parse(&pkg.version),
    ) && epoch == pkg.version_epoch
        && target.major != current.major
    {
        reasons.push("major_upgrade_requires_confirmation".to_string());
    }
    if !entry_added_permissions(entry, pkg).is_empty() {
        reasons.push("permission_change_requires_confirmation".to_string());
    }
    (!reasons.is_empty(), reasons)
}

pub async fn auto_loop(app: Arc<App>) {
    let mut last_check: i64 = 0;
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        if app.shutdown.load(Ordering::Relaxed) {
            break;
        }
        let cfg = app
            .config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .update
            .clone();
        if !cfg.auto || repo_list(&app).is_empty() {
            continue;
        }
        let now = now_secs();
        let interval = cfg.check_interval_minutes.max(1) as i64 * 60 + cfg.jitter_seconds as i64;
        if last_check != 0 && now - last_check < interval {
            continue;
        }
        last_check = now;
        // 元数据检查随时可做；真正安装（插件、控制台页面与宿主核心）只在维护窗口内执行
        if let Err(error) = refresh(&app).await {
            app.log_line(&format!(
                "auto update check failed (installed kept): {error}"
            ));
            continue;
        }
        if !in_window(&cfg.window_start, &cfg.window_end) {
            continue;
        }
        match apply(&app, None, false).await {
            Ok(report) => app.log_line(&format!("auto update: {}", report)),
            Err(error) => app.log_line(&format!("auto update apply failed: {error}")),
        }
        match crate::coreupdate::auto_update(&app).await {
            Ok(report) => app.log_line(&format!("auto update assets/core: {}", report)),
            Err(error) => app.log_line(&format!(
                "auto update assets/core failed (kept current): {error}"
            )),
        }
    }
}

pub fn expiry_from_now(days: i64) -> String {
    (Utc::now() + ChronoDuration::days(days))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

pub fn now_utc() -> DateTime<Utc> {
    Utc::now()
}

#[cfg(test)]
mod tests {
    #[test]
    fn target_download_timeout_defaults_to_600s() {
        assert_eq!(super::parse_target_timeout(None), 600);
        assert_eq!(super::parse_target_timeout(Some("7".into())), 7);
        assert_eq!(super::parse_target_timeout(Some("0".into())), 600);
    }
}
