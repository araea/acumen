/// 二进制内嵌版本标记（16 字节固定槽位）：发布编排器在不重新编译/链接的情况下原位改写版本号，
/// 使「只发版本号/文档」的发布跳过整 crate 编译。`host_version` 中的 black_box 阻止编译器把
/// 标记常量折叠进指令，确保运行期始终从 .rodata 中可被替换的字节读取。
pub const HOST_VERSION_MARKER: &str = "ACUMENVER[12.24.0         ]";

pub fn host_version() -> &'static str {
    let raw = std::hint::black_box(HOST_VERSION_MARKER);
    let inner = raw
        .strip_prefix("ACUMENVER[")
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw);
    inner.trim()
}

mod app;
mod cdp_shot;
mod config;
mod configapi;
mod configcli;
mod console;
mod coreupdate;
mod crypto;
mod ctl;
mod db;
mod dev;
mod directory;
mod dispatch;
mod doctor;
mod event;
mod eventlog;
mod gallery;
mod gate;
mod history;
mod http;
mod index;
mod instance;
mod jobs;
mod logstore;
mod matcher;
mod outbound_media;
mod pipeline;
mod pkg;
mod receipts;
mod replay;
mod repo_publish;
mod runtime;
mod satori;
mod satori_module;
mod scheduler;
mod search;
mod serve;
mod services;
mod social;
mod trust;
mod update;
mod util;

use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args).await {
        Ok(code) => ExitCode::from(code as u8),
        Err(error) => {
            eprintln!("acumen: {error}");
            ExitCode::from(1)
        }
    }
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn positional(args: &[String]) -> Option<&String> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if matches!(a.as_str(), "--root" | "--dir") {
            i += 2;
            continue;
        }
        if a.starts_with("--") {
            i += 1;
            continue;
        }
        return Some(a);
    }
    None
}

fn root_arg(args: &[String]) -> Option<String> {
    flag_value(args, "--root")
}

fn resolve_instance(args: &[String]) -> Result<instance::Instance, String> {
    let inst = instance::Instance::resolve(root_arg(args).as_deref())?;
    inst.init()?;
    Ok(inst)
}

async fn run(args: &[String]) -> Result<u32, String> {
    let Some(cmd) = args.first().map(String::as_str) else {
        return Err("usage: acumen <init|serve|start|stop|restart|status|console|logs|doctor|install|remove|list|rollback|update|config|pack|new-plugin|dev|repo|assets|history>".into());
    };
    let rest = &args[1..];
    match cmd {
        "version" | "--version" => {
            println!("acumen {}", host_version());
            Ok(0)
        }
        "keygen" => {
            let emit = flag_value(rest, "--emit-trust").map(std::path::PathBuf::from);
            let info = trust::keygen(emit.as_deref())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&info).unwrap_or_default()
            );
            Ok(0)
        }
        "dev" => {
            let feature = positional(rest).ok_or("dev 需要 <功能ID>，例如 acumen dev echo")?;
            let root = flag_value(rest, "--root");
            let dir = flag_value(rest, "--dir");
            let port = flag_value(rest, "--port")
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(5781);
            dev::run(feature, root.as_deref(), port, dir.as_deref()).await?;
            Ok(0)
        }
        "new-plugin" | "scaffold" => {
            let dir_val = flag_value(rest, "--dir");
            let name = rest
                .iter()
                .find(|a| !a.starts_with("--") && dir_val.as_deref() != Some(a.as_str()))
                .ok_or("new-plugin 需要 <名字>，例如 acumen new-plugin hello --dir ~/dev/hello")?;
            dev::new_plugin(name, dir_val.as_deref())?;
            Ok(0)
        }
        "serve" => {
            let inst = resolve_instance(rest)?;
            serve::run(inst).await?;
            Ok(0)
        }
        "start" | "stop" | "restart" | "console" | "logs" | "service" => ctl::run(cmd, rest).await,
        "config" => configcli::cmd(rest),
        "repo" => cmd_repo(rest),
        "assets" => cmd_assets(rest),
        "update" => cmd_update(rest).await,
        "search" => cmd_search(rest),
        "enable" => cmd_toggle(rest, true),
        "disable" => cmd_toggle(rest, false),
        "lock" => cmd_lock(rest, true),
        "unlock" => cmd_lock(rest, false),
        "pack" => cmd_pack(rest),
        "install" => cmd_install(rest),
        "status" => cmd_status(rest),
        "list" => cmd_list(rest),
        "remove" | "uninstall" => cmd_remove(rest),
        "rollback" => cmd_rollback(rest),
        "init" => cmd_init(rest),
        "doctor" => cmd_doctor(rest),
        "history" | "archive" => cmd_history(rest),
        "replay" => replay::cmd(rest),
        other => Err(format!("unknown command: {other}")),
    }
}

fn cmd_pack(rest: &[String]) -> Result<u32, String> {
    let manifest_path = flag_value(rest, "--manifest").ok_or("pack 需要 --manifest <清单.json>")?;
    let out_path = flag_value(rest, "--out").ok_or("pack 需要 --out <文件.apkg>")?;
    let text =
        std::fs::read_to_string(&manifest_path).map_err(|e| format!("read manifest: {e}"))?;
    let mut manifest: acumen_proto::Manifest =
        serde_json::from_str(&text).map_err(|e| format!("parse manifest: {e}"))?;
    let mut files: Vec<pkg::PackFile> = Vec::new();
    if let Some(binary) = flag_value(rest, "--binary") {
        let entry = flag_value(rest, "--entry").unwrap_or_else(|| manifest.entry.clone());
        let bytes = std::fs::read(&binary).map_err(|e| format!("read binary {}: {e}", binary))?;
        files.push(pkg::PackFile {
            path: entry,
            bytes,
            mode: 0o755,
        });
    }
    let mut i = 0;
    while i < rest.len() {
        if rest[i] == "--file" {
            let spec = rest.get(i + 1).ok_or("--file 需要 <源>:<包内路径>")?;
            // Use rsplit_once so Windows drive prefixes like C:\path survive.
            let (src, dest) = spec.rsplit_once(':').ok_or("--file 需要 <源>:<包内路径>")?;
            let bytes = std::fs::read(src).map_err(|e| format!("read {}: {e}", src))?;
            let mode = if flag(rest, "--exec-file") {
                0o755
            } else {
                0o644
            };
            files.push(pkg::PackFile {
                path: dest.to_string(),
                bytes,
                mode,
            });
            i += 2;
            continue;
        }
        i += 1;
    }
    for res in &mut manifest.resources {
        if let Some(file) = files.iter().find(|f| f.path == res.path) {
            res.sha256 = util::sha256_hex(&file.bytes);
            res.size = file.bytes.len() as u64;
        }
    }
    if let Some(kind) = flag_value(rest, "--kind").or_else(|| flag_value(rest, "--asset-kind")) {
        let _ = kind;
    }
    let seed = trust::load_seed("publisher")?;
    let public = crypto::public_from_seed(&seed)?;
    let key_id = crypto::key_id(&public);
    let bytes = pkg::pack(&manifest, files, &key_id, &seed)?;
    util::atomic_write(std::path::Path::new(&out_path), &bytes, 0o644)
        .map_err(|e| format!("write package: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "id": manifest.id,
            "version": manifest.version,
            "out": out_path,
            "size": bytes.len(),
            "sha256": util::sha256_hex(&bytes),
            "key_id": key_id,
        }))
        .unwrap_or_default()
    );
    Ok(0)
}

fn cmd_init(rest: &[String]) -> Result<u32, String> {
    let inst = resolve_instance(rest)?;
    let path = inst.config_path();
    if !path.exists() {
        let cfg = config::HostConfig::default();
        cfg.save(&path)?;
    }
    let _lock = inst.lock()?;
    let _ = config::HostConfig::load(&path)?;
    println!("instance ready: {}", inst.root.display());
    Ok(0)
}

fn cmd_install(rest: &[String]) -> Result<u32, String> {
    let mut paths: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        if arg == "--batch" {
            let target = rest
                .get(i + 1)
                .ok_or("install --batch 需要 <目录或清单文件>")?;
            let path = std::path::Path::new(target);
            if path.is_dir() {
                let mut entries: Vec<_> = std::fs::read_dir(path)
                    .map_err(|e| format!("read batch dir {}: {e}", path.display()))?
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("apkg"))
                    .collect();
                entries.sort();
                paths.extend(entries.into_iter().map(|p| p.to_string_lossy().to_string()));
            } else {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("read batch list {}: {e}", path.display()))?;
                paths.extend(
                    text.lines()
                        .map(str::trim)
                        .filter(|l| !l.is_empty() && !l.starts_with('#'))
                        .map(str::to_string),
                );
            }
            i += 2;
            continue;
        }
        if arg == "--allow-downgrade" || arg == "--root" {
            i += if arg == "--root" { 2 } else { 1 };
            continue;
        }
        if !arg.starts_with("--") {
            paths.push(arg.clone());
        }
        i += 1;
    }
    if paths.is_empty() {
        return Err("install 需要 <包文件> 或 --batch <目录|清单>".into());
    }
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let mut cfg = config::HostConfig::load(&inst.config_path())?;
    let mut state = pkg::InstalledState::load(&inst)?;
    let trust = trust::load_trust(&inst)?;
    let allow_downgrade = flag(rest, "--allow-downgrade");
    let mut entries = Vec::with_capacity(paths.len());
    for path in &paths {
        let bytes = std::fs::read(path).map_err(|e| format!("read package {}: {e}", path))?;
        entries.push((path.clone(), bytes));
    }
    if entries.len() == 1 {
        let outcome = pkg::install_bytes(
            &inst,
            &mut state,
            &mut cfg,
            &entries[0].1,
            &trust,
            &entries[0].0,
            allow_downgrade,
        )?;
        println!(
            "{}",
            serde_json::to_string_pretty(&outcome).unwrap_or_default()
        );
    } else {
        let outcomes = pkg::install_batch(
            &inst,
            &mut state,
            &mut cfg,
            &entries,
            &trust,
            allow_downgrade,
        )?;
        let changed = outcomes.iter().filter(|o| o.changed).count();
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({
            "count": outcomes.len(), "changed": changed, "generation": state.generation, "outcomes": outcomes
        })).unwrap_or_default());
    }
    Ok(0)
}

fn cmd_list(rest: &[String]) -> Result<u32, String> {
    let inst = resolve_instance(rest)?;
    let cfg = config::HostConfig::load(&inst.config_path())?;
    let state = pkg::InstalledState::load(&inst)?;
    let mut rows = Vec::new();
    for p in state.packages.values() {
        rows.push(serde_json::json!({
            "id": p.id,
            "version": p.version,
            "version_epoch": p.version_epoch,
            "display_name": p.manifest.display_name,
            "features": p.features,
            "enabled": p.manifest.feature_ids().iter().map(|f| (f.clone(), cfg.plugin_enabled(f))).collect::<std::collections::BTreeMap<_, _>>(),
            "previous_versions": p.previous_versions,
            "source": p.source,
        }));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"generation": state.generation, "packages": rows})
        )
        .unwrap_or_default()
    );
    Ok(0)
}

fn package_id_from_apkg(path: &std::path::Path) -> Result<String, String> {
    use std::io::Read as _;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("open package {}: {e}", path.display()))?;
    let mut head = [0u8; 12];
    file.read_exact(&mut head)
        .map_err(|e| format!("read package header {}: {e}", path.display()))?;
    let hlen = u32::from_be_bytes([head[8], head[9], head[10], head[11]]) as usize;
    if hlen == 0 || hlen > 16 * 1024 * 1024 {
        return Err(format!("bad package header size in {}", path.display()));
    }
    let mut buf = vec![0u8; hlen];
    file.read_exact(&mut buf)
        .map_err(|e| format!("read package manifest {}: {e}", path.display()))?;
    let value: serde_json::Value = serde_json::from_slice(&buf)
        .map_err(|e| format!("parse package manifest {}: {e}", path.display()))?;
    let manifest = value.get("manifest").unwrap_or(&value);
    manifest
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| format!("package manifest has no id: {}", path.display()))
}

fn read_batch_remove_ids(target: &str) -> Result<Vec<String>, String> {
    let path = std::path::Path::new(target);
    let mut ids = Vec::new();
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .map_err(|e| format!("read batch dir {}: {e}", path.display()))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("apkg"))
            .collect();
        entries.sort();
        for entry in entries {
            ids.push(package_id_from_apkg(&entry)?);
        }
        return Ok(ids);
    }
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("read batch list {}: {e}", path.display()))?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.ends_with(".apkg") {
            ids.push(package_id_from_apkg(std::path::Path::new(line))?);
        } else {
            for part in line.split(',') {
                let part = part.trim();
                if !part.is_empty() {
                    ids.push(part.to_string());
                }
            }
        }
    }
    Ok(ids)
}

fn cmd_remove(rest: &[String]) -> Result<u32, String> {
    let mut ids: Vec<String> = Vec::new();
    let mut batch = false;
    let mut i = 0;
    while i < rest.len() {
        let arg = &rest[i];
        if arg == "--batch" {
            let target = rest
                .get(i + 1)
                .ok_or("remove --batch 需要 <目录或清单文件>")?;
            ids.extend(read_batch_remove_ids(target)?);
            batch = true;
            i += 2;
            continue;
        }
        if arg == "--root" {
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            i += 1;
            continue;
        }
        for part in arg.split(',') {
            let part = part.trim();
            if !part.is_empty() {
                ids.push(part.to_string());
            }
        }
        i += 1;
    }
    let mut unique: Vec<String> = Vec::new();
    for id in ids {
        if !unique.iter().any(|x| x == &id) {
            unique.push(id);
        }
    }
    if unique.is_empty() {
        return Err("remove 需要 <包 ID>... 或 --batch <目录|清单>".into());
    }
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let mut cfg = config::HostConfig::load(&inst.config_path())?;
    let mut state = pkg::InstalledState::load(&inst)?;
    if unique.len() == 1 && !batch {
        let msg = pkg::uninstall(&inst, &mut state, &mut cfg, &unique[0])?;
        println!("{msg}");
        return Ok(0);
    }
    let results = pkg::uninstall_batch(&inst, &mut state, &mut cfg, &unique)?;
    let mut rows = Vec::with_capacity(results.len());
    let mut failed = 0usize;
    for (id, result) in results {
        match result {
            Ok(message) => rows.push(serde_json::json!({"id": id, "ok": true, "message": message})),
            Err(error) => {
                failed += 1;
                rows.push(serde_json::json!({"id": id, "ok": false, "error": error}));
            }
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "count": rows.len(), "removed": rows.len() - failed, "failed": failed, "results": rows
        }))
        .unwrap_or_default()
    );
    Ok(if failed > 0 { 1 } else { 0 })
}

fn cmd_rollback(rest: &[String]) -> Result<u32, String> {
    let id = positional(rest).ok_or("rollback 需要 <包 ID>")?;
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let mut state = pkg::InstalledState::load(&inst)?;
    let mut recorded = 0u32;
    if let Some(pkg) = state.packages.get(id)
        && let Ok(db) = db::Db::open(&inst.db_path())
    {
        for feature in pkg.manifest.feature_ids() {
            let rows = db
                .query(
                    "SELECT value FROM meta WHERE key = ?",
                    &[db::SqlVal::Text(format!("schema:{feature}"))],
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
    }
    let outcome = pkg::rollback_package(&inst, &mut state, id, recorded)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&outcome).unwrap_or_default()
    );
    Ok(0)
}

fn cmd_doctor(rest: &[String]) -> Result<u32, String> {
    let inst = resolve_instance(rest)?;
    let report = doctor::report(&inst);
    println!(
        "{}",
        serde_json::to_string_pretty(&report).unwrap_or_default()
    );
    Ok(if report["ok"].as_bool().unwrap_or(false) {
        0
    } else {
        2
    })
}

fn cmd_history(rest: &[String]) -> Result<u32, String> {
    let inst = resolve_instance(rest)?;
    let (code, text) = history::cli(&inst, rest)?;
    println!("{text}");
    Ok(code)
}

fn cmd_repo(rest: &[String]) -> Result<u32, String> {
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err("用法: acumen repo <init|publish> --dir <仓库目录> [包文件…]".into());
    };
    let dir = flag_value(rest, "--dir").ok_or("repo 需要 --dir <仓库目录>")?;
    match sub {
        "init" => {
            let report = repo_publish::repo_init(std::path::Path::new(&dir))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "publish" => {
            let packages: Vec<std::path::PathBuf> = rest.iter().skip(1)
                .filter(|a| !a.starts_with("--") && **a != dir)
                .filter(|a| !matches!(rest.iter().position(|x| x == *a), Some(i) if i > 0 && rest[i - 1].starts_with("--")))
                .map(std::path::PathBuf::from).collect();
            if packages.is_empty() {
                return Err("repo publish 需要至少一个 .apkg 文件".into());
            }
            let channel = flag_value(rest, "--channel").unwrap_or_else(|| "stable".into());
            let report =
                repo_publish::repo_publish(std::path::Path::new(&dir), &packages, &channel)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "publish-console" => {
            let assets = flag_value(rest, "--assets")
                .ok_or("repo publish-console 需要 --assets <已签名控制台目录>")?;
            let version = flag_value(rest, "--version")
                .ok_or("repo publish-console 需要 --version <版本>")?;
            let report = coreupdate::publish_console(
                std::path::Path::new(&dir),
                std::path::Path::new(&assets),
                &version,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "publish-core" => {
            let binary =
                flag_value(rest, "--binary").ok_or("repo publish-core 需要 --binary <宿主程序>")?;
            let version =
                flag_value(rest, "--version").ok_or("repo publish-core 需要 --version <版本>")?;
            let notes = flag_value(rest, "--notes").unwrap_or_default();
            let binary_gz = flag_value(rest, "--binary-gz");
            let report = coreupdate::publish_core_with_gz(
                std::path::Path::new(&dir),
                std::path::Path::new(&binary),
                binary_gz.as_deref().map(std::path::Path::new),
                &version,
                &notes,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        other => Err(format!("unknown repo subcommand: {other}")),
    }
}

fn cmd_assets(rest: &[String]) -> Result<u32, String> {
    let Some(sub) = rest.first().map(String::as_str) else {
        return Err("用法: acumen assets <pack|install> …".into());
    };
    match sub {
        "pack" => {
            let dir = flag_value(rest, "--dir").ok_or("assets pack 需要 --dir <源目录>")?;
            let out = flag_value(rest, "--out").ok_or("assets pack 需要 --out <目标目录>")?;
            let version =
                flag_value(rest, "--version").unwrap_or_else(|| format!("{}", util::now_secs()));
            let report = repo_publish::assets_pack(
                std::path::Path::new(&dir),
                std::path::Path::new(&out),
                &version,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "install" => {
            let src = flag_value(rest, "--src")
                .or_else(|| flag_value(rest, "--dir"))
                .ok_or("assets install 需要 --src（或 --dir）<已签名目录>")?;
            let inst = resolve_instance(rest)?;
            let report = repo_publish::assets_install(&inst, std::path::Path::new(&src))?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        other => Err(format!("unknown assets subcommand: {other}")),
    }
}

async fn cmd_update(rest: &[String]) -> Result<u32, String> {
    let sub = rest.first().map(String::as_str).unwrap_or("check");
    match sub {
        "check" | "refresh" => {
            let inst = resolve_instance(rest)?;
            let app = app::App::new(inst)?;
            let report = update::refresh(&app).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "apply" => {
            let inst = resolve_instance(rest)?;
            let app = app::App::new(inst)?;
            let id = flag_value(rest, "--id");
            let report = update::apply(&app, id.as_deref(), flag(rest, "--accept-major")).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "catalog" => {
            let inst = resolve_instance(rest)?;
            let app = app::App::new(inst)?;
            let entries = if flag(rest, "--all") {
                update::catalog_history(&app)?
            } else {
                update::catalog(&app)?
            };
            println!(
                "{}",
                serde_json::to_string_pretty(&entries).unwrap_or_default()
            );
            Ok(0)
        }
        "settings" => {
            let inst = resolve_instance(rest)?;
            let _lock = inst.lock()?;
            let mut cfg = config::HostConfig::load(&inst.config_path())?;
            if let Some(v) = flag_value(rest, "--auto") {
                cfg.update.auto = v == "true" || v == "1" || v == "on";
            }
            if let Some(v) = flag_value(rest, "--channel") {
                cfg.update.channel = v;
            }
            if let Some(v) = flag_value(rest, "--window-start") {
                cfg.update.window_start = v;
            }
            if let Some(v) = flag_value(rest, "--window-end") {
                cfg.update.window_end = v;
            }
            if let Some(v) = flag_value(rest, "--jitter") {
                cfg.update.jitter_seconds = v.parse().unwrap_or(cfg.update.jitter_seconds);
            }
            if let Some(v) = flag_value(rest, "--interval-minutes") {
                cfg.update.check_interval_minutes =
                    v.parse().unwrap_or(cfg.update.check_interval_minutes);
            }
            if flag(rest, "--repo-clear") {
                cfg.update.repositories.clear();
            }
            if let Some(v) = flag_value(rest, "--repo") {
                cfg.update.repositories = vec![v];
            }
            if let Some(v) = flag_value(rest, "--add-repo")
                && !cfg.update.repositories.contains(&v)
            {
                cfg.update.repositories.push(v);
            }
            cfg.save(&inst.config_path())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&cfg.update).unwrap_or_default()
            );
            Ok(0)
        }
        "console" => {
            let inst = resolve_instance(rest)?;
            let app = std::sync::Arc::new(app::App::new(inst)?);
            let report = coreupdate::apply_console(&app).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "core" => {
            let inst = resolve_instance(rest)?;
            let app = std::sync::Arc::new(app::App::new(inst)?);
            let report = coreupdate::apply_core(&app).await?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        "rollback-core" => {
            let inst = resolve_instance(rest)?;
            let app = std::sync::Arc::new(app::App::new(inst)?);
            let report = coreupdate::rollback_core(&app)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&report).unwrap_or_default()
            );
            Ok(0)
        }
        other => Err(format!(
            "unknown update subcommand: {other}（check|apply|catalog|settings|console|core|rollback-core）"
        )),
    }
}

fn cmd_search(rest: &[String]) -> Result<u32, String> {
    let query = rest
        .iter()
        .filter(|a| !a.starts_with("--"))
        .cloned()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let inst = resolve_instance(rest)?;
    let path = inst.state_dir().join("catalog.json");
    let raw: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| serde_json::json!({"packages": []}));
    let channel = config::HostConfig::load(&inst.config_path())
        .map(|c| c.update.channel)
        .unwrap_or_else(|_| "stable".to_string());
    let host =
        acumen_proto::Semver::parse(host_version()).unwrap_or(acumen_proto::Semver {
            major: 3,
            minor: 0,
            patch: 0,
        });
    let entries = update::converge_entries(
        raw.get("packages")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default(),
        &channel,
        &host,
    );
    let state = pkg::InstalledState::load(&inst)?;
    let mut rows = Vec::new();
    for entry in entries {
        let hay = entry.to_string().to_lowercase();
        if !query.is_empty() && !hay.contains(&query) {
            continue;
        }
        let id = entry["id"].as_str().unwrap_or("").to_string();
        let installed = state
            .packages
            .get(&id)
            .map(|p| p.version.clone())
            .or_else(|| state.package_for_feature(&id).map(|p| p.version.clone()));
        rows.push(serde_json::json!({
            "id": id, "version": entry["version"], "display_name": entry["display_name"],
            "summary": entry["summary"], "permissions": entry["permissions"], "size": entry["size"],
            "installed": installed,
        }));
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&rows).unwrap_or_default()
    );
    Ok(0)
}

fn cmd_toggle(rest: &[String], enabled: bool) -> Result<u32, String> {
    let feature = positional(rest).ok_or("需要 <功能ID>")?;
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let state = pkg::InstalledState::load(&inst)?;
    if state.package_for_feature(feature).is_none() {
        return Err(format!("功能 {feature} 尚未安装"));
    }
    let mut cfg = config::HostConfig::load(&inst.config_path())?;
    cfg.set_plugin_enabled(feature, enabled);
    cfg.save(&inst.config_path())?;
    println!("{} enabled={}", feature, enabled);
    Ok(0)
}

fn cmd_lock(rest: &[String], pinned: bool) -> Result<u32, String> {
    let id = positional(rest).ok_or("需要 <包ID>")?;
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let mut state = pkg::InstalledState::load(&inst)?;
    let pkg = state
        .packages
        .get_mut(id)
        .ok_or_else(|| format!("包 {id} 未安装"))?;
    pkg.pinned = pinned;
    state.save(&inst)?;
    println!("{} pinned={}", id, pinned);
    Ok(0)
}

fn cmd_status(rest: &[String]) -> Result<u32, String> {
    let inst = resolve_instance(rest)?;
    let state = pkg::InstalledState::load(&inst)?;
    let cfg = config::HostConfig::load(&inst.config_path())?;
    let pid_path = inst.run_dir().join("host.pid");
    let pid = std::fs::read_to_string(&pid_path)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok());
    let alive = pid.map(util::pid_alive).unwrap_or(false);
    let console =
        std::fs::read_to_string(inst.state_dir().join("console-url.txt")).unwrap_or_default();
    let report = doctor::report(&inst);
    if flag(rest, "--json") {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({
            "version": host_version(),
            "root": inst.root,
            "host_pid": pid,
            "host_running": alive,
            "console_url": console.trim(),
            "packages": state.packages.values().map(|p| serde_json::json!({
                "id": p.id, "version": p.version, "pinned": p.pinned,
                "features": p.features.iter().map(|f| serde_json::json!({"id": f, "enabled": cfg.plugin_enabled(f)})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "doctor_ok": report["ok"],
        })).unwrap_or_default());
        return Ok(0);
    }
    println!("知微 Acumen {}", host_version());
    println!("  实例根：{}", inst.root.display());
    if alive {
        println!("  ✓ 宿主运行中（PID {}）", pid.unwrap_or(0));
    } else {
        println!("  · 宿主未运行");
    }
    if !console.trim().is_empty() {
        println!("  ✓ 控制台 {}", console.trim());
    }
    for p in state.packages.values() {
        let feats: Vec<String> = p
            .features
            .iter()
            .map(|f| {
                format!(
                    "{}{}",
                    f,
                    if cfg.plugin_enabled(f) {
                        ""
                    } else {
                        "(停用)"
                    }
                )
            })
            .collect();
        println!(
            "  · {} v{} [{}]{}",
            p.id,
            p.version,
            feats.join(", "),
            if p.pinned { " 已锁版" } else { "" }
        );
    }
    println!(
        "  诊断：{}",
        if report["ok"].as_bool().unwrap_or(false) {
            "通过"
        } else {
            "有告警"
        }
    );
    Ok(0)
}
