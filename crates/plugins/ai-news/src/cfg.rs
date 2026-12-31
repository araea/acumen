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

pub fn aihot_enabled(cfg: &Value) -> bool {
    if let Some(b) = cfg.get("aihot_enabled").and_then(Value::as_bool) {
        return b;
    }
    !cfg_list(cfg, "groups").is_empty() || !cfg_list(cfg, "private_users").is_empty()
}

pub fn card_enabled(cfg: &Value) -> bool {
    cfg_bool(cfg, "card_enabled", true)
}
pub fn card_max_items(cfg: &Value) -> usize {
    cfg_u64(cfg, "card_max_items", 6).clamp(1, 20) as usize
}
/// 卡片清晰度倍率：Lumen Folio 版心 480 逻辑像素，默认 2 倍 → 960px 宽 PNG。
pub fn card_scale(cfg: &Value) -> f64 {
    cfg.get("card_scale")
        .and_then(Value::as_f64)
        .or_else(|| {
            cfg.get("card_scale")
                .and_then(Value::as_u64)
                .map(|v| v as f64)
        })
        .unwrap_or(2.0)
        .clamp(1.0, 4.0)
}
/// AIHOT 共享缓存周期为 60 秒，轮询不得快于 60 秒。
pub fn poll_seconds(cfg: &Value) -> u64 {
    cfg_u64(cfg, "poll_seconds", 60).max(60)
}
pub fn effective_poll_seconds(cfg: &Value, slow: bool) -> u64 {
    let base = poll_seconds(cfg);
    if slow { (base * 2).min(3600) } else { base }
}
pub fn mode_str(cfg: &Value) -> String {
    match cfg_str(cfg, "mode", "selected")
        .to_ascii_lowercase()
        .as_str()
    {
        "all" | "全部" => "all".into(),
        _ => "selected".into(),
    }
}
pub fn quiet_start(cfg: &Value) -> String {
    cfg_str(cfg, "quiet_start", "")
}
pub fn quiet_end(cfg: &Value) -> String {
    cfg_str(cfg, "quiet_end", "")
}
pub fn summary_max_chars(cfg: &Value) -> usize {
    // 160 字可容纳常见的两句 AI 导读与一组关键数字，避免在小数点、
    // 参数量或训练规模处过早收束。显式配置仍保持原有 20–300 边界。
    cfg_u64(cfg, "summary_max_chars", 160).clamp(20, 300) as usize
}
pub fn request_timeout_ms(cfg: &Value) -> u64 {
    cfg_u64(cfg, "request_timeout_seconds", 15).clamp(1, 180) * 1000
}
pub fn limit(cfg: &Value) -> u64 {
    cfg_u64(cfg, "limit", 10).clamp(1, 100)
}
pub fn hourly_request_budget(cfg: &Value) -> u64 {
    cfg_u64(cfg, "hourly_request_budget", 120).clamp(30, 150)
}
pub fn leaderboard_max_items(cfg: &Value) -> usize {
    cfg_u64(cfg, "leaderboard_max_items", 12).clamp(1, 30) as usize
}
pub fn leaderboard_cache_minutes(cfg: &Value) -> u64 {
    cfg_u64(cfg, "leaderboard_cache_minutes", 30).clamp(0, 1440)
}
pub fn free_tokens_max_items(cfg: &Value) -> usize {
    cfg_u64(cfg, "free_tokens_max_items", 18).clamp(1, 50) as usize
}
pub fn reset_check_minutes(cfg: &Value) -> u64 {
    cfg_u64(cfg, "reset_check_minutes", 10).clamp(10, 360)
}
pub fn dedupe_days_val(cfg: &Value) -> i64 {
    cfg.get("dedupe_days")
        .and_then(Value::as_i64)
        .unwrap_or(14)
        .clamp(1, 90)
}

pub fn default_platform(cfg: &Value) -> String {
    cfg_str(cfg, "platform", "").trim().to_ascii_lowercase()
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

/// 解析目标：显式 `平台:类型:ID` 或配置默认平台；不再根据 ID 形状推断平台。
pub fn parse_smart_target(
    raw: &str,
    default_platform: &str,
    default_kind: &str,
) -> Result<Target, String> {
    Target::parse(raw, default_platform, default_kind)
}

pub fn parse_smart_value(
    value: &Value,
    default_platform: &str,
    default_kind: &str,
) -> Result<Target, String> {
    Target::from_value(value, default_platform, default_kind)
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
    let now = beijing_now();
    let now = now.hour() * 60 + now.minute();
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
