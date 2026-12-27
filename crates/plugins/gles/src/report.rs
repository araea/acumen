#![allow(clippy::too_many_arguments)]
use crate::config::{Config, Subscription};
use crate::site::Summary;
use crate::util::*;
use crate::wechat::{Route, Sent};
use acumen_sdk::PluginContext;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Image,
    Text,
    Both,
}

impl Format {
    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "text" => Self::Text,
            "both" => Self::Both,
            _ => Self::Image,
        }
    }

    pub fn image(self) -> bool {
        matches!(self, Self::Image | Self::Both)
    }

    pub fn text(self) -> bool {
        matches!(self, Self::Text | Self::Both)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Empty,
    Accepted,
    Retry(String),
    Uncertain(String),
}

async fn fetch_summary(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    view: &str,
    previous: bool,
) -> Option<Summary> {
    let mut params: Vec<(&str, String)> = vec![("view", view.to_string())];
    if previous {
        params.push(("previous", "1".into()));
    }
    params.extend(route.summary_query());
    match tokio::time::timeout(
        Duration::from_secs(20),
        crate::site::read::<Summary>(ctx, c, "api/summary", &params),
    )
    .await
    {
        Ok(Ok(summary)) => Some(summary),
        Ok(Err(error)) => {
            eprintln!("[gles] warn: {} {view}统计取不到：{error}", route.label());
            None
        }
        Err(_) => {
            eprintln!("[gles] warn: {} {view}统计超时", route.label());
            None
        }
    }
}

pub struct Prepared {
    query: Vec<(&'static str, String)>,
    view: String,
    previous: bool,
    pub summary: Summary,
    image: Option<(crate::card::Theme, Vec<u8>)>,
}

pub async fn deliver(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    view: &str,
    previous: bool,
    fallback: Option<&str>,
    cache: &mut Option<Prepared>,
    op_seed: &str,
) -> Outcome {
    let view = if view.trim().is_empty() {
        "本班"
    } else {
        view.trim()
    };
    let query = route.summary_query();
    if !cache
        .as_ref()
        .is_some_and(|p| p.query == query && p.view == view && p.previous == previous)
    {
        let mut summary = fetch_summary(ctx, c, route, view, previous).await;
        if previous && summary.as_ref().is_some_and(|summary| !summary.previous) {
            if view == "周期" {
                eprintln!(
                    "[gles] warn: {} 站点未确认上一周期，改用上周期取同一份统计",
                    route.label()
                );
                summary = fetch_summary(ctx, c, route, "上周期", false).await;
            } else {
                eprintln!(
                    "[gles] warn: {} {view}统计未确认上一周期，不用它冒充周期",
                    route.label()
                );
                summary = None;
            }
        }
        *cache = summary.map(|summary| Prepared {
            query: query.clone(),
            view: view.to_owned(),
            previous,
            summary,
            image: None,
        });
    }
    let fallback = fallback.filter(|text| query.is_empty() && !text.trim().is_empty());
    let summary = cache.as_ref().map(|p| &p.summary);
    match summary.and_then(|s| s.card.as_ref()) {
        Some(data) if !data.has_orders() => {
            if summary.is_some_and(|s| s.incomplete) {
                return Outcome::Retry(format!("{} {view}采集异常，暂不能确认单量", route.label()));
            }
            return Outcome::Empty;
        }
        None if fallback.is_none() => {
            return Outcome::Retry(format!("{} {view}统计暂不能确认单量", route.label()));
        }
        _ => {}
    }
    let sender = match Route::resolve(ctx, &route.target).await {
        Ok(sender) => sender,
        Err(error) => return Outcome::Retry(format!("微信暂不可用：{error}")),
    };
    let format = route.format_for(&c.report_format);
    let theme = crate::card::resolve_theme(if route.theme.is_empty() {
        &c.summary_theme
    } else {
        &route.theme
    });

    let mut image_result: Option<Sent> = None;
    if format.image()
        && let Some(prepared) = cache.as_mut()
        && let Some(card_data) = prepared.summary.card.as_ref()
    {
        let name = format!(
            "排序统计-{}-{}.jpg",
            if card_data.date.is_empty() {
                "今日"
            } else {
                &card_data.date
            },
            if card_data.label.is_empty() {
                view
            } else {
                &card_data.label
            }
        );
        match tokio::time::timeout(Duration::from_secs(35), async {
            if let Some((mode, bytes)) = &prepared.image
                && *mode == theme
            {
                return Ok(bytes.clone());
            }
            let page = crate::card::html(card_data, theme);
            let bytes = crate::card::capture(ctx, &page, c.summary_scale).await?;
            prepared.image = Some((theme, bytes.clone()));
            Ok::<_, anyhow::Error>(bytes)
        })
        .await
        {
            Ok(Ok(image)) => {
                let sent = sender
                    .send_image(&image, &name, &format!("gles:report:{op_seed}:i"))
                    .await;
                match sent {
                    Sent::Accepted => {
                        if !format.text() {
                            return Outcome::Accepted;
                        }
                        image_result = Some(Sent::Accepted);
                    }
                    Sent::Uncertain => {
                        return Outcome::Uncertain(format!("{} 报告回执不明确", route.label()));
                    }
                    Sent::Retry => {
                        eprintln!("[gles] warn: {} 报告图未被接受，改发文字", route.label());
                        image_result = Some(Sent::Retry);
                    }
                }
            }
            Ok(Err(error)) => eprintln!(
                "[gles] warn: {} 报告出图失败，改发文字：{error}",
                route.label()
            ),
            Err(_) => eprintln!("[gles] warn: {} 报告出图超时，改发文字", route.label()),
        }
    }

    let text = cache
        .as_ref()
        .filter(|p| p.summary.card.is_some())
        .map(|p| p.summary.text.as_str())
        .filter(|s| !s.trim().is_empty())
        .or(fallback)
        .unwrap_or_default();

    let image_accepted = image_result == Some(Sent::Accepted);
    if image_accepted && (!format.text() || text.is_empty()) {
        return Outcome::Accepted;
    }
    if text.trim().is_empty() {
        return Outcome::Retry(format!("{} {view}统计没有正文", route.label()));
    }
    match sender
        .send_text_pages(text, &format!("gles:report:{op_seed}:t"))
        .await
    {
        Sent::Accepted => Outcome::Accepted,
        Sent::Uncertain if image_accepted => {
            eprintln!(
                "[gles] warn: {} 报告文字回执不明确，但图片已送达",
                route.label()
            );
            Outcome::Accepted
        }
        Sent::Uncertain => Outcome::Uncertain(format!("{} 报告文字回执不明确", route.label())),
        Sent::Retry if image_accepted => {
            eprintln!(
                "[gles] warn: {} 报告文字未被接受，但图片已送达",
                route.label()
            );
            Outcome::Accepted
        }
        Sent::Retry => Outcome::Retry(format!("{} 报告文字未被接受", route.label())),
    }
}

pub fn period_time_allowed(seconds: u32) -> bool {
    (7 * 3600..=12 * 3600).contains(&seconds)
}

pub fn due_period_slots(times: &[String], at: i64) -> Vec<(String, i64)> {
    const GRACE: i64 = 30 * 60;
    let Some(now) = chrono::DateTime::from_timestamp(at, 0) else {
        return Vec::new();
    };
    let now = now.with_timezone(&beijing());
    let Some(day) = now.date_naive().and_hms_opt(0, 0, 0) else {
        return Vec::new();
    };
    let Some(day) = day.and_local_timezone(beijing()).single() else {
        return Vec::new();
    };
    let mut due = Vec::new();
    for time in times {
        let Some(seconds) = crate::config::parse_clock(time) else {
            continue;
        };
        if !period_time_allowed(seconds) {
            continue;
        }
        let slot = day.timestamp() + i64::from(seconds);
        if slot <= at && at - slot <= GRACE {
            let key = format!(
                "period:{}:{:02}:{:02}",
                now.format("%Y-%m-%d"),
                seconds / 3600,
                seconds % 3600 / 60
            );
            due.push((key, slot));
        }
    }
    due.sort_by_key(|(_, slot)| *slot);
    due
}

pub fn next_reports(times: &[String], at: i64, handoff: impl Fn(i64) -> bool) -> Vec<String> {
    let Some(now) = chrono::DateTime::from_timestamp(at, 0) else {
        return Vec::new();
    };
    let now = now.with_timezone(&beijing());
    let today = now.date_naive();
    let mut rows: Vec<(i64, String)> = Vec::new();
    for time in times {
        let Some(seconds) = crate::config::parse_clock(time) else {
            continue;
        };
        if !period_time_allowed(seconds) {
            continue;
        }
        let Some(day) = today.and_hms_opt(0, 0, 0) else {
            continue;
        };
        let Some(day) = day.and_local_timezone(beijing()).single() else {
            continue;
        };
        let mut slot = day.timestamp() + i64::from(seconds);
        if slot <= at {
            slot += 86_400;
        }
        rows.push((slot, "周期".to_string()));
    }
    let day = today.and_hms_opt(0, 0, 0);
    if let Some(day) = day.and_then(|day| day.and_local_timezone(beijing()).single()) {
        for (hour, label) in [(7, "夜班交班"), (19, "白班交班")] {
            let mut slot = day.timestamp() + hour * 3600;
            if slot <= at {
                slot += 86_400;
            }
            if handoff(slot) {
                rows.push((slot, label.to_string()));
            }
        }
    }
    rows.sort_by_key(|(slot, _)| *slot);
    rows.into_iter()
        .map(|(slot, label)| format!("{label} {}", clock(slot)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Format, due_period_slots, next_reports, period_time_allowed};

    #[test]
    fn format_defaults_strict() {
        assert_eq!(Format::parse(""), Format::Image);
        assert_eq!(Format::parse("image"), Format::Image);
        assert_eq!(Format::parse("text"), Format::Text);
        assert_eq!(Format::parse("both"), Format::Both);
        assert_eq!(Format::parse("文字"), Format::Image);
        assert_eq!(Format::parse("nonsense"), Format::Image);
    }

    #[test]
    fn period_slots_only_fire_in_morning_and_once_per_slot() {
        let at = crate::util::now_bj_for_test(2026, 12, 10, 7, 10, 0);
        let due = due_period_slots(&["07:06".into(), "19:06".into()], at);
        assert_eq!(due.len(), 1);
        assert!(due[0].0.contains("07:06"));
        let evening = crate::util::now_bj_for_test(2026, 12, 10, 19, 10, 0);
        assert!(due_period_slots(&["07:06".into(), "19:06".into()], evening).is_empty());
        assert!(due_period_slots(&["07:06".into()], at + 3600).is_empty());
        assert!(period_time_allowed(7 * 3600));
        assert!(period_time_allowed(12 * 3600));
        assert!(!period_time_allowed(19 * 3600));
        let rows = next_reports(&["07:06".into(), "19:06".into()], evening, |_| true);
        assert!(rows.iter().any(|r| r.starts_with("周期 12-11 07:06")));
        assert!(!rows.iter().any(|r| r.contains("19:06")));
        assert!(rows.iter().any(|r| r.starts_with("夜班交班")));
    }
}
