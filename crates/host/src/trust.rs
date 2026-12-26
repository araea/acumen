//! 宿主信任根与密钥文件管理；签名/信任验证核心位于 acumen-package。

use crate::crypto::{self, TrustEnvelope};
use crate::instance::Instance;
use crate::util::{atomic_write, ensure_dir, now_secs};
use acumen_proto::canonical_json;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub use acumen_package::trust::{
    EMBEDDED_TRUST, embedded_trust, parse_bundle, verify_signed_metadata,
};

pub fn key_dir() -> std::path::PathBuf {
    if let Ok(dir) = crate::util::env_var("ACUMEN_KEYS") {
        return dir.into();
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let clean = std::path::PathBuf::from(&home).join(".config/acumen/keys");
    let legacy = std::path::PathBuf::from(&home).join(".config/acumen2/keys");
    if clean.exists() || !legacy.exists() {
        clean
    } else {
        legacy
    }
}

pub fn load_seed(role: &str) -> Result<String, String> {
    let path = key_dir().join(format!("{role}.key"));
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("read key {}: {e}", path.display()))?;
    let seed = text.trim().to_string();
    hex::decode(&seed).map_err(|_| "key file is not valid hex".to_string())?;
    if seed.len() != 64 {
        return Err("ed25519 seed must be 32 bytes (64 hex chars)".into());
    }
    Ok(seed)
}

pub fn write_seed(role: &str, seed: &str) -> Result<std::path::PathBuf, String> {
    let dir = key_dir();
    ensure_dir(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{role}.key"));
    atomic_write(&path, seed.as_bytes(), 0o600).map_err(|e| e.to_string())?;
    Ok(path)
}

pub fn load_trust(instance: &Instance) -> Result<TrustEnvelope, String> {
    let base = embedded_trust()?;
    let override_path = instance.trust_dir().join("trust-root.json");
    if !override_path.exists() {
        return Ok(base);
    }
    let text = std::fs::read_to_string(&override_path).map_err(|e| e.to_string())?;
    let candidate = parse_bundle(&text)?;
    if candidate.bootstrap_public != base.bootstrap_public {
        return Err("instance trust root bootstrap key differs from embedded root".into());
    }
    if candidate.trust_version < base.trust_version {
        return Err("instance trust root version is older than embedded root".into());
    }
    Ok(candidate)
}

pub fn sign_metadata(signed: Value, _role: &str, seed_hex: &str) -> Result<Value, String> {
    let public = crypto::public_from_seed(seed_hex)?;
    let payload = canonical_json(&signed).into_bytes();
    let sig = crypto::sign_bytes(seed_hex, &payload)?;
    Ok(json!({
        "signatures": [{"keyid": crypto::key_id(&public), "sig": sig}],
        "signed": signed,
    }))
}

fn get_or_create_key(role: &str) -> Result<(String, String), String> {
    if let Ok(seed) = load_seed(role) {
        let public = crypto::public_from_seed(&seed)?;
        return Ok((seed, public));
    }
    let (seed, public) = crypto::generate_key()?;
    write_seed(role, &seed)?;
    Ok((seed, public))
}

pub fn keygen(emit_trust: Option<&std::path::Path>) -> Result<Value, String> {
    let (root_seed, root_pub) = get_or_create_key("root")?;
    let (targets_seed, targets_pub) = get_or_create_key("targets")?;
    let (snapshot_seed, snapshot_pub) = get_or_create_key("snapshot")?;
    let (timestamp_seed, timestamp_pub) = get_or_create_key("timestamp")?;
    let (_publisher_seed, publisher_pub) = get_or_create_key("publisher")?;
    let roles = [
        ("root", &root_pub, &root_seed),
        ("targets", &targets_pub, &targets_seed),
        ("snapshot", &snapshot_pub, &snapshot_seed),
        ("timestamp", &timestamp_pub, &timestamp_seed),
    ];
    let mut keys = serde_json::Map::new();
    for (_, public, _) in roles {
        let kid = crypto::key_id(public);
        keys.insert(
            kid,
            json!({"keytype": "ed25519", "scheme": "ed25519", "keyval": {"public": public}}),
        );
    }
    let role_ids = |public: &str| json!({"keyids": [crypto::key_id(public)], "threshold": 1});
    let expires = (chrono::Utc::now() + chrono::Duration::days(365))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let signed = json!({
        "_type": "root", "spec_version": "1.0.31", "version": 1, "expires": expires,
        "consistent_snapshot": true, "keys": keys,
        "roles": {
            "root": role_ids(&root_pub), "targets": role_ids(&targets_pub),
            "snapshot": role_ids(&snapshot_pub), "timestamp": role_ids(&timestamp_pub),
        }
    });
    let root_meta = sign_metadata(signed, "root", &root_seed)?;
    let mut publishers = BTreeMap::new();
    publishers.insert(
        "araea".to_string(),
        acumen_proto::PublisherKey {
            role: "package".into(),
            public: publisher_pub.clone(),
            note: "知微官方插件签名密钥".into(),
        },
    );
    let mut envelope = TrustEnvelope {
        trust_version: 1,
        bootstrap_public: root_pub.clone(),
        tuf: root_meta,
        publishers,
        signature: String::new(),
    };
    envelope.sign_with(&root_seed)?;
    let text = serde_json::to_vec_pretty(&envelope).map_err(|e| e.to_string())?;
    let dir = key_dir();
    ensure_dir(&dir).map_err(|e| e.to_string())?;
    atomic_write(&dir.join("trust-root.json"), &text, 0o644).map_err(|e| e.to_string())?;
    if let Some(target) = emit_trust {
        atomic_write(target, &text, 0o644).map_err(|e| e.to_string())?;
    }
    Ok(json!({
        "keys_dir": dir, "bootstrap_public": root_pub, "publisher_public": publisher_pub,
        "key_id": crypto::key_id(&publisher_pub), "trust_version": 1, "generated_at": now_secs(),
    }))
}
