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
    dir: String,
    binary: String,
}

fn spec_for(root: &Path, feature: &str) -> Option<Spec> {
    let dir = root.join("crates/plugins");
    for entry in std::fs::read_dir(&dir).ok()?.flatten() {
        let path = entry.path();
        let text = std::fs::read_to_string(path.join("manifest.json")).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        let id = value["id"].as_str().unwrap_or("");
        let features = value["features"].as_array().cloned().unwrap_or_default();
        let matched = id == feature || features.iter().any(|v| v.as_str() == Some(feature));
        if !matched { continue; }
        let entry_path = value["entry"].as_str().unwrap_or("");
        let binary = entry_path.rsplit('/').next().unwrap_or("acumen-plugin").to_string();
        let cargo = std::fs::read_to_string(path.join("Cargo.toml")).ok()?;
        let package = cargo.lines().find_map(|l| l.strip_prefix("name = "))
            .map(|v| v.trim_matches('"').trim().to_string()).unwrap_or_default();
        return Some(Spec { feature: feature.to_string(), package, dir: path.to_string_lossy().to_string(), binary });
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
            return Err("run acumen2 dev from the acumen workspace".into());
        }
    }
}

fn walk_sig(path: &Path, acc: &mut Vec<u8>) {
    let Ok(entries) = std::fs::read_dir(path) else { return; };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        let p = entry.path();
        if p.is_dir() {
            walk_sig(&p, acc);
        } else if p.extension().is_some_and(|e| e == "rs") || p.file_name().is_some_and(|n| n == "Cargo.toml" || n == "manifest.json") {
            if let Ok(bytes) = std::fs::read(&p) {
                acc.extend_from_slice(p.to_string_lossy().as_bytes());
                acc.extend_from_slice(&bytes);
            }
        }
    }
}

fn code_sig(root: &Path, spec: &Spec) -> String {
    let dir = root.join(&spec.dir);
    let mut acc = Vec::new();
    walk_sig(&dir.join("src"), &mut acc);
    if let Ok(bytes) = std::fs::read(dir.join("Cargo.toml")) {
        acc.extend_from_slice(&bytes);
    }
    util::sha256_hex(&acc)
}

fn manifest_sig(root: &Path, spec: &Spec) -> String {
    std::fs::read(root.join(&spec.dir).join("manifest.json")).map(|b| util::sha256_hex(&b)).unwrap_or_default()
}

fn run_cargo_build(root: &Path, spec: &Spec) -> Result<Duration, String> {
    let start = Instant::now();
    let output = Command::new("cargo")
        .current_dir(root)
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

fn pack_and_install(instance: &Instance, root: &Path, spec: &Spec, seq: u64, trust: &crate::crypto::TrustEnvelope) -> Result<(String, pkg::InstallOutcome), String> {
    let manifest_path = root.join(&spec.dir).join("manifest.json");
    let text = std::fs::read_to_string(&manifest_path).map_err(|e| format!("read manifest: {e}"))?;
    let mut manifest: Manifest = serde_json::from_str(&text).map_err(|e| format!("parse manifest: {e}"))?;
    let base = manifest.version.split('-').next().unwrap_or("2.0.0").to_string();
    let version = format!("{base}-dev.{seq}");
    manifest.version = version.clone();
    let binary = root.join("target/debug").join(&spec.binary);
    let bytes = std::fs::read(&binary).map_err(|e| format!("read {}: {e}", binary.display()))?;
    let entry = manifest.entry.clone();
    let files = vec![PackFile { path: entry, bytes, mode: 0o755 }];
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
    std::fs::read_to_string(path).map(|s| s.contains(needle)).unwrap_or(false)
}

pub async fn run(feature: &str, root_arg: Option<&str>, port: u16) -> Result<(), String> {
    unsafe { std::env::set_var("ACUMEN2_FAST_INSTALL", "1"); }
    let root = workspace_root()?;
    let spec = spec_for(&root, feature).ok_or_else(|| format!("dev 暂不支持功能 {feature}"))?;
    let prefix = std::env::var("PREFIX").unwrap_or_else(|_| "/data/data/com.termux/files/usr".into());
    let root_dir = root_arg.map(PathBuf::from).or_else(|| std::env::var("ACUMEN2_DEV_ROOT").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(&prefix).join("tmp").join(format!("acumen2-dev-{feature}")));
    if root_dir.exists() {
        let _ = std::fs::remove_dir_all(&root_dir);
    }
    std::fs::create_dir_all(&root_dir).map_err(|e| e.to_string())?;
    let instance = Instance { root: root_dir.clone(), dev: true };
    instance.init()?;
    let mut cfg = HostConfig::default();
    cfg.command_prefix = vec!["!".into()];
    cfg.bots = vec![crate::config::BotConfig {
        id: "mock".into(), enabled: true, protocol: "satori".into(),
        url: format!("http://127.0.0.1:{port}"), token: "devtoken".into(), module: None,
    }];
    cfg.console.enabled = true;
    cfg.console.port = 0;
    cfg.console.dev_assets = Some(root.join("res/console-v2").to_string_lossy().to_string());
    cfg.save(&instance.config_path())?;
    let trust_env = trust::load_trust(&instance)?;
    println!("[dev] instance {}", instance.root.display());
    let build = run_cargo_build(&root, &spec);
    if let Err(error) = &build {
        println!("[dev] initial build failed:\n{error}");
        return Err("initial build failed".into());
    }
    let mut seq = 1u64;
    let (version, _) = pack_and_install(&instance, &root, &spec, seq, &trust_env)?;
    println!("[dev] initial package {version} ready (build {:.2}s)", build.unwrap_or_default().as_secs_f64());
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_dir = exe.parent().ok_or("no exe dir")?.to_path_buf();
    let mock_bin = exe_dir.join("acumen-mock-satori");
    if !mock_bin.exists() {
        return Err(format!("missing mock binary: {} (cargo build -p acumen-mock-satori)", mock_bin.display()));
    }
    let mock_out = std::fs::File::create(root_dir.join("mock-process.log")).map_err(|e| e.to_string())?;
    let mock_err = mock_out.try_clone().map_err(|e| e.to_string())?;
    let mut mock = Command::new(&mock_bin)
        .args(["--listen", &format!("127.0.0.1:{port}"), "--token", "devtoken", "--self-id", "bot-dev", "--platform", "red"])
        .stdout(Stdio::from(mock_out)).stderr(Stdio::from(mock_err))
        .spawn().map_err(|e| format!("spawn mock: {e}"))?;
    let host_out = std::fs::File::create(root_dir.join("host-process.log")).map_err(|e| e.to_string())?;
    let host_err = host_out.try_clone().map_err(|e| e.to_string())?;
    let mut host = Command::new(&exe)
        .args(["serve", "--root", root_dir.to_str().unwrap_or("")])
        .env("ACUMEN2_DEV", "1")
        .env("ACUMEN2_ALLOW_PRIVATE_HTTP", "1")
        .env("ACUMEN2_IDLE_TTL_MS", "60000")
        .stdout(Stdio::from(host_out)).stderr(Stdio::from(host_err))
        .spawn().map_err(|e| format!("spawn host: {e}"))?;
    let host_pid = host.id();
    let client = crate::http::builder().timeout(Duration::from_secs(2)).build().unwrap_or_else(|_| reqwest::Client::new());
    let mut identified = false;
    for _ in 0..150 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Ok(response) = client.get(format!("http://127.0.0.1:{port}/mock/state")).send().await {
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
        let log = std::fs::read_to_string(root_dir.join("logs/plugin-host.log")).unwrap_or_default();
        return Err(format!("host did not connect to mock; host log tail:\n{log}"));
    }
    println!("[dev] host pid {host_pid} connected to mock 127.0.0.1:{port}; edit {} and save", spec.dir);
    if let Ok(url) = std::fs::read_to_string(root_dir.join("state/console-url.txt")) {
        if !url.trim().is_empty() {
            println!("[dev] console {}", url.trim());
        }
    }
    let mut last_code = code_sig(&root, &spec);
    let mut last_manifest = manifest_sig(&root, &spec);
    let assets_dir = root.join("res/console-v2");
    let mut last_assets = asset_tree_sig(&assets_dir);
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
            println!("[dev] host exited unexpectedly; see {}/logs", root_dir.display());
            break;
        }
        let cs = code_sig(&root, &spec);
        let ms = manifest_sig(&root, &spec);
        let asig = asset_tree_sig(&assets_dir);
        if asig != last_assets {
            last_assets = asig;
            println!("[dev] assets/UI changed — live reload, 0 rust compiles, host pid {host_pid} untouched");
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
            match run_cargo_build(&root, &spec) {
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
        match pack_and_install(&instance, &root, &spec, seq, &trust_env) {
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
                    println!("[dev] {version} LIVE in {total:.2}s (build {build_secs:.2}s, swap {:.2}s) host pid {host_pid} unchanged", (total - build_secs).max(0.0));
                } else {
                    println!("[dev] {version} installed in {total:.2}s; no running worker yet (next event loads it), host pid {host_pid} unchanged");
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

fn asset_tree_sig(dir: &Path) -> String {
    let mut acc = Vec::new();
    generic_walk(dir, &mut acc);
    util::sha256_hex(&acc)
}

fn generic_walk(path: &Path, acc: &mut Vec<u8>) {
    let Ok(entries) = std::fs::read_dir(path) else { return; };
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
