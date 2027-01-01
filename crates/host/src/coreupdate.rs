//! 控制台资源热更新与宿主核心整体更新。
//!
//! - 控制台页面：从更新源的 `console/latest.json` 指向已签名 bundle，逐文件校验后原子替换。
//! - 宿主核心：从 `core/latest.json` 指向带 `acumen2-core-v1` 域签名的清单与 gzip 可执行文件，
//!   校验平台、签名、大小、解压后哈希与 ELF 头，原子替换当前可执行文件；旧版保留为 `.prev`，
//!   新版本启动后需要存活健康检查窗口才标记 healthy，连续启动失败会自动回退回旧版。
use crate::app::App;
use crate::instance::Instance;
use crate::util::{atomic_write, ensure_dir, now_secs, random_hex, sha256_hex};
use acumen_proto::{Semver, canonical_json};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

const CORE_DOMAIN: &str = "acumen2-core-v1\n";
const CONSOLE_DOMAIN: &str = "acumen2-console-v1\n";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CorePending {
    pub status: String,
    pub from_version: String,
    pub to_version: String,
    pub previous_exe: String,
    pub installed_at: i64,
    pub starts: u32,
    pub healthy_at: Option<i64>,
    pub error: String,
}

fn pending_path(instance: &Instance) -> PathBuf {
    instance.state_dir().join("core-update.json")
}

fn status_path(instance: &Instance) -> PathBuf {
    instance.state_dir().join("update-status.json")
}

fn remote_path(instance: &Instance) -> PathBuf {
    instance.state_dir().join("update-remote.json")
}

pub fn read_pending(instance: &Instance) -> Option<CorePending> {
    std::fs::read_to_string(pending_path(instance))
        .ok()
        .and_then(|t| serde_json::from_str::<CorePending>(&t).ok())
}

fn write_pending(instance: &Instance, p: &CorePending) -> Result<(), String> {
    let text = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
    atomic_write(&pending_path(instance), text.as_bytes(), 0o600).map_err(|e| e.to_string())
}

pub fn read_status(instance: &Instance) -> Value {
    std::fs::read_to_string(status_path(instance))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn write_status(instance: &Instance, value: &Value) -> Result<(), String> {
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    atomic_write(&status_path(instance), text.as_bytes(), 0o600).map_err(|e| e.to_string())
}

fn merge_status(instance: &Instance, patch: &Value) {
    let mut cur = read_status(instance);
    if let (Some(dst), Some(src)) = (cur.as_object_mut(), patch.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    let _ = write_status(instance, &cur);
}

pub fn set_status(instance: &Instance, key: &str, value: Value) {
    let mut cur = read_status(instance);
    if let Some(obj) = cur.as_object_mut() {
        obj.insert(key.to_string(), value);
    }
    let _ = write_status(instance, &cur);
}

pub fn read_remote(instance: &Instance) -> Value {
    std::fs::read_to_string(remote_path(instance))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .unwrap_or(Value::Null)
}

pub fn console_version(instance: &Instance) -> String {
    std::fs::read_to_string(instance.resources_dir().join("console/bundle.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("version").and_then(Value::as_str).map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "未安装".into())
}

fn exe_path() -> Result<PathBuf, String> {
    if let Ok(v) = crate::util::env_var("ACUMEN_CORE_EXE_PATH") {
        let v = v.trim();
        if !v.is_empty() {
            return Ok(PathBuf::from(v));
        }
    }
    std::env::current_exe().map_err(|e| format!("定位当前程序失败：{e}"))
}

fn prev_exe_path(exe: &Path) -> PathBuf {
    let name = exe.file_name().and_then(|s| s.to_str()).unwrap_or("acumen");
    exe.with_file_name(format!("{name}.prev"))
}

pub fn rollback_available(instance: &Instance) -> bool {
    let pending = read_pending(instance);
    if let Some(p) = pending
        && !p.previous_exe.is_empty()
        && Path::new(&p.previous_exe).is_file()
    {
        return true;
    }
    exe_path()
        .map(|e| prev_exe_path(&e).is_file())
        .unwrap_or(false)
}

fn is_not_found(error: &str) -> bool {
    error.contains("404")
        || error.contains("No such file")
        || error.contains("os error 2")
        || error.contains("not found")
}

fn safe_rel(path: &str) -> bool {
    acumen_proto::safe_relative_path(path) && !path.starts_with('/')
}

async fn fetch_json(app: &App, rel: &str, max: usize) -> Result<(Value, String), String> {
    let repos = crate::update::repo_list(app);
    if repos.is_empty() {
        return Err("没有配置更新源".into());
    }
    let mut last = String::new();
    for base in repos {
        match crate::update::fetch_from(&base, rel, max, 20).await {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) => return Ok((v, base)),
                Err(e) => last = format!("{base}: {rel} 不是合法 JSON：{e}"),
            },
            Err(e) => last = format!("{base}: {e}"),
        }
    }
    Err(last)
}

fn verify_console_bundle(
    instance: &Instance,
    bundle: &crate::console::AssetBundle,
    raw: &[u8],
) -> Result<(), String> {
    let _ = raw;
    let trust = crate::trust::load_trust(instance)?;
    let publisher = trust
        .publishers
        .values()
        .find(|p| crate::crypto::key_id(&p.public) == bundle.key_id)
        .ok_or("控制台资源签名密钥不受信任")?;
    let payload = format!(
        "{CONSOLE_DOMAIN}{}",
        canonical_json(&json!({"version": bundle.version, "files": bundle.files}))
    );
    crate::crypto::verify_bytes(&publisher.public, payload.as_bytes(), &bundle.signature)
        .map_err(|e| format!("控制台资源签名校验失败：{e}"))?;
    Ok(())
}

async fn remote_console(app: &App) -> Result<(String, String, String), String> {
    let (latest, base) = fetch_json(app, "console/latest.json", 64 * 1024).await?;
    let version = latest
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if version.is_empty() {
        return Err("console/latest.json 缺少 version".into());
    }
    let path = latest
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| format!("console/{version}"));
    let path = path.trim_end_matches('/').to_string();
    if !safe_rel(&path) {
        return Err("console/latest.json 的 path 不安全".into());
    }
    Ok((base, version, path))
}

pub async fn apply_console(app: &Arc<App>) -> Result<Value, String> {
    let current = console_version(&app.instance);
    let (base, version, path) = match remote_console(app).await {
        Ok(v) => v,
        Err(e) if is_not_found(&e) => {
            return Ok(
                json!({"updated": false, "up_to_date": true, "reason": "no_console_release"}),
            );
        }
        Err(e) => return Err(format!("读取控制台更新信息失败：{e}")),
    };
    if let (Some(c), Some(r)) = (Semver::parse(&current), Semver::parse(&version))
        && r <= c
    {
        return Ok(
            json!({"updated": false, "up_to_date": true, "version": current, "remote": version}),
        );
    }
    let bundle_rel = format!("{path}/bundle.json");
    let bundle_bytes = crate::update::fetch_from(&base, &bundle_rel, 4 * 1024 * 1024, 30)
        .await
        .map_err(|e| format!("下载控制台签名清单失败：{e}"))?;
    let bundle: crate::console::AssetBundle = serde_json::from_slice(&bundle_bytes)
        .map_err(|e| format!("解析控制台签名清单失败：{e}"))?;
    if bundle.version != version {
        return Err(format!(
            "控制台清单版本 {} 与最新版本 {version} 不一致",
            bundle.version
        ));
    }
    verify_console_bundle(&app.instance, &bundle, &bundle_bytes)?;
    let staging = app
        .instance
        .state_dir()
        .join(format!(".console-fetch-{}", random_hex(6)));
    let _ = std::fs::remove_dir_all(&staging);
    let result: Result<Value, String> = async {
        ensure_dir(&staging).map_err(|e| e.to_string())?;
        for entry in &bundle.files {
            if !safe_rel(&entry.path) {
                return Err(format!("不安全的资源路径：{}", entry.path));
            }
            let rel = format!("{path}/{}", entry.path.trim_start_matches('/'));
            let max = (entry.size as usize)
                .saturating_add(2048)
                .min(32 * 1024 * 1024);
            let bytes = crate::update::fetch_from(&base, &rel, max, 30)
                .await
                .map_err(|e| format!("下载控制台资源 {} 失败：{e}", entry.path))?;
            if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha256 {
                return Err(format!("控制台资源 {} 哈希或大小不匹配", entry.path));
            }
            let dest = staging.join(&entry.path);
            if let Some(parent) = dest.parent() {
                ensure_dir(parent).map_err(|e| e.to_string())?;
            }
            atomic_write(&dest, &bytes, 0o644).map_err(|e| e.to_string())?;
        }
        atomic_write(&staging.join("bundle.json"), &bundle_bytes, 0o644)
            .map_err(|e| e.to_string())?;
        let report = crate::repo_publish::assets_install(&app.instance, &staging)?;
        app.log_line(&format!(
            "console assets updated: {} -> {}",
            current, bundle.version
        ));
        Ok(json!({
            "updated": true,
            "version": bundle.version,
            "previous": current,
            "files": report.get("files").cloned().unwrap_or(json!(bundle.files.len())),
        }))
    }
    .await;
    let _ = std::fs::remove_dir_all(&staging);
    match &result {
        Ok(v) => {
            if v.get("updated").and_then(Value::as_bool) == Some(true) {
                set_status(
                    &app.instance,
                    "console",
                    json!({"status": "updated", "version": version, "at": now_secs()}),
                );
            }
        }
        Err(e) => set_status(
            &app.instance,
            "console",
            json!({"status": "failed", "version": version, "at": now_secs(), "error": e}),
        ),
    }
    result
}

#[derive(Debug, Clone)]
struct CoreMeta {
    base: String,
    path: String,
    version: String,
    filename: String,
    sha256: String,
    size: u64,
    binary_sha256: String,
    binary_size: u64,
    notes: String,
    platform: Value,
}

fn verify_core_envelope(instance: &Instance, envelope: &Value) -> Result<Value, String> {
    let signed = envelope.get("signed").ok_or("核心清单缺少 signed")?;
    let key_id = envelope
        .get("key_id")
        .and_then(Value::as_str)
        .ok_or("核心清单缺少 key_id")?;
    let sig = envelope
        .get("signature")
        .and_then(Value::as_str)
        .ok_or("核心清单缺少签名")?;
    let trust = crate::trust::load_trust(instance)?;
    let publisher = trust
        .publishers
        .values()
        .find(|p| crate::crypto::key_id(&p.public) == key_id)
        .ok_or("宿主核心更新签名密钥不受信任")?;
    let payload = format!("{CORE_DOMAIN}{}", canonical_json(signed));
    crate::crypto::verify_bytes(&publisher.public, payload.as_bytes(), sig)
        .map_err(|e| format!("核心更新签名校验失败：{e}"))?;
    if signed.get("kind").and_then(Value::as_str) != Some("core") {
        return Err("核心清单 kind 不是 core".into());
    }
    let platform = signed
        .get("platform")
        .cloned()
        .ok_or("核心清单缺少平台信息")?;
    let req: acumen_proto::PlatformReq = serde_json::from_value(platform.clone())
        .map_err(|e| format!("核心清单平台信息无效：{e}"))?;
    crate::pkg::check_platform_req(&req)?;
    Ok(signed.clone())
}

async fn remote_core(app: &App) -> Result<CoreMeta, String> {
    let (latest, _) = fetch_json(app, "core/latest.json", 64 * 1024).await?;
    let version = latest
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if version.is_empty() {
        return Err("core/latest.json 缺少 version".into());
    }
    let path = latest
        .get("path")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| format!("core/{version}"));
    let path = path.trim_end_matches('/').to_string();
    if !safe_rel(&path) {
        return Err("core/latest.json 的 path 不安全".into());
    }
    let (envelope, base) = fetch_json(app, &format!("{path}/core.json"), 1024 * 1024)
        .await
        .map_err(|e| format!("读取核心更新清单失败：{e}"))?;
    let signed = verify_core_envelope(&app.instance, &envelope)?;
    let signed_version = signed
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if signed_version != version {
        return Err(format!(
            "核心清单版本 {signed_version} 与最新版本 {version} 不一致"
        ));
    }
    let filename = signed
        .get("filename")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !safe_rel(&filename) {
        return Err("核心清单文件名不安全".into());
    }
    let sha256 = signed
        .get("sha256")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let binary_sha256 = signed
        .get("binary_sha256")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if sha256.len() != 64 || binary_sha256.len() != 64 {
        return Err("核心清单缺少有效的 sha256".into());
    }
    let size = signed
        .get("size")
        .and_then(Value::as_u64)
        .ok_or("核心清单缺少 size")?;
    let binary_size = signed
        .get("binary_size")
        .and_then(Value::as_u64)
        .ok_or("核心清单缺少 binary_size")?;
    if size == 0 || binary_size == 0 {
        return Err("核心清单大小无效".into());
    }
    let platform = signed.get("platform").cloned().unwrap_or(Value::Null);
    let notes = signed
        .get("notes")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok(CoreMeta {
        base,
        path,
        version,
        filename,
        sha256,
        size,
        binary_sha256,
        binary_size,
        notes,
        platform,
    })
}

fn gunzip_limited(gz: &[u8], expected: u64) -> Result<Vec<u8>, String> {
    let mut dec = GzDecoder::new(gz);
    let mut out = Vec::with_capacity(expected.min(64 * 1024 * 1024) as usize);
    let mut buf = [0u8; 64 * 1024];
    let limit = expected.saturating_add(1_048_576);
    loop {
        let n = dec
            .read(&mut buf)
            .map_err(|e| format!("解压核心更新失败：{e}"))?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
        if out.len() as u64 > limit {
            return Err("解压后的核心程序超过声明大小".into());
        }
    }
    Ok(out)
}

fn verify_elf(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" {
        return Err("核心程序不是有效的 ELF 文件".into());
    }
    if bytes[4] != 2 || bytes[5] != 1 {
        return Err("核心程序不是 64 位小端 ELF".into());
    }
    let machine = u16::from_le_bytes([bytes[18], bytes[19]]);
    let want = if cfg!(target_arch = "aarch64") {
        183
    } else if cfg!(target_arch = "x86_64") {
        62
    } else if cfg!(target_arch = "arm") {
        40
    } else {
        0
    };
    if want != 0 && machine != want {
        return Err(format!(
            "核心程序架构不匹配（ELF machine {machine}，需要 {want}）"
        ));
    }
    Ok(())
}

fn write_executable(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    f.write_all(bytes)
        .map_err(|e| format!("写入 {} 失败：{e}", path.display()))?;
    f.sync_all().ok();
    drop(f);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    }
    Ok(())
}

fn schedule_restart(delay_ms: u64) -> bool {
    let Ok(cmd) = crate::util::env_var("ACUMEN_POWER_RESTART_CMD") else {
        return false;
    };
    let cmd = cmd.trim().to_string();
    if cmd.is_empty() {
        return false;
    }
    let delay = delay_ms.clamp(200, 60_000);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(delay));
        let _ = std::process::Command::new("sh").arg("-c").arg(&cmd).spawn();
    });
    true
}

pub async fn apply_core(app: &Arc<App>) -> Result<Value, String> {
    apply_core_with_delay(app, 1200).await
}

/// 与 apply_core 相同，但允许调用方指定重启延迟（聊天指令先回报结果再重启）。
pub async fn apply_core_with_delay(app: &Arc<App>, restart_delay_ms: u64) -> Result<Value, String> {
    if let Some(p) = read_pending(&app.instance)
        && p.status == "pending"
    {
        return Err(format!("核心更新 v{} 已就绪，等待重启生效", p.to_version));
    }
    let current = crate::host_version().to_string();
    let meta = remote_core(app).await?;
    let new_v = Semver::parse(&meta.version).ok_or("核心更新版本号无效")?;
    if let Some(cur) = Semver::parse(&current)
        && new_v <= cur
    {
        return Ok(
            json!({"updated": false, "up_to_date": true, "version": current, "remote": meta.version}),
        );
    }
    let max = (meta.size as usize)
        .saturating_add(4096)
        .min(256 * 1024 * 1024);
    let gz = crate::update::fetch_from(
        &meta.base,
        &format!("{}/{}", meta.path, meta.filename),
        max,
        600,
    )
    .await
    .map_err(|e| format!("下载核心更新失败：{e}"))?;
    if gz.len() as u64 != meta.size {
        return Err(format!(
            "核心更新包大小不匹配（{} != {}）",
            gz.len(),
            meta.size
        ));
    }
    if sha256_hex(&gz) != meta.sha256 {
        return Err("核心更新包哈希不匹配".into());
    }
    let bin = gunzip_limited(&gz, meta.binary_size)?;
    if bin.len() as u64 != meta.binary_size {
        return Err(format!(
            "核心程序大小不匹配（{} != {}）",
            bin.len(),
            meta.binary_size
        ));
    }
    if sha256_hex(&bin) != meta.binary_sha256 {
        return Err("核心程序哈希不匹配".into());
    }
    verify_elf(&bin)?;
    let exe = exe_path()?;
    let parent = exe.parent().ok_or("无法定位当前程序所在目录")?;
    ensure_dir(parent).map_err(|e| e.to_string())?;
    let name = exe
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("acumen")
        .to_string();
    let staged = parent.join(format!(".{name}.new-{}", random_hex(4)));
    write_executable(&staged, &bin)?;
    let prev = prev_exe_path(&exe);
    let prev_tmp = parent.join(format!(".{name}.prev-{}", random_hex(4)));
    let old_bytes = std::fs::read(&exe).map_err(|e| format!("读取当前程序失败：{e}"))?;
    if let Err(e) = write_executable(&prev_tmp, &old_bytes) {
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_file(&prev_tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&prev_tmp, &prev) {
        let _ = std::fs::remove_file(&staged);
        let _ = std::fs::remove_file(&prev_tmp);
        return Err(format!("保存旧版本失败：{e}"));
    }
    let pending = CorePending {
        status: "pending".into(),
        from_version: current.clone(),
        to_version: meta.version.clone(),
        previous_exe: prev.to_string_lossy().to_string(),
        installed_at: now_secs(),
        starts: 0,
        healthy_at: None,
        error: String::new(),
    };
    write_pending(&app.instance, &pending)?;
    if let Err(e) = std::fs::rename(&staged, &exe) {
        let _ = std::fs::remove_file(&staged);
        let mut p = pending.clone();
        p.status = "failed".into();
        p.error = format!("替换程序失败：{e}");
        let _ = write_pending(&app.instance, &p);
        set_status(
            &app.instance,
            "core",
            json!({"status": "failed", "version": meta.version, "from": current, "at": now_secs(), "error": p.error}),
        );
        return Err(p.error);
    }
    let restarting = schedule_restart(restart_delay_ms);
    set_status(
        &app.instance,
        "core",
        json!({"status": "pending", "version": meta.version, "from": current, "at": now_secs(), "restarting": restarting}),
    );
    app.log_line(&format!(
        "core update staged: {current} -> {} (restart={restarting})",
        meta.version
    ));
    Ok(
        json!({"updated": true, "installed": true, "from": current, "version": meta.version, "restarting": restarting, "restart_required": !restarting}),
    )
}

pub fn on_start(app: &Arc<App>) -> Result<(), String> {
    let Some(mut p) = read_pending(&app.instance) else {
        return Ok(());
    };
    if p.status != "pending" {
        return Ok(());
    }
    let running = crate::host_version();
    if running != p.to_version {
        p.status = "rolled_back".into();
        p.error = format!(
            "启动版本 v{running} 与待确认版本 v{} 不一致，视为未生效",
            p.to_version
        );
        let _ = write_pending(&app.instance, &p);
        set_status(
            &app.instance,
            "core",
            json!({"status": "rolled_back", "version": running, "from": p.to_version, "at": now_secs(), "error": p.error}),
        );
        return Ok(());
    }
    p.starts = p.starts.saturating_add(1);
    if p.starts >= 2 {
        let err = format!(
            "新版本 v{} 连续两次启动未通过健康检查，已自动回退到 v{}",
            p.to_version, p.from_version
        );
        let prev = PathBuf::from(&p.previous_exe);
        let exe = exe_path()?;
        if prev.is_file() {
            let bytes = std::fs::read(&prev).map_err(|e| format!("读取回退版本失败：{e}"))?;
            let tmp = exe.with_file_name(format!(".acumen.rollback-{}", random_hex(4)));
            write_executable(&tmp, &bytes)?;
            std::fs::rename(&tmp, &exe).map_err(|e| format!("回退替换失败：{e}"))?;
        } else {
            p.error = format!("{err}；但找不到旧版本文件 {}", p.previous_exe);
            let _ = write_pending(&app.instance, &p);
            return Err(p.error.clone());
        }
        p.status = "rolled_back".into();
        p.error = err.clone();
        p.healthy_at = None;
        let _ = write_pending(&app.instance, &p);
        set_status(
            &app.instance,
            "core",
            json!({"status": "rolled_back", "version": p.from_version, "from": p.to_version, "at": now_secs(), "error": err}),
        );
        app.log_line(&format!("core update rollback: {err}"));
        schedule_restart(1200);
        return Err(err);
    }
    write_pending(&app.instance, &p)?;
    set_status(
        &app.instance,
        "core",
        json!({"status": "pending", "version": p.to_version, "from": p.from_version, "at": p.installed_at, "starts": p.starts}),
    );
    let secs = crate::util::env_var("ACUMEN_CORE_HEALTH_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .unwrap_or(10);
    let appc = app.clone();
    let to_version = p.to_version.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(secs));
        if appc.shutdown.load(Ordering::Relaxed) {
            return;
        }
        if let Some(mut cur) = read_pending(&appc.instance)
            && cur.status == "pending"
            && cur.to_version == to_version
        {
            cur.status = "healthy".into();
            cur.healthy_at = Some(now_secs());
            let _ = write_pending(&appc.instance, &cur);
            set_status(
                &appc.instance,
                "core",
                json!({"status": "healthy", "version": cur.to_version, "from": cur.from_version, "at": now_secs(), "healthy_at": cur.healthy_at}),
            );
            appc.log_line(&format!("core update healthy: v{}", cur.to_version));
        }
    });
    Ok(())
}

pub fn rollback_core(app: &Arc<App>) -> Result<Value, String> {
    let exe = exe_path()?;
    let pending = read_pending(&app.instance);
    let prev = pending
        .as_ref()
        .map(|p| PathBuf::from(&p.previous_exe))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| prev_exe_path(&exe));
    if !prev.is_file() {
        return Err("找不到可回退的上一个核心版本".into());
    }
    let bytes = std::fs::read(&prev).map_err(|e| format!("读取旧版本失败：{e}"))?;
    verify_elf(&bytes)?;
    let tmp = exe.with_file_name(format!(".acumen.rollback-{}", random_hex(4)));
    write_executable(&tmp, &bytes)?;
    std::fs::rename(&tmp, &exe).map_err(|e| format!("回退替换失败：{e}"))?;
    let from = crate::host_version();
    let to = pending
        .as_ref()
        .map(|p| p.from_version.clone())
        .unwrap_or_default();
    let mut p = pending.unwrap_or_default();
    p.status = "rolled_back".into();
    p.previous_exe = prev.to_string_lossy().to_string();
    p.healthy_at = None;
    p.error.clear();
    let _ = write_pending(&app.instance, &p);
    let restarting = schedule_restart(1200);
    set_status(
        &app.instance,
        "core",
        json!({"status": "rolled_back", "version": to, "from": from, "at": now_secs(), "restarting": restarting}),
    );
    app.log_line(&format!(
        "core rollback requested: {from} -> {to} (restart={restarting})"
    ));
    Ok(
        json!({"rolled_back": true, "from": from, "to": to, "restarting": restarting, "restart_required": !restarting}),
    )
}

pub async fn auto_update(app: &Arc<App>) -> Result<Value, String> {
    let mut report = json!({});
    match apply_console(app).await {
        Ok(r) => {
            if r.get("updated").and_then(Value::as_bool) == Some(true) {
                report["console"] = r;
            }
        }
        Err(e) => {
            if !is_not_found(&e) {
                app.log_line(&format!("auto console update failed (kept current): {e}"));
                report["console"] = json!({"error": e});
            }
        }
    }
    let busy = read_pending(&app.instance)
        .map(|p| p.status == "pending")
        .unwrap_or(false);
    if !busy {
        match apply_core(app).await {
            Ok(r) => {
                if r.get("updated").and_then(Value::as_bool) == Some(true) {
                    report["core"] = r;
                }
            }
            Err(e) => {
                if !is_not_found(&e) {
                    app.log_line(&format!("auto core update skipped/failed: {e}"));
                    report["core"] = json!({"error": e});
                }
            }
        }
    }
    Ok(report)
}

pub async fn refresh_remote(app: &App) -> Value {
    let mut remote = json!({"checked_at": now_secs()});
    match remote_console(app).await {
        Ok((base, version, path)) => {
            remote["console"] = json!({"version": version, "path": path, "base": base})
        }
        Err(e) => {
            remote["console"] = Value::Null;
            if !is_not_found(&e) {
                remote["console_error"] = json!(e);
            }
        }
    }
    match remote_core(app).await {
        Ok(m) => {
            remote["core"] = json!({
                "version": m.version, "path": m.path, "base": m.base, "filename": m.filename,
                "size": m.size, "notes": m.notes, "sha256": m.sha256, "platform": m.platform,
            })
        }
        Err(e) => {
            remote["core"] = Value::Null;
            if !is_not_found(&e) {
                remote["core_error"] = json!(e);
            }
        }
    }
    let text = serde_json::to_string_pretty(&remote).unwrap_or_default();
    let _ = atomic_write(&remote_path(&app.instance), text.as_bytes(), 0o600);
    merge_status(
        &app.instance,
        &json!({
            "last_check_at": now_secs(),
            "console_remote": remote.get("console").cloned().unwrap_or(Value::Null),
            "core_remote": remote.get("core").cloned().unwrap_or(Value::Null),
        }),
    );
    remote
}

fn current_platform_value() -> Value {
    let termux = std::env::var("TERMUX_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .is_some()
        || std::env::var("PREFIX")
            .map(|p| p.contains("com.termux"))
            .unwrap_or(false);
    if termux {
        json!({
            "os": "android", "arch": std::env::consts::ARCH, "abi": "termux", "min_api": 24,
            "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"],
        })
    } else {
        json!({
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "abi": "native", "min_api": 0,
            "page_sizes": [4096], "dynamic_libs": [],
        })
    }
}

pub fn publish_console(repo: &Path, assets: &Path, version: &str) -> Result<Value, String> {
    let bundle_bytes = std::fs::read(assets.join("bundle.json"))
        .map_err(|e| format!("读取 bundle.json 失败：{e}"))?;
    let bundle: crate::console::AssetBundle =
        serde_json::from_slice(&bundle_bytes).map_err(|e| format!("解析 bundle.json 失败：{e}"))?;
    if bundle.version != version {
        return Err(format!(
            "资源包版本 {} 与 --version {version} 不一致",
            bundle.version
        ));
    }
    let dest_dir = repo.join("console").join(version);
    ensure_dir(&dest_dir).map_err(|e| e.to_string())?;
    for entry in &bundle.files {
        if !safe_rel(&entry.path) {
            return Err(format!("不安全的资源路径：{}", entry.path));
        }
        let bytes = std::fs::read(assets.join(&entry.path))
            .map_err(|e| format!("读取 {} 失败：{e}", entry.path))?;
        if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha256 {
            return Err(format!("资源 {} 哈希或大小不匹配", entry.path));
        }
        let target = dest_dir.join(&entry.path);
        if let Some(parent) = target.parent() {
            ensure_dir(parent).map_err(|e| e.to_string())?;
        }
        atomic_write(&target, &bytes, 0o644).map_err(|e| e.to_string())?;
    }
    atomic_write(&dest_dir.join("bundle.json"), &bundle_bytes, 0o644).map_err(|e| e.to_string())?;
    let latest = json!({"version": version, "path": format!("console/{version}")});
    atomic_write(
        &repo.join("console/latest.json"),
        serde_json::to_string_pretty(&latest)
            .map_err(|e| e.to_string())?
            .as_bytes(),
        0o644,
    )
    .map_err(|e| e.to_string())?;
    Ok(
        json!({"published": true, "kind": "console", "version": version, "files": bundle.files.len() + 1, "path": format!("console/{version}")}),
    )
}

/// 发布宿主核心。`binary_gz` 非空时复用调用方预压缩的单成员 gzip 流（Forge 2030：
/// 归档引擎与云端在相同 zlib 参数下可逐字节复现同一 gz，从而云端无需上传 12MB 核心包），
/// 但仍会解压校验它与 `binary` 的字节一致，绝不接受不匹配的预压缩输入。
pub fn publish_core_with_gz(
    repo: &Path,
    binary: &Path,
    binary_gz: Option<&Path>,
    version: &str,
    notes: &str,
) -> Result<Value, String> {
    let bin = std::fs::read(binary).map_err(|e| format!("读取宿主程序失败：{e}"))?;
    verify_elf(&bin)?;
    let platform = current_platform_value();
    let gz = match binary_gz {
        Some(path) => {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("读取预压缩宿主程序失败（{}）：{e}", path.display()))?;
            if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b {
                return Err("预压缩宿主程序不是有效的 gzip 流".into());
            }
            let mut dec = GzDecoder::new(bytes.as_slice());
            let mut out = Vec::with_capacity(bin.len());
            dec.read_to_end(&mut out)
                .map_err(|e| format!("预压缩宿主程序解压失败：{e}"))?;
            if out.len() != bin.len() || sha256_hex(&out) != sha256_hex(&bin) {
                return Err("预压缩宿主程序与宿主二进制内容不一致".into());
            }
            bytes
        }
        None => {
            let mut enc = GzEncoder::new(Vec::new(), Compression::default());
            enc.write_all(&bin)
                .map_err(|e| format!("压缩宿主程序失败：{e}"))?;
            enc.finish().map_err(|e| format!("压缩宿主程序失败：{e}"))?
        }
    };
    let os = platform
        .get("os")
        .and_then(Value::as_str)
        .unwrap_or("android");
    let arch = platform
        .get("arch")
        .and_then(Value::as_str)
        .unwrap_or("aarch64");
    let filename = format!("acumen-{version}-{os}-{arch}.gz");
    let signed = json!({
        "kind": "core", "version": version, "platform": platform, "filename": filename,
        "sha256": sha256_hex(&gz), "size": gz.len(),
        "binary_sha256": sha256_hex(&bin), "binary_size": bin.len(),
        "notes": notes, "published_at": now_secs(),
    });
    let seed = crate::trust::load_seed("publisher")?;
    let public = crate::crypto::public_from_seed(&seed)?;
    let key_id = crate::crypto::key_id(&public);
    let payload = format!("{CORE_DOMAIN}{}", canonical_json(&signed));
    let signature = crate::crypto::sign_bytes(&seed, payload.as_bytes())?;
    let envelope = json!({"signed": signed, "key_id": key_id, "signature": signature});
    let dest = repo.join("core").join(version);
    ensure_dir(&dest).map_err(|e| e.to_string())?;
    atomic_write(
        &dest.join("core.json"),
        serde_json::to_string_pretty(&envelope)
            .map_err(|e| e.to_string())?
            .as_bytes(),
        0o644,
    )
    .map_err(|e| e.to_string())?;
    atomic_write(&dest.join(&filename), &gz, 0o644).map_err(|e| e.to_string())?;
    let latest = json!({"version": version, "path": format!("core/{version}")});
    atomic_write(
        &repo.join("core/latest.json"),
        serde_json::to_string_pretty(&latest)
            .map_err(|e| e.to_string())?
            .as_bytes(),
        0o644,
    )
    .map_err(|e| e.to_string())?;
    Ok(
        json!({"published": true, "kind": "core", "version": version, "filename": filename, "size": gz.len(), "binary_size": bin.len(), "sha256": sha256_hex(&gz)}),
    )
}
