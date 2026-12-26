use crate::crypto;
use crate::instance::Instance;
use crate::pkg;
use crate::trust;
use crate::update::expiry_from_now;
use crate::util::{atomic_write, ensure_dir, sha256_hex};
use flate2::Compression;
use flate2::write::GzEncoder;
use std::io::Write;
use acumen_proto::{canonical_json, safe_relative_path};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn meta_bytes(meta: &Value) -> Result<Vec<u8>, String> {
    serde_json::to_vec(meta).map_err(|e| e.to_string())
}

fn meta_ref(meta: &Value, _name: &str) -> Result<Value, String> {
    let bytes = meta_bytes(meta)?;
    Ok(
        json!({"version": meta.pointer("/signed/version").and_then(Value::as_u64).unwrap_or(0), "length": bytes.len(), "hashes": {"sha256": sha256_hex(&bytes)}}),
    )
}

fn max_version(meta_dir: &Path, kind: &str) -> u64 {
    let suffix = format!(".{kind}.json");
    let Ok(entries) = std::fs::read_dir(meta_dir) else {
        return 0;
    };
    let mut max = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if let Some(stem) = name.strip_suffix(&suffix) {
            if let Ok(v) = stem.parse::<u64>() {
                max = max.max(v);
            }
        }
    }
    max
}

fn write_meta(path: &Path, meta: &Value) -> Result<(), String> {
    let bytes = meta_bytes(meta)?;
    atomic_write(path, &bytes, 0o644).map_err(|e| e.to_string())
}

pub fn repo_init(repo_dir: &Path) -> Result<Value, String> {
    let meta = repo_dir.join("metadata");
    ensure_dir(&meta).map_err(|e| e.to_string())?;
    ensure_dir(&repo_dir.join("targets")).map_err(|e| e.to_string())?;
    let trust_path = trust::key_dir().join("trust-root.json");
    let trust_value: Value = serde_json::from_str(
        &std::fs::read_to_string(&trust_path)
            .map_err(|e| format!("read {}: {e}", trust_path.display()))?,
    )
    .map_err(|e| format!("parse trust-root.json: {e}"))?;
    let root_meta = trust_value
        .get("tuf")
        .cloned()
        .ok_or("trust-root.json missing tuf")?;
    if root_meta.pointer("/signed/_type").and_then(Value::as_str) != Some("root") {
        return Err("trust-root.json tuf is not signed root metadata".into());
    }
    write_meta(&meta.join("1.root.json"), &root_meta)?;
    if meta.join("1.targets.json").exists() {
        return Ok(
            json!({"initialized": false, "root": 1, "targets": max_version(&meta, "targets"), "snapshot": max_version(&meta, "snapshot")}),
        );
    }
    let targets_seed = trust::load_seed("targets")?;
    let targets_signed = json!({"_type": "targets", "spec_version": "1.0.31", "version": 1, "expires": expiry_from_now(365), "targets": {}});
    let targets_meta = trust::sign_metadata(targets_signed, "targets", &targets_seed)?;
    write_meta(&meta.join("1.targets.json"), &targets_meta)?;
    let snapshot_seed = trust::load_seed("snapshot")?;
    let snapshot_signed = json!({"_type": "snapshot", "spec_version": "1.0.31", "version": 1, "expires": expiry_from_now(365), "meta": {"targets.json": meta_ref(&targets_meta, "targets")?}});
    let snapshot_meta = trust::sign_metadata(snapshot_signed, "snapshot", &snapshot_seed)?;
    write_meta(&meta.join("1.snapshot.json"), &snapshot_meta)?;
    let timestamp_seed = trust::load_seed("timestamp")?;
    let timestamp_signed = json!({"_type": "timestamp", "spec_version": "1.0.31", "version": 1, "expires": expiry_from_now(14), "meta": {"snapshot.json": meta_ref(&snapshot_meta, "snapshot")?}});
    let timestamp_meta = trust::sign_metadata(timestamp_signed, "timestamp", &timestamp_seed)?;
    write_meta(&meta.join("timestamp.json"), &timestamp_meta)?;
    Ok(json!({"initialized": true, "root": 1, "targets": 1, "snapshot": 1, "timestamp": 1}))
}

pub fn repo_publish(repo_dir: &Path, packages: &[PathBuf], channel: &str) -> Result<Value, String> {
    if !repo_dir.join("metadata/1.targets.json").exists() {
        repo_init(repo_dir)?;
    }
    let meta_dir = repo_dir.join("metadata");
    let target_dir = repo_dir.join("targets");
    let trust_text = std::fs::read_to_string(trust::key_dir().join("trust-root.json"))
        .map_err(|e| e.to_string())?;
    let bundle = trust::parse_bundle(&trust_text)?;
    let current_targets_version = max_version(&meta_dir, "targets").max(1);
    let current_targets: Value = serde_json::from_slice(
        &std::fs::read(meta_dir.join(format!("{current_targets_version}.targets.json")))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut targets_signed = current_targets
        .get("signed")
        .cloned()
        .ok_or("targets metadata missing signed")?;
    let mut target_map = targets_signed
        .get("targets")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut new_pkgs = Vec::new();
    for path in packages {
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let verified = pkg::verify_package_any_platform(&bytes, &bundle)?;
        let manifest = verified.manifest.clone();
        let sha = sha256_hex(&bytes);
        let arch_tag = if manifest.platform.arch.is_empty() {
            "unknown"
        } else {
            manifest.platform.arch.as_str()
        };
        let os_tag = if manifest.platform.os.is_empty() {
            "unknown"
        } else {
            manifest.platform.os.as_str()
        };
        let abi_tag = if manifest.platform.abi.is_empty() {
            "native"
        } else {
            manifest.platform.abi.as_str()
        };
        let epoch_tag = if manifest.version_epoch > 0 {
            format!("-e{}", manifest.version_epoch)
        } else {
            String::new()
        };
        let filename = format!(
            "{}-{}{}-{}-{}-{}.apkg",
            manifest.id, manifest.version, epoch_tag, os_tag, arch_tag, abi_tag
        );
        let platform_value = serde_json::to_value(&manifest.platform).unwrap_or(Value::Null);
        let protocol_value = json!({"min": manifest.protocol.min, "max": manifest.protocol.max});
        for (name, entry) in &target_map {
            let same_platform = entry
                .pointer("/custom/platform")
                .map(|p| p == &platform_value)
                .unwrap_or(true);
            if entry.pointer("/custom/package_id").and_then(Value::as_str) == Some(&manifest.id)
                && entry.pointer("/custom/version").and_then(Value::as_str)
                    == Some(&manifest.version)
                && entry
                    .pointer("/custom/version_epoch")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    == manifest.version_epoch as u64
                && same_platform
                && name != &filename
            {
                return Err(format!(
                    "{} {} for this platform already published with different content; bump version",
                    manifest.id, manifest.version
                ));
            }
        }
        let dist = target_dir.join(format!("{sha}.{filename}"));
        if dist.exists() {
            let existing = std::fs::read(&dist).map_err(|e| e.to_string())?;
            if sha256_hex(&existing) != sha {
                return Err(format!("existing target file {} differs", dist.display()));
            }
        } else {
            atomic_write(&dist, &bytes, 0o644).map_err(|e| e.to_string())?;
        }
        let entry = json!({
            "length": bytes.len(),
            "hashes": {"sha256": sha},
            "custom": {
                "kind": "package",
                "package_id": manifest.id,
                "version": manifest.version,
                "version_epoch": manifest.version_epoch,
                "display_name": manifest.display_name,
                "summary": manifest.summary,
                "tagline": manifest.tagline,
                "section": manifest.section,
                "rank": manifest.rank,
                "panel_count": manifest.panels.len(),
                "features": manifest.feature_ids(),
                "permissions": manifest.permissions,
                "requires": manifest.requires,
                "channel": channel,
                "config_version": manifest.config_version,
                "state_schema": manifest.state_schema,
                "platform": platform_value,
                "protocol": protocol_value,
                "min_host": if manifest.protocol.min >= 2 { Value::String("3.0.0".into()) } else { Value::Null },
                "filename": filename,
            }
        });
        target_map.insert(filename.clone(), entry);
        new_pkgs.push(json!({"id": manifest.id, "version": manifest.version, "version_epoch": manifest.version_epoch, "sha256": sha, "size": bytes.len(), "filename": filename}));
    }
    targets_signed["targets"] = Value::Object(target_map);
    let targets_next = current_targets_version + 1;
    targets_signed["version"] = json!(targets_next);
    targets_signed["expires"] = json!(expiry_from_now(365));
    let targets_seed = trust::load_seed("targets")?;
    let targets_meta = trust::sign_metadata(targets_signed, "targets", &targets_seed)?;
    write_meta(
        &meta_dir.join(format!("{targets_next}.targets.json")),
        &targets_meta,
    )?;
    let snapshot_next = max_version(&meta_dir, "snapshot").max(1) + 1;
    let snapshot_seed = trust::load_seed("snapshot")?;
    let snapshot_signed = json!({
        "_type": "snapshot", "spec_version": "1.0.31", "version": snapshot_next,
        "expires": expiry_from_now(365),
        "meta": {"targets.json": meta_ref(&targets_meta, "targets")?}
    });
    let snapshot_meta = trust::sign_metadata(snapshot_signed, "snapshot", &snapshot_seed)?;
    write_meta(
        &meta_dir.join(format!("{snapshot_next}.snapshot.json")),
        &snapshot_meta,
    )?;
    let timestamp_seed = trust::load_seed("timestamp")?;
    let timestamp_next = std::fs::read_to_string(meta_dir.join("timestamp.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.pointer("/signed/version").and_then(Value::as_u64))
        .unwrap_or(0)
        + 1;
    let timestamp_signed = json!({
        "_type": "timestamp", "spec_version": "1.0.31", "version": timestamp_next,
        "expires": expiry_from_now(7),
        "meta": {"snapshot.json": meta_ref(&snapshot_meta, "snapshot")?}
    });
    let timestamp_meta = trust::sign_metadata(timestamp_signed, "timestamp", &timestamp_seed)?;
    write_meta(&meta_dir.join("timestamp.json"), &timestamp_meta)?;
    Ok(json!({
        "targets_version": targets_next,
        "snapshot_version": snapshot_next,
        "timestamp_version": timestamp_next,
        "packages": new_pkgs,
    }))
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace('\\', "/");
            if !safe_relative_path(&rel) {
                return Err(format!("unsafe asset path {rel}"));
            }
            out.push((rel, std::fs::read(&path).map_err(|e| e.to_string())?));
        }
    }
    Ok(())
}

fn compressible_asset(path: &str) -> bool {
    matches!(
        path.rsplit('.').next().unwrap_or(""),
        "html" | "css" | "js" | "mjs" | "json" | "webmanifest" | "svg" | "txt"
    )
}

fn gzip_asset(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(bytes).map_err(|e| e.to_string())?;
    enc.finish().map_err(|e| e.to_string())
}

pub fn assets_pack(src_dir: &Path, out_dir: &Path, version: &str) -> Result<Value, String> {
    let mut files = Vec::new();
    collect_files(src_dir, src_dir, &mut files)?;
    if files.is_empty() {
        return Err("asset source directory is empty".into());
    }
    // 预压缩文本资源并纳入同一份签名清单：宿主直接零开销发送 gzip，浏览器首屏少下载约 5 倍字节。
    let originals: Vec<(String, Vec<u8>)> = files
        .iter()
        .filter(|(path, _)| !path.ends_with(".gz"))
        .cloned()
        .collect();
    files.retain(|(path, _)| !path.ends_with(".gz"));
    for (path, bytes) in &originals {
        if compressible_asset(path) && bytes.len() >= 512 {
            if let Ok(gz) = gzip_asset(bytes) {
                if gz.len() + 64 < bytes.len() {
                    files.push((format!("{path}.gz"), gz));
                }
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut entries = Vec::new();
    for (path, bytes) in &files {
        entries.push(crate::console::AssetEntry {
            path: path.clone(),
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
        });
    }
    let seed = trust::load_seed("publisher")?;
    let public = crypto::public_from_seed(&seed)?;
    let key_id = crypto::key_id(&public);
    let payload = format!(
        "acumen2-console-v1\n{}",
        canonical_json(&json!({"version": version, "files": entries}))
    );
    let signature = crypto::sign_bytes(&seed, payload.as_bytes())?;
    let bundle = crate::console::AssetBundle {
        version: version.to_string(),
        files: entries,
        key_id,
        signature,
    };
    ensure_dir(out_dir).map_err(|e| e.to_string())?;
    for (rel, bytes) in &files {
        atomic_write(&out_dir.join(rel), bytes, 0o644).map_err(|e| e.to_string())?;
    }
    atomic_write(
        &out_dir.join("bundle.json"),
        serde_json::to_string_pretty(&bundle)
            .map_err(|e| e.to_string())?
            .as_bytes(),
        0o644,
    )
    .map_err(|e| e.to_string())?;
    Ok(
        json!({"version": version, "files": bundle.files.len(), "key_id": bundle.key_id, "out": out_dir}),
    )
}

pub fn assets_install(instance: &Instance, src_dir: &Path) -> Result<Value, String> {
    let trust = trust::load_trust(instance)?;
    let text = std::fs::read_to_string(src_dir.join("bundle.json"))
        .map_err(|e| format!("read bundle: {e}"))?;
    let bundle: crate::console::AssetBundle =
        serde_json::from_str(&text).map_err(|e| format!("parse bundle: {e}"))?;
    let publisher = trust
        .publishers
        .values()
        .find(|p| crypto::key_id(&p.public) == bundle.key_id)
        .ok_or("bundle signed by untrusted key")?;
    let payload = format!(
        "acumen2-console-v1\n{}",
        canonical_json(&json!({"version": bundle.version, "files": bundle.files}))
    );
    crypto::verify_bytes(&publisher.public, payload.as_bytes(), &bundle.signature)?;
    let mut verified = Vec::new();
    for entry in &bundle.files {
        if !safe_relative_path(&entry.path) {
            return Err(format!("unsafe asset path {}", entry.path));
        }
        let bytes = std::fs::read(src_dir.join(&entry.path))
            .map_err(|e| format!("read {}: {e}", entry.path))?;
        if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha256 {
            return Err(format!("asset digest mismatch: {}", entry.path));
        }
        verified.push((entry.path.clone(), bytes));
    }
    let res_dir = instance.resources_dir();
    ensure_dir(&res_dir).map_err(|e| e.to_string())?;
    let staging = res_dir.join(format!(".console-new-{}", crate::util::random_hex(4)));
    let old = res_dir.join(".console-old");
    let _ = std::fs::remove_dir_all(&staging);
    ensure_dir(&staging).map_err(|e| e.to_string())?;
    for (rel, bytes) in &verified {
        atomic_write(&staging.join(rel), bytes, 0o644).map_err(|e| e.to_string())?;
    }
    atomic_write(&staging.join("bundle.json"), text.as_bytes(), 0o644)
        .map_err(|e| e.to_string())?;
    let target = res_dir.join("console");
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        std::fs::rename(&target, &old).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(
        json!({"installed": true, "version": bundle.version, "files": verified.len(), "dir": target}),
    )
}
