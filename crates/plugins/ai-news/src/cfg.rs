use acumen_sdk::Target;
use chrono::{Datelike, Timelike};
use serde_json::{Value, json};

pub fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    chrono::Utc::now().with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
}

pub fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
        .to_string()
}

pub fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}

pub fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

pub fn cfg_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| match v {
                    Value::String(s) => {
                        let t = s.trim();
                        if t.is_empty() {
                            None
                        } else {
                            Some(t.to_string())
                        }
                    }
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 回退顺序：优先 canonical；canonical 等于默认值且别名键存在时用别名值（兼容旧 config.toml 值不丢）。
pub fn cfg_bool_alias(cfg: &Value, canonical: &str, alias: &str, default: bool) -> bool {
    let c = cfg.get(canonical).and_then(Value::as_bool);
    let a = cfg.get(alias).and_then(Value::as_bool);
    match c {
        Some(v) if v != default || a.is_none() => v,
        _ => a.unwrap_or(default),
    }
}

pub fn cfg_u64_alias(cfg: &Value, canonical: &str, alias: &str, default: u64) -> u64 {
    let c = cfg.get(canonical).and_then(Value::as_u64);
    let a = cfg.get(alias).and_then(Value::as_u64);
    match c {
        Some(v) if v != default || a.is_none() => v,
        _ => a.unwrap_or(default),
    }
}

pub fn cfg_f64_alias(cfg: &Value, canonical: &str, alias: &str, default: f64) -> f64 {
    let c = cfg.get(canonical).and_then(Value::as_f64);
    let a = cfg.get(alias).and_then(Value::as_f64);
    match c {
        Some(v) if (v - default).abs() > 1e-9 || a.is_none() => v,
        _ => a.unwrap_or(default),
    }
}

pub fn cfg_str_alias(cfg: &Value, canonical: &str, alias: &str, default: &str) -> String {
    let c = cfg
        .get(canonical)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let a = cfg
        .get(alias)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match c {
        Some(v) if v != default || a.is_none() => v.to_string(),
        _ => a.unwrap_or(default).to_string(),
    }
}

pub fn aihot_enabled(cfg: &Value) -> bool {
    if let Some(b) = cfg.get("aihot_enabled").and_then(Value::as_bool) {
        return b;
    }
    !cfg_list(cfg, "groups").is_empty()
        || !cfg_list(cfg, "private_users").is_empty()
        || cfg_bool(cfg, "realtime", false)
}

pub fn card_enabled(cfg: &Value) -> bool {
    cfg_bool_alias(cfg, "card_enabled", "image_enabled", true)
}
pub fn card_max_items(cfg: &Value) -> usize {
    cfg_u64_alias(cfg, "card_max_items", "image_max_items", 6).clamp(1, 20) as usize
}
pub fn card_scale(cfg: &Value) -> f64 {
    cfg_f64_alias(cfg, "card_scale", "image_scale", 3.0).clamp(1.0, 3.0)
}
pub fn poll_seconds(cfg: &Value) -> u64 {
    cfg_u64_alias(cfg, "poll_seconds", "realtime_interval_seconds", 60).max(30)
}
pub fn mode_str(cfg: &Value) -> String {
    match cfg_str_alias(cfg, "mode", "realtime_mode", "selected")
        .to_ascii_lowercase()
        .as_str()
    {
        "all" | "全部" => "all".into(),
        _ => "selected".into(),
    }
}
pub fn quiet_start(cfg: &Value) -> String {
    cfg_str_alias(cfg, "quiet_start", "realtime_quiet_start", "")
}
pub fn quiet_end(cfg: &Value) -> String {
    cfg_str_alias(cfg, "quiet_end", "realtime_quiet_end", "")
}
pub fn summary_max_chars(cfg: &Value) -> usize {
    cfg_u64(cfg, "summary_max_chars", 90).clamp(20, 300) as usize
}
pub fn request_timeout_ms(cfg: &Value) -> u64 {
    cfg_u64(cfg, "request_timeout_seconds", 15).clamp(1, 180) * 1000
}

pub fn default_platform(cfg: &Value) -> String {
    let raw = cfg_str(cfg, "platform", "red").to_ascii_lowercase();
    if raw.is_empty() { "red".into() } else { raw }
}

pub fn strip_peer(raw: &str) -> String {
    let mut s = raw.trim();
    loop {
        if let Some(rest) = s.strip_prefix("private:") {
            s = rest.trim();
            continue;
        }
        if let Some(rest) = s.strip_prefix("group:") {
            s = rest.trim();
            continue;
        }
        break;
    }
    s.to_string()
}

pub fn is_wechat_id(id: &str) -> bool {
    let s = strip_peer(id);
    s.starts_with("wxid_") || s.starts_with("gh_") || s.ends_with("@chatroom")
}

fn norm_kind_word(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "group" | "群" => Some("group"),
        "user" | "private" | "私聊" => Some("private"),
        _ => None,
    }
}

/// 智能解析目标：wxid_/gh_/@chatroom 自动归微信；user:/private: 为私聊，裸数字默认群；支持 |login_id 后缀。
pub fn parse_smart_target(
    raw: &str,
    default_platform: &str,
    default_kind: &str,
) -> Result<Target, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("目标为空".into());
    }
    let (body, login_id) = match raw.rsplit_once('|') {
        Some((head, tail)) if !head.trim().is_empty() => (head.trim(), tail.trim()),
        _ => (raw, ""),
    };
    let parts: Vec<&str> = body.splitn(3, ':').collect();
    let def_plat = if default_platform.trim().is_empty() {
        "red"
    } else {
        default_platform.trim()
    };
    let (platform, kind, channel): (String, &str, String) = match parts.as_slice() {
        [p, k, ch] => {
            if let Some(nk) = norm_kind_word(k) {
                let channel = strip_peer(ch);
                let plat = if is_wechat_id(&channel) {
                    "wechat".to_string()
                } else {
                    p.trim().to_string()
                };
                (plat, nk, channel)
            } else {
                let t = Target::parse(body, def_plat, default_kind)?;
                let plat = if is_wechat_id(&t.channel_id) {
                    "wechat".to_string()
                } else {
                    t.platform
                };
                let out = Target::new(&plat, &t.kind, &t.channel_id)?;
                return Ok(if login_id.is_empty() {
                    out
                } else {
                    out.with_login(login_id)
                });
            }
        }
        [k, ch] if norm_kind_word(k).is_some() => {
            let nk = norm_kind_word(k).unwrap_or("group");
            let channel = strip_peer(ch);
            let plat = if is_wechat_id(&channel) {
                "wechat".to_string()
            } else {
                def_plat.to_string()
            };
            (plat, nk, channel)
        }
        [_ch] => {
            let channel = strip_peer(body);
            let kind: &str = if channel.starts_with("wxid_") || channel.starts_with("gh_") {
                "private"
            } else if channel.ends_with("@chatroom") {
                "group"
            } else if default_kind == "private" {
                "private"
            } else {
                "group"
            };
            let plat = if is_wechat_id(&channel) {
                "wechat".to_string()
            } else {
                def_plat.to_string()
            };
            (plat, kind, channel)
        }
        _ => return Err(format!("目标格式无效：{body}")),
    };
    let mut target = Target::new(&platform, kind, &channel)?;
    if !login_id.is_empty() {
        target = target.with_login(login_id);
    }
    Ok(target)
}

pub fn parse_smart_value(
    value: &Value,
    default_platform: &str,
    default_kind: &str,
) -> Result<Target, String> {
    if let Some(s) = value.as_str() {
        return parse_smart_target(s, default_platform, default_kind);
    }
    let Some(obj) = value.as_object() else {
        return Err("目标必须是字符串或对象".into());
    };
    let channel = obj
        .get("group_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            obj.get("user_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            obj.get("channel_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            obj.get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .ok_or_else(|| "目标缺少 channel_id".to_string())?;
    let inferred_kind = if obj
        .get("group_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        "group"
    } else if obj
        .get("user_id")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
    {
        "private"
    } else {
        default_kind
    };
    let kind = obj
        .get("kind")
        .or_else(|| obj.get("type"))
        .or_else(|| obj.get("target_type"))
        .and_then(Value::as_str)
        .and_then(norm_kind_word)
        .unwrap_or(inferred_kind);
    let mut plat = obj
        .get("platform")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_platform)
        .to_string();
    if is_wechat_id(channel) {
        plat = "wechat".into();
    }
    let bare = strip_peer(channel);
    let kind =
        if bare.ends_with("@chatroom") && obj.get("user_id").and_then(Value::as_str).is_none() {
            "group"
        } else {
            kind
        };
    let mut t = Target::new(&plat, kind, &bare)?;
    if let Some(login) = obj
        .get("login_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        t = t.with_login(login);
    }
    Ok(t)
}

/// 解析北京时间 HH:MM 或 HH:MM:SS -> (时, 分, 秒)
pub fn parse_hms(raw: &str) -> Option<(u32, u32, u32)> {
    let s = raw.trim();
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    if parts[0].is_empty() || parts[1].is_empty() || (parts.len() == 3 && parts[2].is_empty()) {
        return None;
    }
    let h: u32 = parts[0].trim().parse().ok()?;
    let m: u32 = parts[1].trim().parse().ok()?;
    let sec: u32 = if parts.len() == 3 {
        parts[2].trim().parse().ok()?
    } else {
        0
    };
    if h > 23 || m > 59 || sec > 59 {
        return None;
    }
    Some((h, m, sec))
}

pub fn hms_secs(hms: (u32, u32, u32)) -> u64 {
    (hms.0 as u64) * 3600 + (hms.1 as u64) * 60 + (hms.2 as u64)
}

pub fn brief_slot_name(hms: (u32, u32, u32)) -> String {
    if hms.2 == 0 {
        format!("brief-{:02}{:02}", hms.0, hms.1)
    } else {
        format!("brief-{:02}{:02}{:02}", hms.0, hms.1, hms.2)
    }
}

fn minute_of_day(s: &str) -> Option<u32> {
    let (h, m, _) = parse_hms(s)?;
    Some(h * 60 + m)
}

pub fn in_quiet_range(start: &str, end: &str) -> bool {
    if start.trim().is_empty() || end.trim().is_empty() {
        return false;
    }
    let (Some(s), Some(e)) = (minute_of_day(start), minute_of_day(end)) else {
        return false;
    };
    if s == e {
        return false;
    }
    let now = beijing_now().hour() * 60 + beijing_now().minute();
    if s < e {
        now >= s && now < e
    } else {
        now >= s || now < e
    }
}

pub fn iso_week_key(dt: &chrono::DateTime<chrono::FixedOffset>) -> String {
    let iso = dt.iso_week();
    format!("{:04}-W{:02}", iso.year(), iso.week())
}

pub fn period_covers_date(value: &Value, date: &str) -> bool {
    let report = value.get("report").unwrap_or(value);
    let ps = report
        .get("periodStart")
        .and_then(Value::as_str)
        .unwrap_or("");
    let pe = report
        .get("periodEnd")
        .and_then(Value::as_str)
        .unwrap_or("");
    !ps.is_empty() && !pe.is_empty() && ps <= date && date <= pe
}

pub fn normalize_category(raw: &str) -> String {
    let t = raw.trim();
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "" | "all" | "全部" => String::new(),
        "ai-models" | "模型" => "ai-models".into(),
        "ai-products" | "产品" => "ai-products".into(),
        "industry" | "行业" => "industry".into(),
        "paper" | "论文" => "paper".into(),
        "tip" | "教程" => "tip".into(),
        "opinion" | "观点" => "opinion".into(),
        _ => t.to_string(),
    }
}

pub fn parse_category_slug(word: &str) -> Option<&'static str> {
    match word.trim().to_ascii_lowercase().as_str() {
        "模型" | "ai-models" => Some("ai-models"),
        "产品" | "ai-products" => Some("ai-products"),
        "行业" | "industry" => Some("industry"),
        "论文" | "paper" => Some("paper"),
        "教程" | "tip" => Some("tip"),
        "观点" | "opinion" => Some("opinion"),
        _ => None,
    }
}

pub fn target_to_json(t: &Target) -> Value {
    json!({"platform": t.platform, "kind": t.kind, "channel_id": t.channel_id, "login_id": t.login_id})
}
