//! 交班与周期报告：取站点统计，排成图，发到微信。
//!
//! 报告不只发文字：站点 `/api/summary` 的 `card` 投影已经够排一张图，微信单条
//! 文本又有 4000 字节上限。这里统一按「图优先、文字兜底」发；出图失败、站点没有
//! 卡片投影或订阅明确选了文字时，退回分页文字，不会一个字都不回。
//!
//! 报告由 `mod.rs` 的定时轮询触发：交班看收件箱的 `handoff`（站点确实采过边界），
//! 周期看配置的时刻。这份文件只负责发，不判断「该不该发」——发件记录由调用方写。

use super::{Config, Subscription, Summary, card, read, wechat};
use std::time::Duration;
use tokio::time::timeout;

/// 报告形式。订阅留空时跟随全局；空字符串按 `image` 处理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Image,
    Text,
    Both,
}

impl Format {
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "text" | "文字" | "文本" => Self::Text,
            "both" | "image+text" | "图文" | "都发" => Self::Both,
            _ => Self::Image,
        }
    }

    pub(crate) fn image(self) -> bool {
        matches!(self, Self::Image | Self::Both)
    }

    pub(crate) fn text(self) -> bool {
        matches!(self, Self::Text | Self::Both)
    }
}

/// 一次报告投递的回执。与 [`wechat::Sent`] 同名同义，给调用方写发件记录用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    Retry(String),
    Uncertain(String),
}

/// 取一份统计并发出去。`fallback` 是收件箱带来的全量文字：站点摘要取不到时用它。
///
/// 只发一次；要不要记发件记录、失败后隔多久重试，由调用方决定。
pub async fn deliver(
    c: &Config,
    route: &Subscription,
    view: &str,
    fallback: Option<&str>,
) -> Outcome {
    let view = if view.trim().is_empty() {
        "本班"
    } else {
        view.trim()
    };
    let query = route.summary_query();
    let mut params: Vec<(&str, &str)> = vec![("view", view)];
    params.extend(query.iter().map(|(key, value)| (*key, value.as_str())));
    let summary = match timeout(
        Duration::from_secs(20),
        read::<Summary>(c, "api/summary", &params),
    )
    .await
    {
        Ok(Ok(summary)) => Some(summary),
        Ok(Err(error)) => {
            crate::warn!(target: "Plugin/GLES", "{} {view}统计取不到，改发收件箱文字：{error}", route.label());
            None
        }
        Err(_) => {
            crate::warn!(target: "Plugin/GLES", "{} {view}统计超时，改发收件箱文字", route.label());
            None
        }
    };
    let (card, mut text) = match summary {
        Some(summary) => (summary.card, summary.text),
        None => (None, String::new()),
    };
    // 有筛选的订阅只收自己那几家的数。站点摘要取不到时宁可重试，也不把收件箱
    // 带来的全量文字发过去——那会把别的供应商、别的部位一并念给只该看雾灯的人。
    if text.trim().is_empty()
        && route.summary_query().is_empty()
        && let Some(fallback) = fallback
    {
        text = fallback.to_string();
    }

    let sender = match wechat::Route::resolve(&route.target) {
        Ok(sender) => sender,
        Err(error) => return Outcome::Retry(format!("微信暂不可用：{error}")),
    };
    let format = route.format_for(&c.report_format);
    let theme = card::resolve_theme(if route.theme.is_empty() {
        &c.summary_theme
    } else {
        &route.theme
    });

    let mut image_result: Option<wechat::Sent> = None;
    if format.image()
        && let Some(card_data) = card.as_ref()
    {
        let page = card::html(card_data, theme);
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
        match timeout(
            Duration::from_secs(35),
            card::capture(&page, c.summary_scale),
        )
        .await
        {
            Ok(Ok(image)) => {
                let sent = sender.send_image(image, &name).await;
                match sent {
                    wechat::Sent::Accepted => {
                        if !format.text() {
                            return Outcome::Accepted;
                        }
                        image_result = Some(wechat::Sent::Accepted);
                    }
                    wechat::Sent::Uncertain => {
                        return Outcome::Uncertain(format!("{} 报告回执不明确", route.label()));
                    }
                    wechat::Sent::Retry => {
                        crate::warn!(target: "Plugin/GLES", "{} 报告图未被接受，改发文字", route.label());
                        image_result = Some(wechat::Sent::Retry);
                    }
                }
            }
            Ok(Err(error)) => {
                crate::warn!(target: "Plugin/GLES", "{} 报告出图失败，改发文字：{error}", route.label());
            }
            Err(_) => {
                crate::warn!(target: "Plugin/GLES", "{} 报告出图超时，改发文字", route.label());
            }
        }
    }

    let image_accepted = image_result == Some(wechat::Sent::Accepted);
    if image_accepted && !format.text() {
        return Outcome::Accepted;
    }
    if text.trim().is_empty() {
        return Outcome::Retry(format!("{} {view}统计没有正文", route.label()));
    }
    match sender.send_text_pages(&text).await {
        wechat::Sent::Accepted => Outcome::Accepted,
        wechat::Sent::Uncertain if image_accepted => {
            // 图已经送达，文字只是附赠；不明确的回执不该让调用方把整张图再发一遍。
            crate::warn!(target: "Plugin/GLES", "{} 报告文字回执不明确，但图片已送达", route.label());
            Outcome::Accepted
        }
        wechat::Sent::Uncertain => {
            Outcome::Uncertain(format!("{} 报告文字回执不明确", route.label()))
        }
        wechat::Sent::Retry if image_accepted => {
            crate::warn!(target: "Plugin/GLES", "{} 报告文字未被接受，但图片已送达", route.label());
            Outcome::Accepted
        }
        wechat::Sent::Retry => Outcome::Retry(format!("{} 报告文字未被接受", route.label())),
    }
}

/// 北京时间从 `at` 往前看，最近一个已经到点、还在补发窗口内的周期时刻。
/// 返回 `(槽键, 时刻)`；槽键按站点日期与配置时刻固定，重启后不会重复发。
pub fn due_period_slots(times: &[String], at: i64) -> Vec<(String, i64)> {
    const GRACE: i64 = 30 * 60;
    let Some(now) = chrono::DateTime::from_timestamp(at, 0) else {
        return Vec::new();
    };
    let now = now.with_timezone(&crate::clock::beijing());
    let Some(day) = now.date_naive().and_hms_opt(0, 0, 0) else {
        return Vec::new();
    };
    let Some(day) = day.and_local_timezone(crate::clock::beijing()).single() else {
        return Vec::new();
    };
    let mut due = Vec::new();
    for time in times {
        let Some(seconds) = super::parse_clock(time) else {
            continue;
        };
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

/// 下一次周期时刻与下一次交班时刻，给控制台面板显示。时刻按北京时间算。
pub fn next_reports(times: &[String], at: i64) -> Vec<String> {
    let Some(now) = chrono::DateTime::from_timestamp(at, 0) else {
        return Vec::new();
    };
    let now = now.with_timezone(&crate::clock::beijing());
    let today = now.date_naive();
    let mut rows: Vec<(i64, String)> = Vec::new();
    for time in times {
        let Some(seconds) = super::parse_clock(time) else {
            continue;
        };
        let Some(day) = today.and_hms_opt(0, 0, 0) else {
            continue;
        };
        let Some(day) = day.and_local_timezone(crate::clock::beijing()).single() else {
            continue;
        };
        let mut slot = day.timestamp() + i64::from(seconds);
        if slot <= at {
            slot += 86_400;
        }
        rows.push((slot, "周期".to_string()));
    }
    let day = today.and_hms_opt(0, 0, 0);
    if let Some(day) = day.and_then(|day| day.and_local_timezone(crate::clock::beijing()).single())
    {
        for (hour, label) in [(7, "夜班交班"), (19, "白班交班")] {
            let mut slot = day.timestamp() + hour * 3600;
            if slot <= at {
                slot += 86_400;
            }
            rows.push((slot, label.to_string()));
        }
    }
    rows.sort_by_key(|(slot, _)| *slot);
    rows.into_iter()
        .map(|(slot, label)| {
            format!(
                "{label} {}",
                chrono::DateTime::from_timestamp(slot, 0)
                    .map(|value| {
                        value
                            .with_timezone(&crate::clock::beijing())
                            .format("%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default()
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Format, due_period_slots};
    use chrono::TimeZone;

    #[test]
    fn format_defaults_to_image_and_understands_chinese() {
        assert_eq!(Format::parse(""), Format::Image);
        assert_eq!(Format::parse("image"), Format::Image);
        assert_eq!(Format::parse("文字"), Format::Text);
        assert_eq!(Format::parse("图文"), Format::Both);
        assert_eq!(Format::parse("nonsense"), Format::Image);
    }

    #[test]
    fn period_slots_only_fire_inside_the_grace_window() {
        let at = crate::clock::beijing()
            .with_ymd_and_hms(2026, 12, 10, 7, 10, 0)
            .single()
            .unwrap()
            .timestamp();
        let due = due_period_slots(&["07:06".into(), "19:06".into()], at);
        assert_eq!(due.len(), 1);
        assert!(due[0].0.contains("07:06"));
        let late = at + 3600;
        assert!(due_period_slots(&["07:06".into()], late).is_empty());
    }
}
