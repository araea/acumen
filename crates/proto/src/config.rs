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
    validate_config_mode(fields, input, false)
}

/// 运行时容错校验：单个字段类型不符、枚举失效或数值越界时回退默认值 / 夹取到边界并记 warning，
/// 不让一个外观参数漂移把整个插件判为不可用；仅缺少必需字段且无默认值时才判失败。
pub fn normalize_config(fields: &[ConfigField], input: &Value) -> ConfigReport {
    validate_config_mode(fields, input, true)
}

fn validate_config_mode(fields: &[ConfigField], input: &Value, lenient: bool) -> ConfigReport {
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
        let mut value = obj.get(&f.key).cloned().unwrap_or(Value::Null);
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
            if lenient && !f.default.is_null() {
                report.warnings.push(format!(
                    "{}: invalid {} value, reset to default",
                    f.key, f.kind
                ));
                value = f.default.clone();
                obj.insert(f.key.clone(), value.clone());
            } else {
                report.errors.push(FieldError {
                    key: f.key.clone(),
                    message: format!("expected {}", f.kind),
                });
                report.ok = false;
                continue;
            }
        }
        if let Some(n) = value.as_f64() {
            let below = f.min.is_some_and(|min| n < min);
            let above = f.max.is_some_and(|max| n > max);
            if below || above {
                if lenient {
                    let lo = f.min.unwrap_or(f64::NEG_INFINITY);
                    let hi = f.max.unwrap_or(f64::INFINITY);
                    let clamped = n.clamp(lo, hi);
                    let replacement = if f.kind == "int" {
                        Value::from(clamped.round() as i64)
                    } else {
                        serde_json::Number::from_f64(clamped)
                            .map(Value::Number)
                            .unwrap_or(Value::Null)
                    };
                    if replacement.is_null() {
                        report.errors.push(FieldError {
                            key: f.key.clone(),
                            message: format!("invalid {} value", f.kind),
                        });
                        report.ok = false;
                    } else {
                        report.warnings.push(format!(
                            "{}: {} out of range [{}, {}], clamped to {}",
                            f.key,
                            n,
                            f.min.map(|v| v.to_string()).unwrap_or_default(),
                            f.max.map(|v| v.to_string()).unwrap_or_default(),
                            clamped
                        ));
                        value = replacement.clone();
                        obj.insert(f.key.clone(), replacement);
                    }
                } else {
                    if let Some(min) = f.min
                        && n < min
                    {
                        report.errors.push(FieldError {
                            key: f.key.clone(),
                            message: format!("must be >= {min}"),
                        });
                        report.ok = false;
                    }
                    if let Some(max) = f.max
                        && n > max
                    {
                        report.errors.push(FieldError {
                            key: f.key.clone(),
                            message: format!("must be <= {max}"),
                        });
                        report.ok = false;
                    }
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

    #[test]
    fn normalize_clamps_numeric_and_resets_invalid_enum_instead_of_disabling() {
        let mut fields = fields();
        fields.push(ConfigField {
            key: "width".into(),
            kind: "int".into(),
            min: Some(420.0),
            max: Some(960.0),
            default: json!(480),
            ..Default::default()
        });
        fields.push(ConfigField {
            key: "style".into(),
            kind: "enum".into(),
            choices: vec!["a".into(), "b".into()],
            default: json!("a"),
            ..Default::default()
        });
        let report = normalize_config(
            &fields,
            &json!({"min_times": 99, "width": 100, "style": "legacy"}),
        );
        assert!(report.ok, "{:?}", report.errors);
        assert_eq!(report.config["min_times"], 10);
        assert_eq!(report.config["width"], 420);
        assert_eq!(report.config["style"], "a");
        assert_eq!(report.warnings.len(), 3, "{:?}", report.warnings);
        let high = normalize_config(&fields, &json!({"width": 5000}));
        assert!(high.ok);
        assert_eq!(high.config["width"], 960);
        // 严格模式仍拒绝越界值（用于控制台输入校验与 CLI 检查）
        assert!(!validate_config(&fields, &json!({"width": 100})).ok);
    }

    #[test]
    fn normalize_still_fails_on_missing_required_without_default() {
        let fields = vec![ConfigField {
            key: "token".into(),
            kind: "secret".into(),
            required: true,
            ..Default::default()
        }];
        let report = normalize_config(&fields, &json!({}));
        assert!(!report.ok);
        assert_eq!(report.missing_required, vec!["token".to_string()]);
    }
}
