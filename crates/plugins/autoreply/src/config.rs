use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Limits {
    pub contains_max_chars: u32,
    pub cooldown_seconds: u64,
    pub user_cooldown_seconds: u64,
    pub per_minute: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            contains_max_chars: 40,
            cooldown_seconds: 30,
            user_cooldown_seconds: 120,
            per_minute: 6,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub enabled: bool,
    pub quote: bool,
    pub owner_triggers: bool,
    pub menu: bool,
    pub managers: String,
    pub admins: Vec<String>,
    pub ignore_users: Vec<String>,
    pub limits: Limits,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            quote: true,
            owner_triggers: true,
            menu: true,
            managers: "staff".into(),
            admins: Vec::new(),
            ignore_users: Vec::new(),
            limits: Limits::default(),
        }
    }
}

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn u64_of(value: Option<&Value>, default: u64) -> u64 {
    value.and_then(Value::as_u64).unwrap_or(default)
}

impl Config {
    #[allow(clippy::field_reassign_with_default)]
    pub fn from_value(v: &Value) -> Self {
        let mut cfg = Config::default();
        cfg.enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        cfg.quote = v.get("quote").and_then(Value::as_bool).unwrap_or(true);
        cfg.owner_triggers = v
            .get("owner_triggers")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        cfg.menu = v.get("menu").and_then(Value::as_bool).unwrap_or(true);
        cfg.managers = v
            .get("managers")
            .and_then(Value::as_str)
            .unwrap_or("staff")
            .to_string();
        cfg.admins = strings(v.get("admins"));
        cfg.ignore_users = strings(v.get("ignore_users"));
        if let Some(limits) = v.get("limits").filter(|x| x.is_object()) {
            cfg.limits.contains_max_chars = u64_of(limits.get("contains_max_chars"), 40) as u32;
            cfg.limits.cooldown_seconds = u64_of(limits.get("cooldown_seconds"), 30);
            cfg.limits.user_cooldown_seconds = u64_of(limits.get("user_cooldown_seconds"), 120);
            cfg.limits.per_minute = u64_of(limits.get("per_minute"), 6) as u32;
        } else {
            cfg.limits.contains_max_chars = u64_of(v.get("contains_max_chars"), 40) as u32;
            cfg.limits.cooldown_seconds = u64_of(v.get("cooldown_seconds"), 30);
            cfg.limits.user_cooldown_seconds = u64_of(v.get("user_cooldown_seconds"), 120);
            cfg.limits.per_minute = u64_of(v.get("per_minute"), 6) as u32;
        }
        cfg
    }
}
