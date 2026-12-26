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
mod migrate_monolith;
mod migrate_packages;
mod pipeline;
mod pkg;
mod receipts;
mod replay;
mod repo_publish;
mod runtime;
mod satori;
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
        return Err("usage: acumen <init|serve|start|stop|restart|status|console|logs|doctor|install|remove|list|rollback|update|config|migrate|pack|new-plugin|dev|repo|assets|history>".into());
    };
    let rest = &args[1..];
    match cmd {
        "version" | "--version" => {
            println!("acumen {}", env!("CARGO_PKG_VERSION"));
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
        "migrate" => cmd_migrate(rest),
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
        "remove" => cmd_remove(rest),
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

fn cmd_remove(rest: &[String]) -> Result<u32, String> {
    let id = positional(rest).ok_or("remove 需要 <包 ID>")?;
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let mut cfg = config::HostConfig::load(&inst.config_path())?;
    let mut state = pkg::InstalledState::load(&inst)?;
    let msg = pkg::uninstall(&inst, &mut state, &mut cfg, id)?;
    println!("{msg}");
    Ok(0)
}

fn cmd_rollback(rest: &[String]) -> Result<u32, String> {
    let id = positional(rest).ok_or("rollback 需要 <包 ID>")?;
    let inst = resolve_instance(rest)?;
    let _lock = inst.lock()?;
    let mut state = pkg::InstalledState::load(&inst)?;
    let mut recorded = 0u32;
    if let Some(pkg) = state.packages.get(id) {
        if let Ok(db) = db::Db::open(&inst.db_path()) {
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
            let report = coreupdate::publish_core(
                std::path::Path::new(&dir),
                std::path::Path::new(&binary),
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
            if let Some(v) = flag_value(rest, "--add-repo") {
                if !cfg.update.repositories.contains(&v) {
                    cfg.update.repositories.push(v);
                }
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
        acumen_proto::Semver::parse(env!("CARGO_PKG_VERSION")).unwrap_or(acumen_proto::Semver {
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

fn migrate_target_root(rest: &[String]) -> Option<String> {
    flag_value(rest, "--root").or_else(|| flag_value(rest, "--to"))
}

fn resolve_migrate_instance(
    rest: &[String],
    default_home_target: bool,
) -> Result<instance::Instance, String> {
    let root = if let Some(r) = migrate_target_root(rest) {
        Some(r)
    } else if default_home_target {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
        Some(format!("{home}/acumen"))
    } else {
        None
    };
    let inst = instance::Instance::resolve(root.as_deref())?;
    inst.init()?;
    Ok(inst)
}

fn is_v2_source_dir(from: &std::path::Path) -> bool {
    from.join("state/packages.json").exists()
        || from.join("data/acumen.db").exists()
        || from.join("data/acumen2.db").exists()
}

fn plan_file_is_v2(inst: &instance::Instance, plan_id: &str) -> bool {
    let p = inst
        .migration_dir()
        .join("plans")
        .join(format!("{plan_id}.json"));
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("kind")
                .and_then(serde_json::Value::as_str)
                .map(|s| s == "v2")
        })
        .unwrap_or(false)
}

fn migrate_verify_auto(
    inst: &instance::Instance,
    prefer_v2: Option<bool>,
) -> Result<serde_json::Value, String> {
    let first_v2 = prefer_v2.unwrap_or_else(|| {
        let v2p = inst.state_dir().join("migration2.json");
        let v1p = inst.state_dir().join("migration.json");
        if v2p.exists() && !v1p.exists() {
            true
        } else if v1p.exists() && !v2p.exists() {
            false
        } else {
            v2p.exists()
        }
    });
    if first_v2 {
        match migrate_packages::verify(inst) {
            Ok(v) => Ok(v),
            Err(e1) => migrate_monolith::verify(inst)
                .map_err(|e2| format!("旧版迁移核验失败：{e1}；另一格式：{e2}")),
        }
    } else {
        match migrate_monolith::verify(inst) {
            Ok(v) => Ok(v),
            Err(e1) => migrate_packages::verify(inst)
                .map_err(|e2| format!("迁移核验失败：{e1}；另一格式：{e2}")),
        }
    }
}

fn migrate_rollback_auto(
    inst: &instance::Instance,
    force: bool,
    prefer_v2: Option<bool>,
) -> Result<serde_json::Value, String> {
    let first_v2 = prefer_v2.unwrap_or_else(|| {
        let v2p = inst.state_dir().join("migration2.json");
        let v1p = inst.state_dir().join("migration.json");
        if v2p.exists() && !v1p.exists() {
            true
        } else if v1p.exists() && !v2p.exists() {
            false
        } else {
            v2p.exists()
        }
    });
    if first_v2 {
        match migrate_packages::rollback(inst, force) {
            Ok(v) => Ok(v),
            Err(e1) => migrate_monolith::rollback(inst, force)
                .map_err(|e2| format!("回滚失败：{e1}；另一格式：{e2}")),
        }
    } else {
        match migrate_monolith::rollback(inst, force) {
            Ok(v) => Ok(v),
            Err(e1) => migrate_packages::rollback(inst, force)
                .map_err(|e2| format!("回滚失败：{e1}；另一格式：{e2}")),
        }
    }
}

fn cmd_migrate(rest: &[String]) -> Result<u32, String> {
    let auto = flag(rest, "--auto");
    let inst = resolve_migrate_instance(rest, auto)?;
    if flag(rest, "--plan") {
        let from = flag_value(rest, "--from").ok_or("migrate --plan 需要 --from <旧实例目录>")?;
        let from_path = std::path::Path::new(&from);
        let is_v2 = is_v2_source_dir(from_path);
        let plan = if is_v2 {
            migrate_packages::plan(&inst, from_path)?
        } else {
            serde_json::to_value(migrate_monolith::plan(&inst, from_path)?).unwrap_or_default()
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&plan).unwrap_or_default()
        );
        return Ok(0);
    }
    if let Some(id) = flag_value(rest, "--apply") {
        let is_v2 = plan_file_is_v2(&inst, &id);
        let report = if is_v2 {
            migrate_packages::apply(&inst, &id, flag(rest, "--stop-old"))?
        } else {
            migrate_monolith::apply(&inst, &id, flag(rest, "--stop-old"))?
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Ok(0);
    }
    if flag(rest, "--verify") {
        let report = migrate_verify_auto(&inst, None)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Ok(if report["ok"].as_bool().unwrap_or(false) {
            0
        } else {
            2
        });
    }
    if flag(rest, "--rollback") {
        let report = migrate_rollback_auto(&inst, flag(rest, "--force"), None)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
        return Ok(0);
    }
    if auto {
        let from = flag_value(rest, "--from").ok_or("migrate --auto 需要 --from <旧实例目录>（可选 --to/--root <新实例目录>，默认 ~/acumen）")?;
        let from_path = std::path::PathBuf::from(&from);
        let from_abs = from_path
            .canonicalize()
            .map_err(|e| format!("找不到旧实例目录 {from}: {e}"))?;
        let target_abs = inst.root.canonicalize().unwrap_or(inst.root.clone());
        if from_abs == target_abs {
            return Err("迁移源目录与目标目录相同；请用 --to 指定一个不同的新目录（迁移校验通过后再切换服务），避免覆盖源数据。".into());
        }
        if is_v2_source_dir(&from_abs) == false && !from_abs.join("data/bot.db").exists() {
            return Err(format!("{from} 看起来不是可识别的旧版知微实例（既没有 data/bot.db，也没有 packages.json）。").into());
        }
        let is_v2 = is_v2_source_dir(&from_abs);
        let stop_old = flag(rest, "--stop-old");
        let no_rollback = flag(rest, "--no-rollback");

        // 1) 生成计划并打印大白话预检摘要（绝不打印 config 里的 token）
        let plan_val = if is_v2 {
            migrate_packages::plan(&inst, &from_abs)?
        } else {
            serde_json::to_value(migrate_monolith::plan(&inst, &from_abs)?)
                .map_err(|e| e.to_string())?
        };
        let plan_id = plan_val
            .get("plan_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string();
        if plan_id.is_empty() {
            return Err("迁移计划没有生成有效 plan_id".into());
        }
        println!(
            "== 知微一键迁移预检（{}） ==",
            if is_v2 {
                "上一代插件包实例"
            } else {
                "早期单体旧版实例"
            }
        );
        println!("旧数据目录：{}", from_abs.display());
        println!("新实例目录：{}", inst.root.display());
        println!(
            "将迁移：机器人连接配置与令牌、插件配置与插件数据、已安装插件、定时任务与历史记录/统计（旧密钥只写本地 0600 配置，不打印）。"
        );
        if let Some(arr) = plan_val.get("packages_count") {
            println!("旧包数量：{arr}");
        }
        if let Some(arr) = plan_val
            .get("data_summary")
            .and_then(serde_json::Value::as_array)
        {
            println!("数据目录项：{} 项", arr.len());
        }
        let conflicts = plan_val
            .get("conflicts")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !conflicts.is_empty() {
            println!("预检发现需先处理的问题（{} 项）：", conflicts.len());
            for c in conflicts.iter().take(8) {
                println!("  - {}", c.as_str().unwrap_or(&c.to_string()));
            }
        } else {
            println!("预检未发现阻塞冲突。");
        }
        if flag(rest, "--dry-run") {
            println!("（--dry-run：仅预检，未做任何迁移写入。）");
            return Ok(0);
        }
        if conflicts.iter().any(|c| {
            let s = c.as_str().unwrap_or("");
            s.contains("正在运行") && !stop_old
        }) {
            return Err("旧实例仍在运行；请先在 Termux 停掉旧服务后重试，或加 --stop-old 让迁移器自动停旧服务。".into());
        }

        // 2) 执行迁移（内部先备份）
        println!("\n[1/3] 正在备份并迁移数据与配置…");
        let apply_res = if is_v2 {
            migrate_packages::apply(&inst, &plan_id, stop_old)
        } else {
            migrate_monolith::apply(&inst, &plan_id, stop_old)
        };
        let apply_report = match apply_res {
            Ok(v) => v,
            Err(e) => {
                if !no_rollback {
                    let rb = migrate_rollback_auto(&inst, true, Some(is_v2));
                    println!(
                        "迁移未完成，已尝试自动回滚：{}",
                        if rb.is_ok() {
                            "已回滚"
                        } else {
                            "无可用备份或回滚报错"
                        }
                    );
                    if let Ok(r) = rb {
                        println!("{}", serde_json::to_string_pretty(&r).unwrap_or_default());
                    }
                }
                return Err(format!("迁移执行失败：{e}").into());
            }
        };
        println!(
            "迁移执行完成，报告：{}",
            serde_json::to_string_pretty(&apply_report).unwrap_or_default()
        );

        // 3) 核验，失败自动回滚
        println!("\n[2/3] 正在做迁移后一致性核验…");
        let ver_res = migrate_verify_auto(&inst, Some(is_v2));
        let ver_ok = ver_res
            .as_ref()
            .ok()
            .and_then(|v| v.get("ok").and_then(serde_json::Value::as_bool))
            .unwrap_or(false);
        if !ver_ok {
            println!(
                "核验未通过：{}",
                serde_json::to_string_pretty(&ver_res).unwrap_or_default()
            );
            if !no_rollback {
                let rb = migrate_rollback_auto(&inst, true, Some(is_v2));
                match &rb {
                    Ok(r) => println!(
                        "已自动回滚到新迁移前的备份：{}",
                        serde_json::to_string_pretty(r).unwrap_or_default()
                    ),
                    Err(re) => println!(
                        "自动回滚失败，请手动运行 acumen migrate --rollback --root {} --force：{re}",
                        inst.root.display()
                    ),
                }
            }
            return Err("迁移后核验未通过".into());
        }
        match ver_res.as_ref() {
            Ok(ver) => println!("{}", serde_json::to_string_pretty(ver).unwrap_or_default()),
            Err(error) => println!(
                "{{\"error\": {}}}",
                serde_json::Value::String(error.clone())
            ),
        }
        println!("\n[3/3] 迁移完成且校验通过！");
        println!("下一步：");
        println!(
            "  1) 启动新实例：acumen start --root {}（或配置 runit 服务后启动）",
            inst.root.display()
        );
        println!("  2) 确认插件与连接正常后，再停用旧实例服务。");
        println!(
            "  若发现问题可一键回滚：acumen migrate --rollback --root {}",
            inst.root.display()
        );
        return Ok(0);
    }
    Err("用法: acumen migrate (--auto [--dry-run] --from <旧实例> [--to <新实例>] [--stop-old] [--no-rollback] | --from <旧实例> --plan | --apply <计划ID> [--stop-old] | --verify | --rollback [--force])".into())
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
    let migration = std::fs::read_to_string(inst.state_dir().join("migration.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
    let report = doctor::report(&inst);
    if flag(rest, "--json") {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "root": inst.root,
            "host_pid": pid,
            "host_running": alive,
            "console_url": console.trim(),
            "packages": state.packages.values().map(|p| serde_json::json!({
                "id": p.id, "version": p.version, "pinned": p.pinned,
                "features": p.features.iter().map(|f| serde_json::json!({"id": f, "enabled": cfg.plugin_enabled(f)})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "migration": migration,
            "doctor_ok": report["ok"],
        })).unwrap_or_default());
        return Ok(0);
    }
    println!("知微 Acumen {}", env!("CARGO_PKG_VERSION"));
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
    if let Some(m) = &migration {
        println!(
            "  · 迁移：{} {}",
            m["status"].as_str().unwrap_or(""),
            m["plan_id"].as_str().unwrap_or("")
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
