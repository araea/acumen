use crate::manifest::ConfigField;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FieldError {
    pub key: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ConfigReport {
    pub ok: bool,
    pub errors: Vec<FieldError>,
    pub warnings: Vec<String>,
    pub config: Value,
    pub redacted: Value,
    pub changed_fields: Vec<String>,
    pub missing_required: Vec<String>,
}

pub fn schema_defaults(fields: &[ConfigField]) -> Value {
    let mut map = Map::new();
    for f in fields {
        if !f.default.is_null() {
            map.insert(f.key.clone(), f.default.clone());
        } else if f.kind == "bool" {
            map.insert(f.key.clone(), Value::Bool(false));
        }
    }
    Value::Object(map)
}

pub fn secret_like_key(key: &str) -> bool {
    let k = key.trim().to_ascii_lowercase();
    if matches!(
        k.as_str(),
        "api_key"
            | "apikey"
            | "key"
            | "token"
            | "password"
            | "passwd"
            | "secret"
            | "cookie"
            | "authorization"
            | "access_token"
            | "refresh_token"
            | "private_key"
            | "app_secret"
            | "client_secret"
            | "x-api-key"
    ) {
        return true;
    }
    k.ends_with("_api_key")
        || k.ends_with("-api-key")
        || k.ends_with("_secret")
        || k.ends_with("-secret")
        || k.ends_with("_token")
        || k.ends_with("-token")
        || k.ends_with("_password")
        || k.ends_with("-password")
        || k.ends_with("_cookie")
        || (k.ends_with("_key")
            && !matches!(
                k.as_str(),
                "sort_key" | "map_key" | "primary_key" | "backup_key"
            ))
}

fn redact_deep(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, slot) in map.iter_mut() {
                if secret_like_key(key) {
                    let present = match slot {
                        Value::String(s) => !s.is_empty(),
                        Value::Null => false,
                        _ => true,
                    };
                    *slot = Value::String(if present {
                        "********".into()
                    } else {
                        String::new()
                    });
                } else {
                    redact_deep(slot);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_deep(item);
            }
        }
        _ => {}
    }
}

pub fn redact_value(fields: &[ConfigField], config: &Value) -> Value {
    let mut out = config.clone();
    if let Some(obj) = out.as_object_mut() {
        for f in fields.iter().filter(|f| f.is_secret()) {
            if let Some(slot) = obj.get_mut(&f.key) {
                let present = match slot {
                    Value::String(s) => !s.is_empty(),
                    Value::Null => false,
                    _ => true,
                };
                *slot = Value::String(if present {
                    "********".into()
                } else {
                    String::new()
                });
            }
        }
    }
    redact_deep(&mut out);
    out
}

pub fn validate_config(fields: &[ConfigField], input: &Value) -> ConfigReport {
    let mut report = ConfigReport {
        ok: true,
        ..Default::default()
    };
    let mut config = if input.is_object() {
        input.clone()
    } else {
        Value::Object(Map::new())
    };
    for f in fields {
        let obj = config.as_object_mut().expect("object");
        if f.is_secret() && obj.get(&f.key).and_then(Value::as_str) == Some("********") {
            report
                .warnings
                .push(format!("field {} still holds redacted placeholder", f.key));
        }
        if !obj.contains_key(&f.key) {
            if !f.default.is_null() {
                obj.insert(f.key.clone(), f.default.clone());
            } else if f.required {
                report.missing_required.push(f.key.clone());
                report.errors.push(FieldError {
                    key: f.key.clone(),
                    message: "required field missing".into(),
                });
                report.ok = false;
                continue;
            } else {
                continue;
            }
        }
        let value = obj.get(&f.key).cloned().unwrap_or(Value::Null);
        let invalid = match f.kind.as_str() {
            "bool" => !value.is_boolean(),
            "int" => !value.is_i64() && !value.is_u64(),
            "float" => !value.is_number(),
            "string" | "secret" | "text" => !value.is_string(),
            "enum" => match value.as_str() {
                Some(s) => !f.choices.is_empty() && !f.choices.iter().any(|c| c == s),
                None => true,
            },
            "list" => !value.is_array(),
            "table" => !value.is_object(),
            _ => false,
        };
        if invalid {
            report.errors.push(FieldError {
                key: f.key.clone(),
                message: format!("expected {}", f.kind),
            });
            report.ok = false;
            continue;
        }
        if let Some(n) = value.as_f64() {
            if let Some(min) = f.min {
                if n < min {
                    report.errors.push(FieldError {
                        key: f.key.clone(),
                        message: format!("must be >= {min}"),
                    });
                    report.ok = false;
                }
            }
            if let Some(max) = f.max {
                if n > max {
                    report.errors.push(FieldError {
                        key: f.key.clone(),
                        message: format!("must be <= {max}"),
                    });
                    report.ok = false;
                }
            }
        }
        if !f.default.is_null() && value != f.default {
            report.changed_fields.push(f.key.clone());
        }
    }
    report.redacted = redact_value(fields, &config);
    report.config = config;
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fields() -> Vec<ConfigField> {
        vec![
            ConfigField {
                key: "enabled".into(),
                kind: "bool".into(),
                default: json!(true),
                ..Default::default()
            },
            ConfigField {
                key: "token".into(),
                kind: "secret".into(),
                default: json!(""),
                ..Default::default()
            },
            ConfigField {
                key: "min_times".into(),
                kind: "int".into(),
                min: Some(2.0),
                max: Some(10.0),
                default: json!(2),
                ..Default::default()
            },
        ]
    }

    #[test]
    fn nested_secrets_are_redacted_but_structure_is_kept() {
        let fields = vec![
            ConfigField {
                key: "providers".into(),
                kind: "table".into(),
                default: json!({}),
                ..Default::default()
            },
            ConfigField {
                key: "cookie".into(),
                kind: "secret".into(),
                default: json!(""),
                ..Default::default()
            },
        ];
        let input = json!({
            "cookie": "abc",
            "providers": {
                "deepseek": { "api_base": "https://api.example/v1", "api_key": "sk-live", "max_tokens": 4096 },
                "openai": { "api_key": "", "headers": { "Authorization": "Bearer xyz" } }
            },
            "items": [{ "token": "t1", "name": "ok" }]
        });
        let red = redact_value(&fields, &input);
        assert_eq!(red["cookie"], "********");
        assert_eq!(
            red["providers"]["deepseek"]["api_base"],
            "https://api.example/v1"
        );
        assert_eq!(red["providers"]["deepseek"]["api_key"], "********");
        assert_eq!(red["providers"]["deepseek"]["max_tokens"], 4096);
        assert_eq!(red["providers"]["openai"]["api_key"], "");
        assert_eq!(
            red["providers"]["openai"]["headers"]["Authorization"],
            "********"
        );
        assert_eq!(red["items"][0]["token"], "********");
        assert_eq!(red["items"][0]["name"], "ok");
    }

    #[test]
    fn validates_redacts_and_preserves_unknown_keys() {
        let report = validate_config(
            &fields(),
            &json!({"enabled": true, "token": "abc", "custom": 9}),
        );
        assert!(report.ok);
        assert_eq!(report.redacted["token"], "********");
        assert_eq!(report.config["custom"], 9);
        assert_eq!(report.config["min_times"], 2);
        let bad = validate_config(&fields(), &json!({"min_times": 1}));
        assert!(!bad.ok);
        assert_eq!(bad.errors[0].key, "min_times");
    }
}
