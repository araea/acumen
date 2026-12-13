//! 交班与周期报告：取站点统计，排成图，发到微信。
//!
//! 报告不只发文字：站点 `/api/summary` 的 `card` 投影已经够排一张图，微信单条
//! 文本又有 4000 字节上限。出图失败或订阅选择文字时，发送分页文字。
//! 统计读取失败时，仅未筛选的交班能使用收件箱中确认有单的正文。
//!
//! 报告由 `mod.rs` 的定时轮询触发：交班看收件箱的 `handoff`（站点确实采过边界），
//! 周期看配置的时刻。只投递筛选后有单的统计，发件记录由调用方写。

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

/// 一次报告投递的结果，空报告不计入发送间隔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Empty,
    Accepted,
    Retry(String),
    Uncertain(String),
}

/// 取一份 `/api/summary`。失败只记日志并返回 `None`，由调用方决定文字兜底或重试。
async fn fetch_summary(
    c: &Config,
    route: &Subscription,
    view: &str,
    previous: bool,
) -> Option<Summary> {
    let query = route.summary_query();
    let mut params: Vec<(&str, &str)> = vec![("view", view)];
    if previous {
        params.push(("previous", "1"));
    }
    params.extend(query.iter().map(|(key, value)| (*key, value.as_str())));
    match timeout(
        Duration::from_secs(20),
        read::<Summary>(c, "api/summary", &params),
    )
    .await
    {
        Ok(Ok(summary)) => Some(summary),
        Ok(Err(error)) => {
            crate::warn!(target: "Plugin/GLES", "{} {view}统计取不到：{error}", route.label());
            None
        }
        Err(_) => {
            crate::warn!(target: "Plugin/GLES", "{} {view}统计超时", route.label());
            None
        }
    }
}

/// 同一轮内共享上一份成功取到的统计和成图，所有投递回执仍按接收人处理。
pub(super) struct Prepared {
    query: Vec<(&'static str, String)>,
    view: String,
    previous: bool,
    summary: Summary,
    image: Option<(card::Theme, axum::body::Bytes)>,
}

/// 取一份统计并发出去。`fallback` 是收件箱带来的全量文字：站点摘要取不到时用它。
///
/// `previous` 请求上一生产日：07:00 的夜班交班与 07:06 的已结束周期都取上一日。
/// 站点不支持或没有确认这一口径时不当成 0 单：未筛选订阅退回收件箱文字，
/// 筛选订阅返回可重试错误。只发一次；发件记录与重试由调用方决定。
pub(super) async fn deliver(
    c: &Config,
    route: &Subscription,
    view: &str,
    previous: bool,
    fallback: Option<&str>,
    cache: &mut Option<Prepared>,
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
        let mut summary = fetch_summary(c, route, view, previous).await;
        if previous && summary.as_ref().is_some_and(|summary| !summary.previous) {
            // 老站点会忽略 `previous`，返回新周期（常常是 0 单）。周期报告可以退到
            // `上周期` 取同一份数据；交班没有等价口径，交给收件箱文字或重试。
            if view == "周期" {
                crate::warn!(
                    target: "Plugin/GLES",
                    "{} 站点未确认上一周期，改用上周期取同一份统计",
                    route.label()
                );
                summary = fetch_summary(c, route, "上周期", false).await;
            } else {
                crate::warn!(
                    target: "Plugin/GLES",
                    "{} {view}统计未确认上一周期，不用它冒充周期",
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
    // 先按筛选后的单量判定。已发货的配送单仍属于班次统计，不能只看 waiting。
    // 无卡片、采集异常或读取失败都不能证明这一班没有单据。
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
        match timeout(Duration::from_secs(35), async {
            if let Some((mode, bytes)) = &prepared.image
                && *mode == theme
            {
                return Ok(bytes.clone());
            }
            let page = card::html(card_data, theme);
            let bytes = axum::body::Bytes::from(card::capture(&page, c.summary_scale).await?);
            prepared.image = Some((theme, bytes.clone()));
            Ok::<_, anyhow::Error>(bytes)
        })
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

    let text = cache
        .as_ref()
        .filter(|p| p.summary.card.is_some())
        .map(|p| p.summary.text.as_str())
        .filter(|s| !s.trim().is_empty())
        .or(fallback)
        .unwrap_or_default();

    let image_accepted = image_result == Some(wechat::Sent::Accepted);
    if image_accepted && (!format.text() || text.is_empty()) {
        return Outcome::Accepted;
    }
    if text.trim().is_empty() {
        return Outcome::Retry(format!("{} {view}统计没有正文", route.label()));
    }
    match sender.send_text_pages(text).await {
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

/// 周期报告只讲**已经结束**的周期。生产日 07:00 换日，所以只有上午的槽位
/// 有完整周期；19:06 这类时刻的“周期”其实才过半天，和白班交班同一组数字，
/// 跳过不发。返回 `true` 表示这个时刻值得发已结束周期。
pub fn period_time_allowed(seconds: u32) -> bool {
    (7 * 3600..=12 * 3600).contains(&seconds)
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

/// 下一次周期时刻与下一次交班时刻，给控制台面板显示。时刻按北京时间算。
pub fn next_reports(times: &[String], at: i64, handoff: impl Fn(i64) -> bool) -> Vec<String> {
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
        if !period_time_allowed(seconds) {
            continue;
        }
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
            if handoff(slot) {
                rows.push((slot, label.to_string()));
            }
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
    use super::{Format, due_period_slots, next_reports, period_time_allowed};
    use chrono::TimeZone;

    #[tokio::test]
    async fn empty_reports_skip_before_render_or_wechat_even_with_fallback() {
        use super::{Config, Outcome, Prepared, Subscription, Summary, deliver};
        let route = Subscription::default();
        let mut c = Config::default();
        let mut cache = Some(Prepared {
            query: vec![],
            view: "白班".into(),
            previous: false,
            summary: serde_json::from_str::<Summary>(r#"{"text":"0 单","card":{"docs":0}}"#)
                .unwrap(),
            image: None,
        });
        for format in ["image", "text", "both"] {
            c.report_format = format.into();
            let outcome = deliver(&c, &route, "白班", false, Some("全量"), &mut cache).await;
            assert_eq!(outcome, Outcome::Empty);
        }
        let summary = &mut cache.as_mut().unwrap().summary;
        summary.incomplete = true;
        assert!(matches!(
            deliver(&c, &route, "白班", false, None, &mut cache).await,
            Outcome::Retry(_)
        ));
    }

    #[test]
    fn format_defaults_to_image_and_understands_chinese() {
        assert_eq!(Format::parse(""), Format::Image);
        assert_eq!(Format::parse("image"), Format::Image);
        assert_eq!(Format::parse("文字"), Format::Text);
        assert_eq!(Format::parse("图文"), Format::Both);
        assert_eq!(Format::parse("nonsense"), Format::Image);
    }

    #[test]
    fn period_slots_only_fire_on_completed_cycles_in_the_morning() {
        let at = crate::clock::beijing()
            .with_ymd_and_hms(2026, 12, 10, 7, 10, 0)
            .single()
            .unwrap()
            .timestamp();
        // 19:06 的“周期”还没结束，和白班交班同一组数字；只留 07:06。
        let due = due_period_slots(&["07:06".into(), "19:06".into()], at);
        assert_eq!(due.len(), 1);
        assert!(due[0].0.contains("07:06"));
        let evening = crate::clock::beijing()
            .with_ymd_and_hms(2026, 12, 10, 19, 10, 0)
            .single()
            .unwrap()
            .timestamp();
        assert!(due_period_slots(&["07:06".into(), "19:06".into()], evening).is_empty());
        let late = at + 3600;
        assert!(due_period_slots(&["07:06".into()], late).is_empty());
        assert!(period_time_allowed(7 * 3600));
        assert!(period_time_allowed(11 * 3600 + 59 * 60));
        assert!(!period_time_allowed(6 * 3600 + 59 * 60));
        assert!(period_time_allowed(12 * 3600));
        // 面板的“下一班”只列次日早上的周期，不在今晚列一条 19:06。
        let rows = next_reports(&["07:06".into(), "19:06".into()], evening, |_| true);
        assert!(rows.iter().any(|row| row.starts_with("周期 12-11 07:06")));
        assert!(!rows.iter().any(|row| row.contains("19:06")));
        assert!(rows.iter().any(|row| row.starts_with("夜班交班")));
    }
}
