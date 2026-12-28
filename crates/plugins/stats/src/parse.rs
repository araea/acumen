//! 统计指令解析：承接 V1 严格句式与全部别名，并补上 V3 命令与自然语言扩展。

use chrono::{Datelike, Duration, FixedOffset, NaiveDate};
use serde_json::Value;

pub const DEFAULT_DAYS: i64 = 7;

pub fn beijing_offset() -> FixedOffset {
    FixedOffset::east_opt(8 * 3600).unwrap()
}

pub fn beijing_date(ts: i64) -> chrono::DateTime<FixedOffset> {
    chrono::DateTime::from_timestamp(ts, 0)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).unwrap())
        .with_timezone(&beijing_offset())
}

pub fn bj_midnight_ts(date: NaiveDate) -> i64 {
    date.and_hms_opt(0, 0, 0)
        .and_then(|dt| dt.and_local_timezone(beijing_offset()).single())
        .map(|d| d.timestamp())
        .unwrap_or(0)
}

pub fn today_start_ts(now: i64) -> i64 {
    bj_midnight_ts(beijing_date(now).date_naive())
}

pub fn yesterday_window(now: i64) -> (i64, i64, String) {
    let today = beijing_date(now).date_naive();
    let end = bj_midnight_ts(today);
    let yesterday = today.pred_opt().unwrap_or(today);
    (end - 86400, end, yesterday.format("%Y-%m-%d").to_string())
}

pub fn parse_hhmm(raw: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = raw.trim().split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let h: u32 = parts[0].trim().parse().ok()?;
    let m: u32 = parts[1].trim().parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
}

pub fn fullwidth_digits(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\u{FF10}'..='\u{FF19}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            other => other,
        })
        .collect()
}

pub fn parse_tail_count(text: &str) -> (&str, Option<usize>) {
    let trimmed = text.trim();
    if let Some((head, tail)) = trimmed.rsplit_once(char::is_whitespace) {
        let digits = fullwidth_digits(tail.trim());
        if !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
            && let Ok(n) = digits.parse::<usize>()
            && n > 0
        {
            return (head.trim(), Some(n));
        }
    }
    (trimmed, None)
}

pub fn parse_command_args(args: &str, _cfg: &Value, max_limit: usize, default_top: usize) -> (i64, usize) {
    let norm = fullwidth_digits(args);
    let mut tokens = norm.split_whitespace();
    let days = tokens
        .next()
        .and_then(|s| s.parse::<i64>().ok())
        .filter(|d| *d > 0)
        .unwrap_or(DEFAULT_DAYS)
        .clamp(1, 3650);
    let count = tokens
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .map(|n| n.min(max_limit).clamp(1, 100))
        .unwrap_or(default_top);
    (days, count)
}

#[derive(Debug, Clone)]
pub struct NaturalReq {
    /// group / all / user
    pub scope: &'static str,
    pub scope_label: &'static str,
    pub mine: bool,
    pub time_label: String,
    pub since: i64,
    pub before: i64,
    pub metric: &'static str,
    pub metric_label: &'static str,
    /// rank / trend
    pub chart: &'static str,
    pub count: Option<usize>,
    /// 本群我的…排行榜 → 单行位次卡（V1 口径）
    pub mine_rank_card: bool,
    /// 引导式拒绝（例如禁言时长走势）
    pub refusal: Option<String>,
}

const TIME_WORDS: &[(&str, &str)] = &[
    ("近30天", "近30天"), ("近三十日", "近30天"), ("近三十天", "近30天"), ("近30日", "近30天"),
    ("近7天", "近7天"), ("近七日", "近7天"), ("近七天", "近7天"), ("近7日", "近7天"),
    ("今日", "今日"), ("今天", "今日"), ("昨日", "昨日"), ("昨天", "昨日"),
    ("本周", "本周"), ("上周", "上周"), ("本月", "本月"), ("上月", "上月"),
    ("今年", "今年"), ("去年", "去年"), ("总", "总"),
];

fn canonical_time(raw: &str) -> Option<(String, String)> {
    if let Some(rest) = raw.strip_prefix("近") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit() || ('\u{FF10}'..='\u{FF19}').contains(c)).collect();
        let after = &rest[digits.len()..];
        if !digits.is_empty() && (after.starts_with('天') || after.starts_with('日')) {
            let n = fullwidth_digits(&digits);
            if let Ok(days) = n.parse::<i64>()
                && (1..=3650).contains(&days)
            {
                let matched = format!("近{digits}{}", after.chars().next().unwrap_or('天'));
                return Some((matched, format!("近{days}天")));
            }
        }
    }
    for (alias, canon) in TIME_WORDS {
        if raw.starts_with(alias) {
            return Some(((*alias).to_string(), (*canon).to_string()));
        }
    }
    None
}

pub fn time_window(canonical: &str, now: i64) -> (i64, i64) {
    let dt = beijing_date(now);
    let today = dt.date_naive();
    let today_start = bj_midnight_ts(today);
    let this_monday = today - Duration::days(dt.weekday().num_days_from_monday() as i64);
    match canonical {
        "今日" => (today_start, now + 1),
        "昨日" => (today_start - 86400, today_start),
        "本周" => (bj_midnight_ts(this_monday), now + 1),
        "上周" => (bj_midnight_ts(this_monday - Duration::days(7)), bj_midnight_ts(this_monday)),
        "近7天" => (today_start - 6 * 86400, now + 1),
        "近30天" => (today_start - 29 * 86400, now + 1),
        "本月" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), dt.month(), 1).unwrap_or(today);
            (bj_midnight_ts(first), now + 1)
        }
        "上月" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), dt.month(), 1).unwrap_or(today);
            let prev_last = first.pred_opt().unwrap_or(first);
            let prev_first = NaiveDate::from_ymd_opt(prev_last.year(), prev_last.month(), 1)
                .unwrap_or(prev_last);
            (bj_midnight_ts(prev_first), bj_midnight_ts(first))
        }
        "今年" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), 1, 1).unwrap_or(today);
            (bj_midnight_ts(first), now + 1)
        }
        "去年" => {
            let first = NaiveDate::from_ymd_opt(dt.year(), 1, 1).unwrap_or(today);
            let prev = NaiveDate::from_ymd_opt(dt.year() - 1, 1, 1).unwrap_or(first);
            (bj_midnight_ts(prev), bj_midnight_ts(first))
        }
        _ => {
            // 近N天自然日窗口
            if let Some(n) = canonical.strip_prefix("近").and_then(|s| s.strip_suffix("天"))
                && let Ok(days) = n.parse::<i64>()
            {
                return (today_start - (days - 1).max(0) * 86400, now + 1);
            }
            (0, now + 1)
        }
    }
}

/// 指标全集：V1 的 8 类禁言口径 + 4 类互动 + 6 类消息指标，并补齐禁言次数榜。
pub fn metric_of(raw: &str) -> Option<(&'static str, &'static str)> {
    let m = raw.trim();
    let ban_part = m.strip_prefix("管理员").or_else(|| m.strip_prefix("群管理员"));
    if let Some(rest) = ban_part
        && rest.contains("禁言")
    {
        return match rest {
            "禁言" | "禁言次数" | "禁言排行榜" => Some(("ban_operator_times", "管理员禁言次数")),
            "禁言时长" | "累计禁言时长" | "禁言总时长" => Some(("ban_operator_secs", "管理员累计禁言时长")),
            "单次最长禁言" | "最长禁言" => Some(("ban_operator_longest", "管理员单次最长禁言")),
            "灰条禁言时长" | "标称禁言时长" => Some(("ban_operator_declared", "管理员标称禁言时长")),
            _ => None,
        };
    }
    if m.contains("禁言") {
        return match m {
            "禁言" | "禁言次数" => Some(("ban_member_times", "禁言次数")),
            "禁言时长" | "累计禁言时长" | "禁言总时长" => Some(("ban_member_secs", "累计禁言时长")),
            "单次最长禁言" | "最长禁言" => Some(("ban_member_longest", "单次最长禁言")),
            "灰条禁言时长" | "标称禁言时长" => Some(("ban_member_declared", "标称禁言时长")),
            _ => None,
        };
    }
    Some(match m {
        "发言" | "发言数" | "消息" | "消息量" | "消息数" => ("count", "发言"),
        "发言字数" | "字数" | "文本字数" => ("chars", "发言字数"),
        "文本消息" | "纯文本" | "文本" => ("text", "文本消息"),
        "表情包" | "表情" => ("emoji", "表情包"),
        "图片" => ("image", "图片"),
        "语音" => ("voice", "语音"),
        "视频" => ("video", "视频"),
        "消息类型" => ("types", "消息类型"),
        "被艾特" | "被提及" | "被@" | "被at" => ("mention_received", "被艾特"),
        "艾特别人次数" | "艾特别人" | "艾特他人" | "艾特" | "艾特他人次数" => ("mention_given", "艾特他人"),
        "被回复次数" | "被回复" => ("reply_received", "被回复"),
        "回复他人次数" | "回复他人" | "回复" => ("reply_given", "回复他人"),
        _ => return None,
    })
}

pub fn is_ban_metric(metric: &str) -> bool {
    metric.starts_with("ban_")
}

/// 按 V1 正则的锚定结构解析，拒绝含糊句子；不认识就返回 None，交给其它插件。
pub fn parse_natural_request(raw_text: &str, now: i64) -> Option<NaturalReq> {
    let trimmed = raw_text.trim().trim_start_matches(['/', '!', '！', '／']).trim();
    if trimmed.is_empty() {
        return None;
    }
    let (body, count) = parse_tail_count(trimmed);
    let (chart, rest) = if let Some(r) = body.strip_suffix("排行榜") {
        ("rank", r.trim())
    } else if let Some(r) = body.strip_suffix("走势") {
        ("trend", r.trim())
    } else {
        return None;
    };
    if rest.is_empty() {
        return None;
    }
    let mut scope = "group";
    let mut scope_label = "本群";
    let mut mine = false;
    let mut tail = rest;
    for (prefix, sc, label, mn) in [
        ("跨群我的", "user", "跨群我的", true),
        ("本群我的", "group", "本群我的", true),
        ("所有群", "all", "所有群", false),
        ("跨群", "all", "跨群", false),
        ("我的", "user", "我的", true),
        ("本群", "group", "本群", false),
    ] {
        if let Some(r) = tail.strip_prefix(prefix) {
            scope = sc;
            scope_label = label;
            mine = mn;
            tail = r.trim_start();
            break;
        }
    }
    let (matched, canonical) = canonical_time(tail)?;
    let after_time = tail.strip_prefix(&matched).unwrap_or(tail).trim_start();
    if after_time.is_empty() {
        return None;
    }
    let (metric, metric_label) = metric_of(after_time)?;
    if count.is_some() && chart == "trend" {
        return None;
    }
    let (since, before) = time_window(&canonical, now);
    let mut refusal = None;
    if is_ban_metric(metric) && chart == "trend" {
        refusal = Some(
            "禁言榜按次数、实际时长、单次最长与标称时长统计，仅支持排行榜；走势请看消息量、字数、表情或艾特/回复等指标。".into(),
        );
    }
    let mine_rank_card = scope_label == "本群我的" && chart == "rank" && !is_ban_metric(metric);
    Some(NaturalReq {
        scope, scope_label, mine, time_label: canonical, since, before, metric, metric_label,
        chart, count, mine_rank_card, refusal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_full_metric_matrix() {
        let now = 1_796_500_000;
        let cases = [
            ("本群今日发言排行榜 10", "本群", "今日", "count", "rank", Some(10)),
            ("所有群今日发言走势", "所有群", "今日", "count", "trend", None),
            ("本群我的近7天发言走势", "本群我的", "近7天", "count", "trend", None),
            ("本群我的昨日发言字数排行榜", "本群我的", "昨日", "chars", "rank", None),
            ("我的本周发言排行榜", "我的", "本周", "count", "rank", None),
            ("跨群我的上月被艾特排行榜", "跨群我的", "上月", "mention_received", "rank", None),
            ("本群昨日消息类型走势", "本群", "昨日", "types", "trend", None),
            ("本群今日禁言排行榜", "本群", "今日", "ban_member_times", "rank", None),
            ("本群今日管理员单次最长禁言排行榜", "本群", "今日", "ban_operator_longest", "rank", None),
            ("本群近15天发言排行榜 ２０", "本群", "近15天", "count", "rank", Some(20)),
        ];
        for (input, scope, time, metric, chart, count) in cases {
            let req = parse_natural_request(input, now).unwrap_or_else(|| panic!("failed: {input}"));
            assert_eq!(req.scope_label, scope, "{input}");
            assert_eq!(req.time_label, time, "{input}");
            assert_eq!(req.metric, metric, "{input}");
            assert_eq!(req.chart, chart, "{input}");
            assert_eq!(req.count, count, "{input}");
        }
        assert!(parse_natural_request("今天天气怎么样", now).is_none());
        assert!(parse_natural_request("本群今日禁言时长走势", now).unwrap().refusal.is_some());
    }
}
