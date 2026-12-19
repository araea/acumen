//! 长文转图：一条要说出去的长文字，先排成图，再作为一条消息发出去。
//!
//! 目的只有一个：**不刷屏**。几百字贴进群会把别人的话顶走，也会让人一眼看到就划过去；
//! 同样一段话排成一页纸，一条消息就说完了，还能慢慢读。
//!
//! 判断发生在**发出去的那一刻**，不在提示词里靠模型配合：模型照常把话写完，能力层
//! 看到一段文字长过阈值（`ChatConfig::long_text_chars`），就换成图；整条 send 里
//! 混着图片、文件、@ 时，只把长文字段落排成图，其余元素按原顺序发出。于是房间、搭话、
//! 兼容文字路径共用同一套规则，谁也不会漏，模型也不必先学会一件新工具。
//!
//! 版式直接复用 `/md` 指令那一套（[`crate::render::markdown`]）：群友在两种场合看到的
//! 文档长得一样，省掉第二套卡片样式。渲染失败就退回原文——宁可多发一段字，也不能
//! 把话丢掉。

use super::actions::Part;
use crate::message::Message;
use crate::render::markdown::{self, Settings};
use crate::render::math;
use crate::render::web::{self as web, Shot};
use simd_json::base::ValueAsScalar;
use std::time::Duration;

const LOG_TARGET: &str = "Plugin/OAI/Chat/LongText";

/// 一次渲染的总预算。长文分几页时要逐页过浏览器；到点还没画完就退回原文，
/// 不能让一句话把这一轮拖住。
const BUDGET: Duration = Duration::from_secs(60);

/// 出图倍率：与 `/md` 的默认值一致。
const SCALE: f64 = 2.0;

/// 排版成图之后，等多久才发。
///
/// 正文是逐字敲出来的，但一张图不是——它是「按住语音键说完再转写」那一类长句，
/// 按正文全长的打字时间等（上限四十秒）只会让这句话错过眼前的话题。按一句长话的
/// 语音时长给几秒，剩下的是渲染本身在花时间。
const CARD_TYPING_CHARS: usize = 48;

/// 这条消息里能排成图的正文：除引用之外全是文字。
///
/// 带图片、文件、@ 的段落各有各的落点，转成图就丢了——那些消息照原样发，由
/// 别的路径管它们的体量。
pub(crate) fn body(message: &Message) -> Option<String> {
    let mut text = String::new();
    for segment in &message.0 {
        match segment.type_.as_str() {
            "reply" => {}
            "text" => text.push_str(
                segment
                    .data
                    .get("text")
                    .and_then(|value| value.as_str())
                    .unwrap_or(""),
            ),
            _ => return None,
        }
    }
    (!text.trim().is_empty()).then_some(text)
}

/// 长到该排成图的正文；`limit` 为 0 表示关掉。
///
/// 一行字说不清的公式（矩阵、多行推导、独立成行的式子，见
/// [`math::is_heavy`]）不论长短都排成图：换成文字只剩一串斜杠或丢了结构。
pub(crate) fn source(message: &Message, limit: usize) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let text = body(message)?;
    is_long(&text, limit).then_some(text)
}

/// 这段文字够不够长、该排成图；`limit` 为 0 时永远不排。
pub(crate) fn is_long(text: &str, limit: usize) -> bool {
    limit > 0 && (text.chars().count() >= limit || math::is_heavy(text))
}

/// 一条 `satori_action.send` 的分段计划：长文单独排成卡片，图、文件、@ 等照原样
/// 留在普通消息里，顺序不变。
///
/// 从前只认「整条消息全是文字」才排图；模型把一段长说明和配图写进同一条 send 时，
/// 长文只能作为一堵字墙先发出去，随后平台再把图片拆出来。现在长文段落先排成图，
/// 相邻的短文字与媒体仍可合成一条，两边都不丢。
#[derive(Debug)]
pub(crate) enum Planned {
    Plain(Vec<Part>),
    Card(String),
}

/// 按出现顺序把 parts 分成普通消息与长文卡。`limit` 为 0 时原样一条普通消息。
pub(crate) fn plan(parts: &[Part], limit: usize) -> Vec<Planned> {
    if limit == 0 {
        return vec![Planned::Plain(parts.to_vec())];
    }
    if parts.iter().all(|part| matches!(part, Part::Text { .. })) {
        let joined = parts
            .iter()
            .filter_map(|part| match part {
                Part::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        if joined.trim().is_empty() {
            return Vec::new();
        }
        if is_long(&joined, limit) {
            return vec![Planned::Card(joined)];
        }
        return vec![Planned::Plain(parts.to_vec())];
    }
    let mut out = Vec::new();
    let mut plain: Vec<Part> = Vec::new();
    let mut index = 0usize;
    while index < parts.len() {
        if matches!(parts[index], Part::Text { .. }) {
            let start = index;
            let mut joined = String::new();
            while index < parts.len() {
                let Part::Text { text } = &parts[index] else {
                    break;
                };
                if !joined.is_empty() {
                    joined.push_str("\n\n");
                }
                joined.push_str(text);
                index += 1;
            }
            if is_long(&joined, limit) {
                if !plain.is_empty() {
                    out.push(Planned::Plain(std::mem::take(&mut plain)));
                }
                out.push(Planned::Card(joined));
            } else {
                plain.extend(parts[start..index].iter().cloned());
            }
        } else {
            plain.push(parts[index].clone());
            index += 1;
        }
    }
    if !plain.is_empty() {
        out.push(Planned::Plain(plain));
    }
    out
}

/// 照文字发出去之前，把里面的公式换成能直接读的写法（`$x^2$` → `x²`）。
pub(crate) fn readable(mut message: Message) -> Message {
    for segment in &mut message.0 {
        if segment.type_ != "text" {
            continue;
        }
        let Some(text) = segment.data.get("text").and_then(|value| value.as_str()) else {
            continue;
        };
        if math::has_math(text) {
            let plain = math::plain(text);
            segment.data.insert("text".into(), plain.into());
        }
    }
    message
}

/// 排版一张长文卡要等多久。调用方据此估算「打字」的时长。
pub(crate) fn typing_chars() -> usize {
    CARD_TYPING_CHARS
}

/// 把这条消息排成图：引用照留，文字换成整页图片。不适合、或渲染失败时返回 `None`，
/// 调用方按原来的文字发。
pub(crate) async fn as_card(
    message: &Message,
    text: &str,
    browser: Option<&str>,
) -> Option<Message> {
    let mut card = Message::new();
    for segment in &message.0 {
        if segment.type_ == "reply" {
            card.0.push(segment.clone());
        }
    }
    match render(text, browser).await {
        Ok((images, total)) => {
            if images.is_empty() {
                return None;
            }
            for image in &images {
                card = card.image(format!("base64://{image}"));
            }
            // 与 `/md` 同一个口径：页数有上限，超出的说清楚，别让人以为只有这些。
            if total > images.len() {
                card = card.text(format!(
                    "内容较长，共 {total} 页，只画了前 {} 页",
                    images.len()
                ));
            }
            Some(card)
        }
        Err(error) => {
            warn!(target: LOG_TARGET, "长文排版失败，按原文发：{error:#}");
            None
        }
    }
}

/// 逐页出图，返回各页的 base64 与总页数。
async fn render(text: &str, browser: Option<&str>) -> anyhow::Result<(Vec<String>, usize)> {
    // 版式与 `[markdown]` 的默认值一致：能力层不读插件配置，群聊里的长文卡与
    // `/md` 默认长一个样，但不随那边的改动漂移。
    let settings = Settings::default();
    tokio::time::timeout(BUDGET, async {
        let rendered = markdown::render(text, &settings);
        // 各页互不依赖：并在渲染闸门允许的并发里一起截，长文从「逐页等浏览器」
        // 变成几页同时出图；join_all 保持页序不变。
        let results = futures_util::future::join_all(rendered.pages.iter().map(|html| {
            web::shoot(
                Shot::new(html, settings.width + 40)
                    .scale(SCALE)
                    .max_height(settings.page_height * 8.0)
                    .browser(browser),
            )
        }))
        .await;
        let mut images = Vec::with_capacity(rendered.pages.len());
        for result in results {
            images.push(result?);
        }
        Ok::<_, anyhow::Error>((images, rendered.total_pages))
    })
    .await
    .map_err(|_| anyhow::anyhow!("排版超时（{} 秒）", BUDGET.as_secs()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_text_and_quotes_become_a_card() {
        let quote = Message::new().reply("42").text("字".repeat(300));
        assert!(source(&quote, 240).is_some());
        // 关掉时一条也不转；没到阈值时的短句照旧按文字发。
        assert!(source(&quote, 0).is_none());
        assert!(source(&quote, 400).is_none());
        // @ 与图各有各的落点：转成图就把人弄丢了。
        assert!(source(&Message::new().at("10001").text("字".repeat(300)), 240).is_none());
        assert!(source(&Message::new().image("x.png"), 240).is_none());
        // 只有引用没有正文，不算一条可发的消息。
        assert!(source(&Message::new().reply("42"), 1).is_none());
        // 矩阵这类一行字说不清的公式，短也排成图；简单的行内式照旧发文字。
        assert!(source(&Message::new().text("$$\\begin{pmatrix}1&0\\\\0&1\\end{pmatrix}$$"), 240).is_some());
        assert!(source(&Message::new().text("答案是 $x^2$"), 240).is_none());
        let plain = readable(Message::new().reply("42").text("答案是 $x^2$"));
        assert_eq!(super::super::plain_text(&plain).trim(), "答案是 x²");
    }

    #[test]
    fn mixed_parts_card_the_long_text_and_keep_media_in_order() {
        let parts = vec![
            Part::Text { text: "字".repeat(300) },
            Part::Image { source: "a.png".into() },
        ];
        let planned = plan(&parts, 240);
        assert_eq!(planned.len(), 2);
        assert!(matches!(&planned[0], Planned::Card(text) if text.chars().count() == 300));
        assert!(matches!(&planned[1], Planned::Plain(parts) if matches!(parts.as_slice(), [Part::Image { .. }])));

        // 短说明和图片仍是同一条普通消息。
        let short = vec![
            Part::Text { text: "看这张".into() },
            Part::Image { source: "a.png".into() },
        ];
        let planned = plan(&short, 240);
        assert_eq!(planned.len(), 1);
        assert!(matches!(&planned[0], Planned::Plain(parts) if parts.len() == 2));

        // 两句短文字挨着写长了，也合并排成一张卡。
        let two = vec![
            Part::Text { text: "甲".repeat(150) },
            Part::Text { text: "乙".repeat(150) },
            Part::Image { source: "b.png".into() },
        ];
        let planned = plan(&two, 240);
        assert_eq!(planned.len(), 2, "{planned:?}");
        assert!(matches!(&planned[0], Planned::Card(_)));
        assert!(matches!(&planned[1], Planned::Plain(p) if matches!(p.as_slice(), [Part::Image { .. }])));
    }
}
