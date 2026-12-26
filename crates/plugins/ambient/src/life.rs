//! 搭话的生活节律：高峰时段姿态、世界/身体/心情快照与确定性天气。
use chrono::{Datelike, FixedOffset, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct WorldState {
    pub energy: f64,
    pub mood: f64,
    pub last_tick: i64,
    pub day: String,
    pub weather: String,
    pub temp_c: i32,
    pub spoke_today: u32,
    pub initialized: bool,
}

pub fn now() -> chrono::DateTime<FixedOffset> {
    if let Ok(raw) =
        std::env::var("ACUMEN_AMBIENT_NOW").or_else(|_| std::env::var("ACUMEN2_AMBIENT_NOW"))
    {
        if let Ok(ts) = raw.trim().parse::<i64>() {
            if let Some(dt) = chrono::DateTime::from_timestamp(ts, 0) {
                return dt.with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap());
            }
        }
    }
    chrono::Utc::now().with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
}

pub fn billed_by_peak(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.starts_with("deepseek/") || m.starts_with("deepseek:")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stance {
    Awake,
    Swapped,
    Dozing,
    Asleep,
}

fn parse_clock(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let h: u32 = h.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if h > 24 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

fn parse_window(raw: &str) -> Option<(u32, u32)> {
    let (a, b) = raw.trim().split_once('-')?;
    Some((parse_clock(a)?, parse_clock(b)?))
}

fn date_in(entry: &str, date: chrono::NaiveDate) -> bool {
    let fmt = |s: &str| chrono::NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok();
    if let Some((a, b)) = entry.split_once("..") {
        if let (Some(a), Some(b)) = (fmt(a), fmt(b)) {
            date >= a && date <= b
        } else {
            false
        }
    } else {
        fmt(entry).map(|d| d == date).unwrap_or(false)
    }
}

pub fn is_peak(peak: &Value, now: chrono::DateTime<FixedOffset>) -> bool {
    let Some(obj) = peak.as_object() else {
        return false;
    };
    let mode = obj
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("normal")
        .to_ascii_lowercase();
    if mode == "normal" || mode.is_empty() {
        return false;
    }
    let weekdays: Vec<u32> = obj
        .get("weekdays")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_u64)
                .map(|n| n as u32)
                .collect()
        })
        .unwrap_or_else(|| vec![1, 2, 3, 4, 5]);
    if !weekdays.is_empty() && !weekdays.contains(&now.weekday().number_from_monday()) {
        return false;
    }
    if let Some(holidays) = obj.get("holidays").and_then(Value::as_array) {
        if holidays
            .iter()
            .filter_map(Value::as_str)
            .any(|h| date_in(h, now.date_naive()))
        {
            return false;
        }
    }
    let windows: Vec<String> = obj
        .get("windows")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_else(|| vec!["09:00-12:00".into(), "14:00-18:00".into()]);
    if windows.is_empty() {
        return false;
    }
    let minute = now.hour() * 60 + now.minute();
    windows
        .iter()
        .filter_map(|w| parse_window(w))
        .any(|(start, end)| {
            if start <= end {
                minute >= start && minute < end
            } else {
                minute >= start || minute < end
            }
        })
}

pub fn stance(peak: &Value, now: chrono::DateTime<FixedOffset>) -> Stance {
    if !is_peak(peak, now) {
        return Stance::Awake;
    }
    let mode = peak
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("normal")
        .to_ascii_lowercase();
    let model = peak
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    match mode.as_str() {
        "swap" if !model.is_empty() => Stance::Swapped,
        "sleep" => Stance::Dozing,
        "pause" => Stance::Asleep,
        _ => Stance::Awake,
    }
}

pub fn swap_gate_model(gate_model: &str, peak: &Value, stance: Stance) -> String {
    if stance == Stance::Swapped && billed_by_peak(gate_model) {
        let model = peak
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !model.is_empty() {
            return model.to_string();
        }
    }
    gate_model.to_string()
}

pub fn swap_reply_model(reply_model: &str, peak: &Value, stance: Stance) -> String {
    if stance == Stance::Swapped
        && billed_by_peak(reply_model)
        && peak
            .get("swap_reply")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    {
        let model = peak
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !model.is_empty() {
            return model.to_string();
        }
    }
    reply_model.to_string()
}

pub fn doze_config(peak: &Value) -> (u64, usize) {
    let gate = peak
        .get("doze_gate_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let gate = if gate > 0 { gate.max(30) } else { 0 };
    let limit = peak
        .get("doze_reply_limit")
        .and_then(Value::as_u64)
        .unwrap_or(2) as usize;
    (gate, limit)
}

fn stable_hash(text: &str) -> u64 {
    let mut hash: u64 = 1469598103934665603;
    for b in text.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(1099511628211);
    }
    hash
}

pub fn world_tick(state: &mut WorldState, world: &Value, now: chrono::DateTime<FixedOffset>) {
    let today = now.format("%Y-%m-%d").to_string();
    if !state.initialized {
        state.energy = 72.0;
        state.mood = 62.0;
        state.last_tick = now.timestamp();
        state.day = today.clone();
        state.initialized = true;
    }
    let elapsed_h = ((now.timestamp() - state.last_tick).max(0) as f64 / 3600.0).min(72.0);
    if elapsed_h > 0.0 {
        let hour = now.hour();
        let rate = if (0..7).contains(&hour) {
            3.5
        } else if (7..12).contains(&hour) {
            -2.0
        } else if (12..14).contains(&hour) {
            2.0
        } else if (14..18).contains(&hour) {
            -2.5
        } else if (18..23).contains(&hour) {
            1.0
        } else {
            -1.5
        };
        state.energy = (state.energy + rate * elapsed_h).clamp(5.0, 100.0);
        let mood_rate = if state.energy < 25.0 {
            -1.5
        } else {
            0.4 * ((62.0 - state.mood) / 25.0)
        };
        state.mood = (state.mood + mood_rate * elapsed_h.min(6.0)).clamp(0.0, 100.0);
        state.last_tick = now.timestamp();
    }
    if state.day != today {
        state.day = today.clone();
        state.spoke_today = 0;
    }
    // 每天一张确定性天气表：只依赖城市、经纬度与日期，重启/多进程一致，不请求外部服务。
    let city = world.get("city").and_then(Value::as_str).unwrap_or("");
    let seed = stable_hash(&format!("{city}|{today}"));
    let weathers = ["晴", "多云", "阴", "小雨"];
    state.weather = weathers[(seed % weathers.len() as u64) as usize].to_string();
    let lat = world
        .get("latitude")
        .and_then(Value::as_f64)
        .unwrap_or(30.0);
    let month = now.month() as i32;
    let seasonal = 18.0 - ((month - 7).abs() as f64) * 2.2 + (30.0 - lat) * 0.4;
    let jitter = ((seed >> 8) % 9) as i32 - 4;
    state.temp_c = (seasonal.round() as i32 + jitter).clamp(-15, 40);
}

fn period_label(hour: u32) -> &'static str {
    match hour {
        0..=5 => "深夜",
        6..=8 => "清晨",
        9..=11 => "上午",
        12..=13 => "午后",
        14..=17 => "下午",
        18..=21 => "晚上",
        _ => "夜里",
    }
}

fn mood_label(mood: f64) -> &'static str {
    if mood >= 80.0 {
        "很好"
    } else if mood >= 65.0 {
        "不错"
    } else if mood >= 45.0 {
        "平静"
    } else if mood >= 28.0 {
        "有点低落"
    } else {
        "很低落"
    }
}

pub fn world_prompt(
    world: &Value,
    state: &WorldState,
    now: chrono::DateTime<FixedOffset>,
) -> String {
    let weekday =
        ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
            [(now.weekday().number_from_monday() as usize)
                .saturating_sub(1)
                .min(6)];
    let city = world.get("city").and_then(Value::as_str).unwrap_or("");
    let age = world.get("age").and_then(Value::as_u64);
    let job = world
        .get("job")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let background = world
        .get("background")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let height = world.get("height_cm").and_then(Value::as_f64);
    let weight = world.get("weight_kg").and_then(Value::as_f64);
    let salary = world.get("salary").and_then(Value::as_u64);
    let rent = world.get("rent").and_then(Value::as_u64);
    let mut out = String::from(
        "## 此刻的状态（自然融入，不要逐条复述）
",
    );
    out.push_str(&format!(
        "- 时间：{} {:02}:{:02}（{}）
",
        weekday,
        now.hour(),
        now.minute(),
        period_label(now.hour())
    ));
    let mut who = Vec::new();
    if !city.is_empty() {
        who.push(format!("在{city}"));
    }
    if let Some(age) = age {
        who.push(format!("{age} 岁"));
    }
    if !job.is_empty() {
        who.push(format!("{}", job));
    }
    if let Some(h) = height {
        who.push(format!("身高 {:.0}cm", h));
    }
    if let Some(w) = weight {
        who.push(format!("体重 {:.0}kg", w));
    }
    if let (Some(s), Some(r)) = (salary, rent) {
        who.push(format!("月薪 {s} 房租 {r}"));
    }
    if !who.is_empty() {
        out.push_str(&format!(
            "- 档案：{}
",
            who.join("，")
        ));
    }
    if !background.is_empty() {
        out.push_str(&format!(
            "- 背景：{}
",
            background
        ));
    }
    out.push_str(&format!(
        "- 精力 {:.0}/100，心情 {}/100（{}）；{} {}°C
",
        state.energy,
        state.mood.round(),
        mood_label(state.mood),
        state.weather,
        state.temp_c
    ));
    if state.energy < 25.0 {
        out.push_str(
            "- 现在有点累了，说话会更短、更想敷衍或去休息。
",
        );
    } else if state.energy > 80.0 {
        out.push_str(
            "- 现在精神很好，愿意多聊两句。
",
        );
    }
    if state.mood < 35.0 {
        out.push_str(
            "- 心情偏低落，话少一点，不要强行活泼。
",
        );
    } else if state.mood > 78.0 {
        out.push_str(
            "- 心情不错，语气自然轻松。
",
        );
    }
    out
}

pub fn touch_mood(state: &mut WorldState, delta: f64) {
    state.mood = (state.mood + delta).clamp(0.0, 100.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(y: i32, m: u32, d: u32, h: u32, min: u32) -> chrono::DateTime<FixedOffset> {
        chrono::NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
            .and_local_timezone(FixedOffset::east_opt(8 * 3600).unwrap())
            .unwrap()
    }

    #[test]
    fn peak_windows_and_holidays() {
        let peak = serde_json::json!({"mode":"swap","model":"cheap/x","windows":["09:00-12:00","14:00-18:00"],"weekdays":[1,2,3,4,5],"holidays":["2026-10-01..2026-10-07"]});
        assert!(is_peak(&peak, dt(2026, 9, 30, 10, 0)));
        assert!(!is_peak(&peak, dt(2026, 9, 30, 12, 0)));
        assert!(
            !is_peak(&peak, dt(2026, 10, 2, 10, 0)),
            "holiday must be off-peak"
        );
        assert!(
            !is_peak(&peak, dt(2026, 10, 3, 10, 0)),
            "weekend must be off-peak"
        );
        assert!(is_peak(&peak, dt(2026, 9, 28, 17, 59)));
        assert!(!is_peak(&peak, dt(2026, 9, 28, 18, 0)));
    }

    #[test]
    fn swap_only_rewrites_deepseek_models() {
        let peak = serde_json::json!({"mode":"swap","model":"cheap/x","swap_reply":true});
        assert_eq!(
            swap_gate_model("deepseek/deepseek-flash", &peak, Stance::Swapped),
            "cheap/x"
        );
        assert_eq!(
            swap_gate_model("apilio/gemini", &peak, Stance::Swapped),
            "apilio/gemini"
        );
        assert_eq!(
            swap_reply_model("deepseek/deepseek-flash", &peak, Stance::Swapped),
            "cheap/x"
        );
        let no_reply = serde_json::json!({"mode":"swap","model":"cheap/x","swap_reply":false});
        assert_eq!(
            swap_reply_model("deepseek/deepseek-flash", &no_reply, Stance::Swapped),
            "deepseek/deepseek-flash"
        );
    }

    #[test]
    fn world_is_deterministic_and_bounded() {
        let world = serde_json::json!({"city":"宁波","age":26,"job":"上班","salary":8500,"rent":1800,"latitude":29.87,"longitude":121.54});
        let now = dt(2026, 12, 23, 21, 30);
        let mut a = WorldState::default();
        world_tick(&mut a, &world, now);
        let mut b = WorldState::default();
        world_tick(&mut b, &world, now);
        assert_eq!(a.weather, b.weather);
        assert_eq!(a.temp_c, b.temp_c);
        assert!(a.energy >= 5.0 && a.energy <= 100.0 && a.mood >= 0.0 && a.mood <= 100.0);
        let prompt = world_prompt(&world, &a, now);
        assert!(prompt.contains("宁波") && prompt.contains("21:30") && prompt.contains("精力"));
    }
}
