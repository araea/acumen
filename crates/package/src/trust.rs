use crate::crypto::{self, TrustEnvelope};
use acumen_proto::canonical_json;
use serde_json::Value;

pub const EMBEDDED_TRUST: &str = include_str!("../assets/trust-root.json");

pub fn parse_bundle(text: &str) -> Result<TrustEnvelope, String> {
    let bundle: TrustEnvelope =
        serde_json::from_str(text).map_err(|e| format!("parse trust root: {e}"))?;
    bundle.verify()?;
    verify_signed_metadata(&bundle.tuf, None)?;
    Ok(bundle)
}

pub fn verify_signed_metadata(
    meta: &Value,
    allowed_key_ids: Option<&[String]>,
) -> Result<(), String> {
    let signed = meta.get("signed").ok_or("metadata has no signed body")?;
    let signatures = meta
        .get("signatures")
        .and_then(Value::as_array)
        .ok_or("metadata has no signatures")?;
    let keys = signed.get("keys").and_then(Value::as_object);
    let payload = canonical_json(signed).into_bytes();
    let mut valid = 0usize;
    for sig in signatures {
        let Some(keyid) = sig.get("keyid").and_then(Value::as_str) else {
            continue;
        };
        if let Some(allowed) = allowed_key_ids {
            if !allowed.iter().any(|k| k == keyid) {
                continue;
            }
        }
        let public = if let Some(keys) = keys {
            keys.get(keyid)
                .and_then(|k| k.pointer("/keyval/public"))
                .and_then(Value::as_str)
                .map(str::to_string)
        } else {
            None
        };
        let Some(public) = public else {
            continue;
        };
        if crypto::key_id(&public) != keyid {
            continue;
        }
        if let Some(sig_hex) = sig.get("sig").and_then(Value::as_str) {
            if crypto::verify_bytes(&public, &payload, sig_hex).is_ok() {
                valid += 1;
            }
        }
    }
    if valid >= 1 {
        Ok(())
    } else {
        Err("no valid signatures for metadata".into())
    }
}

pub fn embedded_trust() -> Result<TrustEnvelope, String> {
    parse_bundle(EMBEDDED_TRUST)
}
