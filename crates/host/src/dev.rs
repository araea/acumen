use crate::config::HostConfig;
use crate::crypto;
use crate::instance::Instance;
use crate::pkg::{self, PackFile};
use crate::trust;
use crate::util;
use acumen_proto::Manifest;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Spec {
    feature: String,
    package: String,
    dir: PathBuf,
    build_dir: PathBuf,
    binary: String,
}

fn spec_from_dir(dir: &Path, build_dir: PathBuf, feature_hint: &str) -> Option<Spec> {
    let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let id = value["id"].as_str().unwrap_or("").to_string();
    let features: Vec<String> = value["features"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let feature = if feature_hint.is_empty()
        || id == feature_hint
        || features.iter().any(|f| f == feature_hint)
    {
        if feature_hint.is_empty() {
            features.first().cloned().unwrap_or(id.clone())
        } else {
            feature_hint.to_string()
        }
    } else {
        return None;
    };
    let entry_path = value["entry"].as_str().unwrap_or("");
    let binary = entry_path
        .rsplit('/')
        .next()
        .unwrap_or("acumen-plugin")
        .to_string();
    let cargo = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    let package = cargo
        .lines()
        .find_map(|l| l.trim().strip_prefix("name = "))
        .map(|v| v.trim_matches('"').trim().to_string())
        .unwrap_or_default();
    if package.is_empty() {
        return None;
    }
    Some(Spec {
        feature,
        package,
        dir: dir.to_path_buf(),
        build_dir,
        binary,
    })
}

fn spec_for(root: &Path, feature: &str) -> Option<Spec> {
    let dir = root.join("crates/plugins");
    for entry in std::fs::read_dir(&dir).ok()?.flatten() {
        if let Some(spec) = spec_from_dir(&entry.path(), root.to_path_buf(), feature) {
            return Some(spec);
        }
    }
    None
}
fn workspace_root() -> Result<PathBuf, String> {
    let mut dir = std::env::current_dir().map_err(|e| e.to_string())?;
    loop {
        if dir.join("crates/plugins").is_dir() {
            return Ok(dir);
        }
        if !dir.pop() {
            return Err("run acumen dev from the acumen workspace".into());
        }
    }
}

fn walk_sig(path: &Path, acc: &mut Vec<u8>) {
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let p = entry.path();
        if p.is_dir() {
            walk_sig(&p, acc);
        } else if p.extension().is_some_and(|e| e == "rs")
            || p.file_name()
                .is_some_and(|n| n == "Cargo.toml" || n == "manifest.json")
        {
            if let Ok(bytes) = std::fs::read(&p) {
                acc.extend_from_slice(p.to_string_lossy().as_bytes());
                acc.extend_from_slice(&bytes);
            }
        }
    }
}

fn code_sig(spec: &Spec) -> String {
    let mut acc = Vec::new();
    walk_sig(&spec.dir.join("src"), &mut acc);
    if let Ok(bytes) = std::fs::read(spec.dir.join("Cargo.toml")) {
        acc.extend_from_slice(&bytes);
    }
    if let Ok(bytes) = std::fs::read(spec.dir.join("build.rs")) {
        acc.extend_from_slice(&bytes);
    }
    util::sha256_hex(&acc)
}

fn manifest_sig(spec: &Spec) -> String {
    std::fs::read(spec.dir.join("manifest.json"))
        .map(|b| util::sha256_hex(&b))
        .unwrap_or_default()
}

fn run_cargo_build(spec: &Spec) -> Result<Duration, String> {
    let start = Instant::now();
    let output = Command::new("cargo")
        .current_dir(&spec.build_dir)
        .args(["build", "-p", &spec.package])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("spawn cargo: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().rev().take(25).collect();
        let mut lines = tail;
        lines.reverse();
        return Err(lines.join("\n"));
    }
    Ok(start.elapsed())
}

fn pack_and_install(
    instance: &Instance,
    spec: &Spec,
    seq: u64,
    trust: &crate::crypto::TrustEnvelope,
) -> Result<(String, pkg::InstallOutcome), String> {
    let manifest_path = spec.dir.join("manifest.json");
    let text =
        std::fs::read_to_string(&manifest_path).map_err(|e| format!("read manifest: {e}"))?;
    let mut manifest: Manifest =
        serde_json::from_str(&text).map_err(|e| format!("parse manifest: {e}"))?;
    let base = manifest
        .version
        .split('-')
        .next()
        .unwrap_or("0.1.0")
        .to_string();
    let version = format!("{base}-dev.{seq}");
    manifest.version = version.clone();
    let binary = spec.build_dir.join("target/debug").join(&spec.binary);
    let bytes = std::fs::read(&binary).map_err(|e| format!("read {}: {e}", binary.display()))?;
    let entry = manifest.entry.clone();
    let files = vec![PackFile {
        path: entry,
        bytes,
        mode: 0o755,
    }];
    let seed = trust::load_seed("publisher")?;
    let public = crypto::public_from_seed(&seed)?;
    let key_id = crypto::key_id(&public);
    let package = pkg::pack(&manifest, files, &key_id, &seed)?;
    let _flock = instance.lock()?;
    let mut cfg = HostConfig::load(&instance.config_path())?;
    let mut state = pkg::InstalledState::load(instance)?;
    let outcome = pkg::install_bytes(instance, &mut state, &mut cfg, &package, trust, "dev", true)?;
    Ok((version, outcome))
}

fn log_contains(instance: &Instance, feature: &str, needle: &str) -> bool {
    let path = instance.logs_dir().join(format!("plugin-{feature}.log"));
    std::fs::read_to_string(path)
        .map(|s| s.contains(needle))
        .unwrap_or(false)
}

pub async fn run(
    feature: &str,
    root_arg: Option<&str>,
    port: u16,
    dir_arg: Option<&str>,
) -> Result<(), String> {
    unsafe {
        std::env::set_var("ACUMEN_FAST_INSTALL", "1");
    }
    let workspace = workspace_root().ok();
    let spec = match dir_arg {
        Some(dir) => {
            let project =
                std::fs::canonicalize(dir).map_err(|e| format!("项目目录 {dir} 无法访问: {e}"))?;
            spec_from_dir(&project, project.clone(), feature).ok_or_else(|| {
                format!(
                    "目录 {} 的 manifest.json 不匹配功能 {feature}",
                    project.display()
                )
            })?
        }
        None => {
            let ws = workspace
                .clone()
                .ok_or("请在 acumen 工作区运行 dev，或使用 --dir <插件项目目录>")?;
            spec_for(&ws, feature).ok_or_else(|| format!("dev 暂不支持功能 {feature}"))?
        }
    };
    let root = workspace.clone().unwrap_or_else(|| spec.build_dir.clone());
    let prefix =
        std::env::var("PREFIX").unwrap_or_else(|_| "/data/data/com.termux/files/usr".into());
    let root_dir = root_arg
        .map(PathBuf::from)
        .or_else(|| {
            crate::util::env_var("ACUMEN_DEV_ROOT")
                .ok()
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| {
            PathBuf::from(&prefix)
                .join("tmp")
                .join(format!("acumen-dev-{feature}"))
        });
    if root_dir.exists() {
        let _ = std::fs::remove_dir_all(&root_dir);
    }
    std::fs::create_dir_all(&root_dir).map_err(|e| e.to_string())?;
    let instance = Instance {
        root: root_dir.clone(),
        dev: true,
    };
    instance.init()?;
    let mut cfg = HostConfig::default();
    cfg.command_prefix = vec!["!".into()];
    cfg.bots = vec![crate::config::BotConfig {
        id: "mock".into(),
        enabled: true,
        protocol: "satori".into(),
        url: format!("http://127.0.0.1:{port}"),
        token: "devtoken".into(),
        module: None,
    }];
    cfg.console.enabled = true;
    cfg.console.port = 0;
    let workspace_assets = workspace
        .as_ref()
        .map(|ws| ws.join("res/console"))
        .filter(|p| p.is_dir());
    if let Some(assets) = &workspace_assets {
        cfg.console.dev_assets = Some(assets.to_string_lossy().to_string());
    }
    cfg.save(&instance.config_path())?;
    let trust_env = trust::load_trust(&instance)?;
    println!("[dev] instance {}", instance.root.display());
    let build = run_cargo_build(&spec);
    if let Err(error) = &build {
        println!("[dev] initial build failed:\n{error}");
        return Err("initial build failed".into());
    }
    let mut seq = 1u64;
    let (version, _) = pack_and_install(&instance, &spec, seq, &trust_env)?;
    println!(
        "[dev] initial package {version} ready (build {:.2}s)",
        build.unwrap_or_default().as_secs_f64()
    );
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe.parent().ok_or("no exe dir")?.to_path_buf();
    let mock_bin = exe_dir.join("acumen-mock-satori");
    if !mock_bin.exists() {
        return Err(format!(
            "missing mock binary: {} (cargo build -p acumen-mock-satori)",
            mock_bin.display()
        ));
    }
    let mock_out =
        std::fs::File::create(root_dir.join("mock-process.log")).map_err(|e| e.to_string())?;
    let mock_err = mock_out.try_clone().map_err(|e| e.to_string())?;
    let mut mock = Command::new(&mock_bin)
        .args([
            "--listen",
            &format!("127.0.0.1:{port}"),
            "--token",
            "devtoken",
            "--self-id",
            "bot-dev",
            "--platform",
            "red",
        ])
        .stdout(Stdio::from(mock_out))
        .stderr(Stdio::from(mock_err))
        .spawn()
        .map_err(|e| format!("spawn mock: {e}"))?;
    let host_out =
        std::fs::File::create(root_dir.join("host-process.log")).map_err(|e| e.to_string())?;
    let host_err = host_out.try_clone().map_err(|e| e.to_string())?;
    let mut host = Command::new(&exe)
        .args(["serve", "--root", root_dir.to_str().unwrap_or("")])
        .env("ACUMEN_DEV", "1")
        .env("ACUMEN_ALLOW_PRIVATE_HTTP", "1")
        .env("ACUMEN_IDLE_TTL_MS", "60000")
        .env("ACUMEN2_DEV", "1")
        .env("ACUMEN2_ALLOW_PRIVATE_HTTP", "1")
        .env("ACUMEN2_IDLE_TTL_MS", "60000")
        .stdout(Stdio::from(host_out))
        .stderr(Stdio::from(host_err))
        .spawn()
        .map_err(|e| format!("spawn host: {e}"))?;
    let host_pid = host.id();
    let client = crate::http::builder()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());
    let mut identified = false;
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Ok(response) = client
            .get(format!("http://127.0.0.1:{port}/mock/state"))
            .send()
            .await
        {
            if let Ok(value) = response.json::<serde_json::Value>().await {
                if value.get("identified").and_then(serde_json::Value::as_u64) == Some(1) {
                    identified = true;
                    break;
                }
            }
        }
    }
    if !identified {
        let _ = host.kill();
        let _ = mock.kill();
        let log =
            std::fs::read_to_string(root_dir.join("logs/plugin-host.log")).unwrap_or_default();
        return Err(format!(
            "host did not connect to mock; host log tail:\n{log}"
        ));
    }
    println!(
        "[dev] host pid {host_pid} connected to mock 127.0.0.1:{port}; edit {} and save",
        spec.dir.display()
    );
    if let Ok(url) = std::fs::read_to_string(root_dir.join("state/console-url.txt")) {
        if !url.trim().is_empty() {
            println!("[dev] console {}", url.trim());
        }
    }
    let mut last_code = code_sig(&spec);
    let mut last_manifest = manifest_sig(&spec);
    let assets_dir = workspace_assets;
    let mut last_assets = assets_dir
        .as_ref()
        .map(|d| asset_tree_sig(d))
        .unwrap_or_default();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            stop.store(true, Ordering::Relaxed);
        });
    }
    while !stop.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(120)).await;
        if host.try_wait().ok().flatten().is_some() {
            println!(
                "[dev] host exited unexpectedly; see {}/logs",
                root_dir.display()
            );
            break;
        }
        let cs = code_sig(&spec);
        let ms = manifest_sig(&spec);
        let asig = assets_dir
            .as_ref()
            .map(|d| asset_tree_sig(d))
            .unwrap_or_default();
        if asig != last_assets {
            last_assets = asig;
            println!(
                "[dev] assets/UI changed — live reload, 0 rust compiles, host pid {host_pid} untouched"
            );
        }
        if cs == last_code && ms == last_manifest {
            continue;
        }
        let code_changed = cs != last_code;
        let manifest_changed = ms != last_manifest;
        last_code = cs;
        last_manifest = ms;
        let t0 = Instant::now();
        let mut build_secs = 0.0;
        if code_changed {
            match run_cargo_build(&spec) {
                Ok(duration) => {
                    build_secs = duration.as_secs_f64();
                    println!("[dev] build OK {:.2}s", build_secs);
                }
                Err(error) => {
                    println!("[dev] build FAILED — previous version keeps serving\n{error}");
                    continue;
                }
            }
        } else if manifest_changed {
            println!("[dev] manifest/help/config changed only — 0 rust compiles");
        }
        seq += 1;
        match pack_and_install(&instance, &spec, seq, &trust_env) {
            Ok((version, outcome)) => {
                if !outcome.changed {
                    println!("[dev] package unchanged");
                    continue;
                }
                let needle = format!("version={version}");
                let mut ready = false;
                for _ in 0..60 {
                    if log_contains(&instance, &spec.feature, &needle) {
                        ready = true;
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let total = t0.elapsed().as_secs_f64();
                if ready {
                    println!(
                        "[dev] {version} LIVE in {total:.2}s (build {build_secs:.2}s, swap {:.2}s) host pid {host_pid} unchanged",
                        (total - build_secs).max(0.0)
                    );
                } else {
                    println!(
                        "[dev] {version} installed in {total:.2}s; no running worker yet (next event loads it), host pid {host_pid} unchanged"
                    );
                }
            }
            Err(error) => println!("[dev] install failed, keeping previous version: {error}"),
        }
    }
    println!("[dev] stopping host {host_pid}");
    let _ = host.kill();
    let _ = host.wait();
    let _ = mock.kill();
    let _ = mock.wait();
    Ok(())
}

pub fn new_plugin(name: &str, dir_arg: Option<&str>) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 32
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
        || name.starts_with('-')
    {
        return Err("插件名需为 1-32 位小写字母/数字/下划线/连字符".into());
    }
    let package = format!("acumen-{}", name.replace('_', "-"));
    let entry_name = format!("acumen-{}", name);
    let target = dir_arg
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(name));
    if target.exists()
        && std::fs::read_dir(&target)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        return Err(format!("目录 {} 已存在且非空，拒绝覆盖", target.display()));
    }
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .ok_or("cannot resolve repo root")?;
    let sdk_path = std::env::var("ACUMEN_SDK_PATH")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.join("crates/sdk"));
    let proto_path = std::env::var("ACUMEN_PROTO_PATH")
        .ok()
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root.join("crates/proto"));
    std::fs::create_dir_all(target.join("src")).map_err(|e| e.to_string())?;
    let cargo = format!(
        r#"[package]
name = "{package}"
version = "0.1.0"
edition = "2024"

[[bin]]
name = "{entry_name}"
path = "src/main.rs"

[dependencies]
acumen-sdk = {{ path = "{}" }}
acumen-proto = {{ path = "{}" }}
serde_json = "1.0"
tokio = {{ version = "1", features = ["rt-multi-thread", "macros", "time", "sync"] }}
async-trait = "0.1"
"#,
        sdk_path.display(),
        proto_path.display()
    );
    let os = if cfg!(target_os = "android") {
        "android"
    } else {
        std::env::consts::OS
    };
    let arch = if cfg!(target_os = "android") {
        "aarch64"
    } else {
        std::env::consts::ARCH
    };
    let abi = if cfg!(target_os = "android") {
        "termux"
    } else {
        "native"
    };
    let min_api = if cfg!(target_os = "android") { 24 } else { 0 };
    let libs: Vec<&str> = if cfg!(target_os = "android") {
        vec!["libc.so", "libm.so", "libdl.so"]
    } else {
        vec![]
    };
    let manifest = serde_json::json!({
        "manifest_version": 1,
        "id": name,
        "version": "0.1.0",
        "display_name": name,
        "summary": format!("{name} 官方 Rust SDK 插件"),
        "tagline": format!("{name} 示例插件"),
        "section": "system",
        "rank": 50,
        "keywords": [name],
        "commands": [{"name": name, "aliases": [], "args": "<内容>", "note": "回显内容或提交后台任务", "scope": "any", "prefix": true}],
        "help_text": format!("发 前缀+{name} <内容> 回显；前缀+{name} slow <毫秒> <标签> 提交后台任务。"),
        "protocol": {"min": 1, "max": 1},
        "platform": {"os": os, "arch": arch, "abi": abi, "min_api": min_api, "page_sizes": [4096, 16384], "dynamic_libs": libs},
        "permissions": ["send_message", "log"],
        "features": [name],
        "provides": [],
        "uses": [],
        "requires": [],
        "config": [{"key": "enabled", "label": "启用", "kind": "bool", "default": true, "description": format!("启用 {name}")}],
        "subscriptions": [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": true}}],
        "panels": [],
        "resources": [],
        "entry": format!("bin/{entry_name}"),
        "config_version": 1,
        "state_schema": 1,
        "release_notes": "由 acumen new-plugin 生成"
    });
    let main_rs = format!(
        r#"use acumen_proto::{{Manifest, ProtoError}};
use acumen_sdk::{{EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext}};
use serde_json::{{Value, json}};

struct PluginImpl;

#[async_trait::async_trait]
impl Plugin for PluginImpl {{
    fn manifest(&self) -> Manifest {{
        serde_json::from_str(include_str!("../manifest.json")).unwrap_or_default()
    }}

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {{
        ctx.log("info", "ready");
        Ok(())
    }}

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {{
        let Some(cmd) = event.command.as_ref() else {{ return EventResult::default(); }};
        if cmd.name != "{name}" {{ return EventResult::default(); }}
        let args = cmd.args.trim();
        if let Some(rest) = args.strip_prefix("slow ") {{
            let mut bits = rest.splitn(2, ' ');
            let ms = bits.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(200);
            let tag = bits.next().unwrap_or("job").trim().to_string();
            match ctx.submit_job("delayed", json!({{"ms": ms, "tag": tag}}), json!({{"deadline_ms": 60000, "op_key": format!("{name}:{{}}", tag)}})).await {{
                Ok(job) => {{
                    let id = job.get("job_id").and_then(Value::as_str).unwrap_or("").to_string();
                    let _ = ctx.call_timeout("send_message", json!({{"text": format!("已接收任务 {{id}}"), "reply_to": event.message_id}}), 10000).await;
                }}
                Err(error) => ctx.log("error", &format!("job_submit: {{error}}")),
            }}
        }} else if !args.is_empty() {{
            match ctx.send_text(args).await {{
                Ok(_) => {{}}
                Err(error) => ctx.log("error", &format!("send: {{error}}")),
            }}
        }}
        EventResult {{ action: EventAction::Consume, rewrite_text: None }}
    }}

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {{
        let ms = job.payload.get("ms").and_then(Value::as_u64).unwrap_or(100);
        let tag = job.payload.get("tag").and_then(Value::as_str).unwrap_or("job");
        tokio::time::sleep(std::time::Duration::from_millis(ms.min(60_000))).await;
        if ctx.is_cancelled() {{ return Err(ProtoError::new("cancelled", "cancelled")); }}
        let op_id = format!("{name}:job:{{}}", job.id);
        ctx.call_timeout("send_message", json!({{"text": format!("完成 {{tag}}"), "op_id": op_id}}), 20000).await?;
        Ok(json!({{"tag": tag}}))
    }}
}}

fn main() {{
    acumen_sdk::run(PluginImpl);
}}
"#
    );
    let readme = format!(
        r#"# {name} 插件

由 acumen new-plugin {name} 生成，使用官方 Rust SDK（acumen-sdk / acumen-proto）。

## 开发闭环

1. 首次构建：cargo build
2. 在 acumen 仓库内启动隔离开发实例并热替换：
   acumen dev {name} --dir {dir}
   保存 src/ 或 manifest.json 后只重建本插件包，宿主 PID 与连接不变；失败保留上一版。
3. 只改 manifest.json 的帮助/配置说明不触发编译，控制台资源改动零编译热加载。
4. 打包发布（独立签名包）：
   acumen pack --manifest manifest.json --binary target/debug/{entry_name} --out {name}.apkg
5. 安装/回滚：acumen install {name}.apkg --root <实例>；acumen rollback {name} --root <实例>。

## 后台任务

前缀+{name} slow <毫秒> <标签> 演示宿主托管的可恢复任务：事件立即返回，宿主独立授权调用 on_job，支持取消、截止时间、重试与插件换代过期；发送副作用请始终传 op_id（示例用 job.id）保证至多一次。

## 协议与测试

跨语言协议规范与样例见仓库 docs/PROTOCOL.md；可用 acumen dev 配合模拟端到端验证。
"#,
        dir = target.display(),
        entry_name = entry_name
    );
    std::fs::write(target.join("Cargo.toml"), cargo).map_err(|e| e.to_string())?;
    std::fs::write(
        target.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(target.join("src/main.rs"), main_rs).map_err(|e| e.to_string())?;
    std::fs::write(target.join("README.md"), readme).map_err(|e| e.to_string())?;
    println!("已生成 {} 插件项目：{}", name, target.display());
    println!("下一步：cd {} && cargo build", target.display());
    println!("然后：acumen dev {} --dir {}", name, target.display());
    Ok(())
}

fn asset_tree_sig(dir: &Path) -> String {
    let mut acc = Vec::new();
    generic_walk(dir, &mut acc);
    util::sha256_hex(&acc)
}

fn generic_walk(path: &Path, acc: &mut Vec<u8>) {
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let p = entry.path();
        if p.is_dir() {
            generic_walk(&p, acc);
        } else if let Ok(bytes) = std::fs::read(&p) {
            acc.extend_from_slice(p.to_string_lossy().as_bytes());
            acc.extend_from_slice(&bytes);
        }
    }
}
