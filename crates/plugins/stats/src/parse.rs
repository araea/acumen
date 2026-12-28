//! 统计指令与自然语言解析：承接 V1 全部句式与别名，并扩展近N天、文本/表情走势、
//! 互动走势与现代说法；每个范围都给出可执行的周期（含「上一期」用于环比）。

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

pub fn parse_command_args(
    args: &str,
    _cfg: &Value,
    max_limit: usize,
    default_top: usize,
) -> (i64, usize) {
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

/// 一个时间词对应的查询周期：区间、分桶粒度与「上一期」对比区间。
#[derive(Debug, Clone)]
pub struct PeriodInfo {
    pub since: i64,
    pub before: i64,
    /// 个人报告（我的）沿用的对齐分桶：hour / day / month / auto（总）。
    pub bucket: &'static str,
    pub prev_since: Option<i64>,
    pub prev_before: Option<i64>,
    pub prev_label: String,
}

fn first_of_month(d: NaiveDate) -> NaiveDate {
    NaiveDate::from_ymd_opt(d.year(), d.month(), 1).unwrap_or(d)
}

fn prev_month_first(d: NaiveDate) -> NaiveDate {
    let first = first_of_month(d);
    first.pred_opt().map(first_of_month).unwrap_or(first)
}

pub fn period_for(canonical: &str, now: i64) -> Option<PeriodInfo> {
    let dt = beijing_date(now);
    let today = dt.date_naive();
    let today_start = bj_midnight_ts(today);
    let now_end = now + 1;
    let day = 86_400;
    let monday = today - Duration::days(dt.weekday().num_days_from_monday() as i64);
    let week_start = bj_midnight_ts(monday);
    let first = first_of_month(today);
    let month_start = bj_midnight_ts(first);
    let prev_first = prev_month_first(today);
    let prev_month_start = bj_midnight_ts(prev_first);
    let prev_prev_month_start = bj_midnight_ts(prev_month_first(prev_first));
    let year_start = bj_midnight_ts(NaiveDate::from_ymd_opt(dt.year(), 1, 1).unwrap_or(today));
    let last_year_start =
        bj_midnight_ts(NaiveDate::from_ymd_opt(dt.year() - 1, 1, 1).unwrap_or(today));
    let year_before_start =
        bj_midnight_ts(NaiveDate::from_ymd_opt(dt.year() - 2, 1, 1).unwrap_or(today));

    let info = match canonical {
        "今日" => PeriodInfo {
            since: today_start,
            before: now_end,
            bucket: "hour",
            prev_since: Some(today_start - day),
            prev_before: Some(now_end - day),
            prev_label: "较昨日同期".into(),
        },
        "昨日" => PeriodInfo {
            since: today_start - day,
            before: today_start,
            bucket: "hour",
            prev_since: Some(today_start - 2 * day),
            prev_before: Some(today_start - day),
            prev_label: "较前日".into(),
        },
        "本周" => PeriodInfo {
            since: week_start,
            before: now_end,
            bucket: "day",
            prev_since: Some(week_start - 7 * day),
            prev_before: Some(now_end - 7 * day),
            prev_label: "较上周同期".into(),
        },
        "上周" => PeriodInfo {
            since: week_start - 7 * day,
            before: week_start,
            bucket: "day",
            prev_since: Some(week_start - 14 * day),
            prev_before: Some(week_start - 7 * day),
            prev_label: "较前一周".into(),
        },
        "近7天" => PeriodInfo {
            since: today_start - 6 * day,
            before: now_end,
            bucket: "day",
            prev_since: Some(today_start - 13 * day),
            prev_before: Some(now_end - 7 * day),
            prev_label: "较前 7 天".into(),
        },
        "近30天" => PeriodInfo {
            since: today_start - 29 * day,
            before: now_end,
            bucket: "day",
            prev_since: Some(today_start - 59 * day),
            prev_before: Some(now_end - 30 * day),
            prev_label: "较前 30 天".into(),
        },
        "本月" => {
            let elapsed = now_end - month_start;
            let prev_end = (prev_month_start + elapsed).min(month_start);
            PeriodInfo {
                since: month_start,
                before: now_end,
                bucket: "day",
                prev_since: Some(prev_month_start),
                prev_before: Some(prev_end),
                prev_label: "较上月同期".into(),
            }
        }
        "上月" => PeriodInfo {
            since: prev_month_start,
            before: month_start,
            bucket: "day",
            prev_since: Some(prev_prev_month_start),
            prev_before: Some(prev_month_start),
            prev_label: "较前一月".into(),
        },
        "今年" => {
            let elapsed = now_end - year_start;
            let prev_end = (last_year_start + elapsed).min(year_start);
            PeriodInfo {
                since: year_start,
                before: now_end,
                bucket: "month",
                prev_since: Some(last_year_start),
                prev_before: Some(prev_end),
                prev_label: "较去年同期".into(),
            }
        }
        "去年" => PeriodInfo {
            since: last_year_start,
            before: year_start,
            bucket: "month",
            prev_since: Some(year_before_start),
            prev_before: Some(last_year_start),
            prev_label: "较前一年".into(),
        },
        "总" => PeriodInfo {
            since: 0,
            before: now_end,
            bucket: "auto",
            prev_since: None,
            prev_before: None,
            prev_label: String::new(),
        },
        _ => {
            let n = canonical
                .strip_prefix('近')
                .and_then(|s| s.strip_suffix('天'))
                .and_then(|s| s.parse::<i64>().ok())
                .filter(|n| (1..=3650).contains(n))?;
            let since = today_start - (n - 1).max(0) * day;
            PeriodInfo {
                since,
                before: now_end,
                bucket: if n == 1 { "hour" } else { "day" },
                prev_since: Some(since - n * day),
                prev_before: Some(now_end - n * day),
                prev_label: format!("较前 {n} 天"),
            }
        }
    };
    Some(info)
}

#[derive(Debug, Clone)]
pub struct NaturalReq {
    /// 传给宿主的范围：group / all / user
    pub scope: &'static str,
    pub scope_label: String,
    pub mine: bool,
    pub all_groups: bool,
    pub time_label: String,
    pub since: i64,
    pub before: i64,
    pub bucket: &'static str,
    pub prev_since: Option<i64>,
    pub prev_before: Option<i64>,
    pub prev_label: String,
    pub metric: &'static str,
    pub metric_label: &'static str,
    pub chart: &'static str,
    pub count: Option<usize>,
    pub mine_rank_card: bool,
    pub refusal: Option<String>,
    pub is_ban: bool,
    pub is_interaction: bool,
}

const TIME_WORDS: &[(&str, &str)] = &[
    ("近30天", "近30天"),
    ("近三十日", "近30天"),
    ("近三十天", "近30天"),
    ("近30日", "近30天"),
    ("近7天", "近7天"),
    ("近七日", "近7天"),
    ("近七天", "近7天"),
    ("近7日", "近7天"),
    ("今日", "今日"),
    ("今天", "今日"),
    ("昨日", "昨日"),
    ("昨天", "昨日"),
    ("本周", "本周"),
    ("上周", "上周"),
    ("本月", "本月"),
    ("上月", "上月"),
    ("今年", "今年"),
    ("去年", "去年"),
    ("总", "总"),
];

fn canonical_time(raw: &str) -> Option<(String, String)> {
    if let Some(rest) = raw.strip_prefix("近") {
        let digits: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || ('\u{FF10}'..='\u{FF19}').contains(c))
            .collect();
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

/// 指标全集：6 类消息指标 + 消息类型 + 4 类互动 + 8 类禁言口径。
/// 返回 (宿主的 rank_by / mine_metric 键, 中文名)。
pub fn metric_of(raw: &str) -> Option<(&'static str, &'static str)> {
    let m = raw.trim();
    let ban_part = m
        .strip_prefix("管理员")
        .or_else(|| m.strip_prefix("群管理员"));
    if let Some(rest) = ban_part
        && rest.contains("禁言")
    {
        return match rest {
            "禁言" | "禁言次数" | "禁言排行榜" | "禁言次数排行榜" => {
                Some(("ban_operator_times", "管理员禁言次数"))
            }
            "禁言时长" | "累计禁言时长" | "禁言总时长" => {
                Some(("ban_operator_secs", "管理员累计禁言时长"))
            }
            "单次最长禁言" | "最长禁言" => {
                Some(("ban_operator_longest", "管理员单次最长禁言"))
            }
            "灰条禁言时长" | "标称禁言时长" => {
                Some(("ban_operator_declared", "管理员标称禁言时长"))
            }
            _ => None,
        };
    }
    if m.contains("禁言") {
        return match m {
            "禁言" | "禁言次数" | "被禁言" | "被禁言次数" => {
                Some(("ban_member_times", "禁言次数"))
            }
            "禁言时长" | "累计禁言时长" | "禁言总时长" | "被禁言时长" | "被禁言累计时长" => {
                Some(("ban_member_secs", "累计禁言时长"))
            }
            "单次最长禁言" | "最长禁言" | "被禁言单次最长" | "被禁言最长" => {
                Some(("ban_member_longest", "单次最长禁言"))
            }
            "灰条禁言时长" | "标称禁言时长" => {
                Some(("ban_member_declared", "标称禁言时长"))
            }
            _ => None,
        };
    }
    Some(match m {
        "发言" | "发言数" | "消息" | "消息量" | "消息数" => ("count", "发言"),
        "发言字数" | "字数" | "文本字数" => ("chars", "发言字数"),
        "文本消息" | "纯文本" | "文本" | "文本条数" => ("text", "文本消息"),
        "表情包" | "表情" | "动画表情" => ("emoji", "表情包"),
        "图片" => ("image", "图片"),
        "语音" => ("voice", "语音"),
        "视频" => ("video", "视频"),
        "消息类型" => ("types", "消息类型"),
        "被艾特" | "被提及" | "被@" | "被at" | "被艾特次数" => {
            ("mention_received", "被艾特")
        }
        "艾特别人次数" | "艾特别人" | "艾特他人" | "艾特" | "艾特他人次数" => {
            ("mention_given", "艾特他人")
        }
        "被回复次数" | "被回复" => ("reply_received", "被回复"),
        "回复他人次数" | "回复他人" | "回复" | "回复次数" => {
            ("reply_given", "回复他人")
        }
        _ => return None,
    })
}

pub fn is_ban_metric(metric: &str) -> bool {
    metric.starts_with("ban_")
}

pub fn is_interaction_metric(metric: &str) -> bool {
    matches!(
        metric,
        "mention_given" | "mention_received" | "reply_given" | "reply_received"
    )
}

pub fn metric_unit(metric: &str) -> &'static str {
    if is_ban_metric(metric) {
        if metric.ends_with("times") {
            "次"
        } else {
            "时长"
        }
    } else if metric == "chars" {
        "字"
    } else if is_interaction_metric(metric) {
        "次"
    } else {
        "条"
    }
}

/// 按 V1 锚定句式解析：范围 + 时间 + 指标 + 图型 [+ 人数]。
/// 不认识的句子返回 None，交给其它插件；认识但组合不成立时返回带引导的 refusal。
/// `raw_text` 应由调用方先按全局 `command_prefix` 剥掉前缀。
pub fn parse_natural_request(raw_text: &str, now: i64) -> Option<NaturalReq> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (body, count) = parse_tail_count(trimmed);
    let (chart, rest) = if let Some(r) = body.strip_suffix("排行榜") {
        ("rank", r.trim())
    } else if let Some(r) = body.strip_suffix("榜单") {
        ("rank", r.trim())
    } else if let Some(r) = body.strip_suffix("排行") {
        ("rank", r.trim())
    } else if let Some(r) = body.strip_suffix('榜') {
        ("rank", r.trim())
    } else if let Some(r) = body.strip_suffix("走势") {
        ("trend", r.trim())
    } else {
        let r = body.strip_suffix("趋势")?;
        ("trend", r.trim())
    };
    if rest.is_empty() {
        return None;
    }
    let mut scope = "group";
    let mut scope_label = "本群";
    let mut mine = false;
    let mut all_groups = false;
    let mut tail = rest;
    for (prefix, sc, label, mn, ag) in [
        ("跨群我的", "user", "我的", true, false),
        ("本群我的", "group", "本群我的", true, false),
        ("所有群", "all", "所有群", false, true),
        ("跨群", "all", "跨群", false, false),
        ("我的", "user", "我的", true, false),
        ("本群", "group", "本群", false, false),
    ] {
        if let Some(r) = tail.strip_prefix(prefix) {
            scope = sc;
            scope_label = label;
            mine = mn;
            all_groups = ag;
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
    let period = period_for(&canonical, now)?;
    let is_ban = is_ban_metric(metric);
    let is_interaction = is_interaction_metric(metric);
    let mut refusal: Option<String> = None;

    if is_ban && chart == "trend" {
        refusal = Some(
            "❌ 禁言榜只支持排行榜\n禁言按次数、实际时长、单次最长与标称时长统计；走势请看发言、字数、消息类型或艾特 / 回复等指标。".into(),
        );
    } else if is_ban && scope_label != "本群" {
        refusal = Some(
            "❌ 禁言只有本群的排行榜\n试试：\n「本群本月禁言排行榜」谁被禁言次数最多\n「本群本月禁言时长排行榜」谁被禁言累计最久（实际禁言了多久）\n「本群本月单次最长禁言排行榜」谁被禁得最久的一次\n「本群本月灰条禁言时长排行榜」灰条上写的时长相加\n想看动手禁言的人，把「禁言」换成「管理员禁言」，如「本群本月管理员禁言排行榜」".into(),
        );
    } else if all_groups && is_interaction {
        refusal = Some(
            "❌ 所有群不支持互动榜\n想看谁被 @ / 被回复得多，用「跨群本月被艾特排行榜」\n想看自己在各群的情况，用「我的本月被艾特排行榜」".into(),
        );
    } else if all_groups && metric == "types" {
        refusal = Some(
            "❌ 所有群不支持消息类型榜\n想看消息类型构成，用「本群今日消息类型排行榜」或「跨群今日消息类型排行榜」".into(),
        );
    } else if all_groups && chart == "trend" && metric != "count" {
        refusal = Some(
            "❌ 所有群走势只支持「发言」\n想看各指标走势，用「本群近7天发言字数走势」或「我的本周发言走势」".into(),
        );
    } else if metric == "types" && mine && chart == "rank" {
        refusal = Some(
            "❌ 消息类型没有「我的排行榜」\n想看自己的构成，用「我的今日消息类型走势」\n想看本群全体的构成，用「本群今日消息类型排行榜」".into(),
        );
    }

    let mine_rank_card =
        scope_label == "本群我的" && chart == "rank" && metric != "types" && !is_ban;
    Some(NaturalReq {
        scope,
        scope_label: scope_label.to_string(),
        mine,
        all_groups,
        time_label: canonical,
        since: period.since,
        before: period.before,
        bucket: period.bucket,
        prev_since: period.prev_since,
        prev_before: period.prev_before,
        prev_label: period.prev_label,
        metric,
        metric_label,
        chart,
        count,
        mine_rank_card,
        refusal,
        is_ban,
        is_interaction,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v1_full_metric_matrix() {
        let now = 1_796_500_000;
        let cases = [
            (
                "本群今日发言排行榜 10",
                "本群",
                "今日",
                "count",
                "rank",
                Some(10),
            ),
            (
                "所有群今日发言走势",
                "所有群",
                "今日",
                "count",
                "trend",
                None,
            ),
            (
                "本群我的近7天发言走势",
                "本群我的",
                "近7天",
                "count",
                "trend",
                None,
            ),
            (
                "本群我的昨日发言字数排行榜",
                "本群我的",
                "昨日",
                "chars",
                "rank",
                None,
            ),
            ("我的本周发言排行榜", "我的", "本周", "count", "rank", None),
            (
                "跨群我的上月被艾特排行榜",
                "我的",
                "上月",
                "mention_received",
                "rank",
                None,
            ),
            (
                "本群昨日消息类型走势",
                "本群",
                "昨日",
                "types",
                "trend",
                None,
            ),
            (
                "本群今日禁言排行榜",
                "本群",
                "今日",
                "ban_member_times",
                "rank",
                None,
            ),
            (
                "本群近7天被禁言排行榜",
                "本群",
                "近7天",
                "ban_member_times",
                "rank",
                None,
            ),
            (
                "本群本月被禁言时长排行榜",
                "本群",
                "本月",
                "ban_member_secs",
                "rank",
                None,
            ),
            (
                "本群今日管理员单次最长禁言排行榜",
                "本群",
                "今日",
                "ban_operator_longest",
                "rank",
                None,
            ),
            (
                "本群近15天发言排行榜 ２０",
                "本群",
                "近15天",
                "count",
                "rank",
                Some(20),
            ),
            ("今日发言排行榜", "本群", "今日", "count", "rank", None),
            ("本群今日发言榜", "本群", "今日", "count", "rank", None),
        ];
        for (input, scope, time, metric, chart, count) in cases {
            let req =
                parse_natural_request(input, now).unwrap_or_else(|| panic!("failed: {input}"));
            assert_eq!(req.scope_label, scope, "{input}");
            assert_eq!(req.time_label, time, "{input}");
            assert_eq!(req.metric, metric, "{input}");
            assert_eq!(req.chart, chart, "{input}");
            assert_eq!(req.count, count, "{input}");
        }
        assert!(parse_natural_request("今天天气怎么样", now).is_none());
        assert!(
            parse_natural_request("本群今日禁言时长走势", now)
                .unwrap()
                .refusal
                .is_some()
        );
        assert!(parse_natural_request("本群今日发言走势 5", now).is_none());
        let mine = parse_natural_request("本群我的今日发言排行榜", now).unwrap();
        assert!(mine.mine_rank_card);
    }

    #[test]
    fn mine_period_alignment_and_prev() {
        let now = 1_796_500_000; // 2026-12-06 前后
        let today = period_for("今日", now).unwrap();
        assert_eq!(today.bucket, "hour");
        assert!(today.before - today.since > 3600);
        assert_eq!(today.prev_since.unwrap(), today.since - 86400);
        let month = period_for("本月", now).unwrap();
        assert!(month.prev_before.unwrap() <= month.since);
        let total = period_for("总", now).unwrap();
        assert_eq!(total.since, 0);
        assert_eq!(total.bucket, "auto");
    }
}
