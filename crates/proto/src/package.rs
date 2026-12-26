use crate::frame::MAX_FRAME_BYTES;
use crate::manifest::{Manifest, PACKAGE_MAGIC};
use crate::manifest_types::PackageHeader;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn canonical_json(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    let key = serde_json::to_string(k).unwrap_or_default();
                    format!("{}:{}", key, canonical_json(&map[k]))
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn package_signing_payload(manifest: &Manifest) -> Vec<u8> {
    // 包签名 v1 覆盖 2.0 清单结构：订阅的 observe 与 2.1 新增路由条件字段不参与 v1 规范化载荷，
    // 这样 2.0.1 旧宿主按旧结构重算时仍能验签并升级；文件摘要、权限、入口等执行相关字段均已签名。
    let mut value = serde_json::to_value(manifest).unwrap_or(Value::Null);
    if let Some(subs) = value
        .get_mut("subscriptions")
        .and_then(|v| v.as_array_mut())
    {
        for sub in subs {
            let Some(obj) = sub.as_object_mut() else {
                continue;
            };
            obj.remove("observe");
            if let Some(filter) = obj.get_mut("filter").and_then(|v| v.as_object_mut()) {
                for key in [
                    "command_only",
                    "reply_only",
                    "mentions_self",
                    "media_any",
                    "keywords_any",
                    "exclude_keywords",
                    "platforms",
                    "logins",
                    "config_groups_key",
                ] {
                    filter.remove(key);
                }
            }
        }
    }
    // 冻结签名域分隔前缀 acumen2-package-v1：修改会使全部存量包验签失败，不是品牌文案。
    format!("acumen2-package-v1\n{}", canonical_json(&value)).into_bytes()
}

pub fn encode_header(header: &PackageHeader) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec(header).map_err(|e| e.to_string())?;
    if json.len() > MAX_FRAME_BYTES {
        return Err("package header too large".into());
    }
    let mut out = Vec::with_capacity(12 + json.len());
    out.extend_from_slice(PACKAGE_MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_be_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

pub fn parse_header(bytes: &[u8]) -> Result<(PackageHeader, usize), String> {
    if bytes.len() < 12 || &bytes[..8] != PACKAGE_MAGIC {
        return Err("not an Acumen package (bad magic)".into());
    }
    let len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if len == 0 || len > MAX_FRAME_BYTES || bytes.len() < 12 + len {
        return Err("package header length invalid or truncated".into());
    }
    let header: PackageHeader = serde_json::from_slice(&bytes[12..12 + len])
        .map_err(|e| format!("package header is not valid json: {e}"))?;
    Ok((header, 12 + len))
}
