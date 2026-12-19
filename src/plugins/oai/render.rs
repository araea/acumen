//! Markdown → 回复卡片图片。
//!
//! **出图**——量高度、等字体、尺寸护栏与并发闸门都收在
//! [`crate::render::web::shoot`] 一处，本模块只声明这张卡片的宽度、格式与出图范围。
//! 早年那套「设视口 → 注入 → 睡 200ms → 量高度 → 再设视口 → 睡 100ms → 查元素 →
//! 取盒模型 → 截图」现在已无处可寻：两次固定睡眠与多次 CDP 往返都花在等一个本来
//! 可以被观测到的状态上。
//!
//! **可读性**——排版按聊天里「一屏读完」来调：正文行高放宽、层级用色块而非纯字号
//! 区分、代码块深色高对比、表格斑马纹、长 URL 强制断行；正文之外还能挂来源列表
//! 与耗时页脚，让读者一眼看清结论出处与代价。

use crate::render::math;
use crate::render::web::{self as render, esc};
use super::agent::figures;
use pulldown_cmark::{Event, Parser, html};
use regex::Regex;
use std::sync::OnceLock;

/// 卡片 CSS 宽度；配合 2 倍像素密度即 1040px 位图，在手机聊天窗口里既清晰又不糊。
const CARD_WIDTH: u32 = 520;
/// 视口留出的左右留白。
const VIEWPORT_WIDTH: u32 = CARD_WIDTH + 40;
/// 设备像素比的默认值。2 倍即 1040px 位图，与 520px 的版心配在一起最省体积又不糊；
/// 部署者可以用 `[oai] image_scale` 改它。
pub(crate) const DEVICE_SCALE: f64 = 2.0;
/// 单张图片的高度上限（CSS 像素），超出就退回纯文本，避免超大图拖垮发送。
const MAX_CARD_HEIGHT: f64 = 20_000.0;

/// 卡片内容。
pub(crate) struct Card<'a> {
    pub title: &'a str,
    pub markdown: &'a str,
    /// 参考来源，渲染成正文后的编号列表。
    pub sources: &'a [super::types::Source],
    /// 正文里 `![说明](地址)` 对应的图（已取好的 data URL）。卡片只放这里有的图，
    /// 没有的写成说明占位——外部地址从不进卡片。
    pub figures: &'a figures::Figures,
    /// 页脚：模型、耗时与工具轨迹。
    pub footer: Option<Footer>,
}

/// 卡片页脚。
///
/// 轨迹保持结构化而不是先拼成一行：拼成一行就只能靠截断收尾，而工具参数
/// 被砍掉的那一半往往正是要看的内容。分行渲染后长参数自然折行，不再丢字。
#[derive(Clone)]
pub(crate) struct Footer {
    /// 模型与耗时。
    pub meta: String,
    /// 工具调用轨迹，每步一行。
    pub trace: Vec<super::types::TraceStep>,
    /// 未列出的调用次数。
    pub trace_overflow: usize,
}

/// 单页正文的估算权重上限：字数 + 行数 + 配图占位。超过就分页，避免一张
/// 几万像素的长图既难读、又撞浏览器/发送端的高度与时延限制。
const PAGE_WEIGHT: usize = 5200;
const PAGE_LINE_WEIGHT: usize = 6;
const PAGE_IMAGE_WEIGHT: usize = 1600;

fn block_weight(block: &str) -> usize {
    block.chars().count()
        + block.lines().count() * PAGE_LINE_WEIGHT
        + block.matches("![").count() * PAGE_IMAGE_WEIGHT
}

/// 顶层 Markdown 块。用与渲染相同的解析器与选项，切页不会切坏围栏、表格或列表；
/// 事件范围之间若漏了未被解析器接管的内容，也原样补进来，保证一个字都不丢。
fn top_blocks(markdown: &str) -> Vec<String> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut start = None;
    for (event, range) in Parser::new_ext(markdown, figures::options()).into_offset_iter() {
        match event {
            Event::Start(_) => {
                if depth == 0 {
                    start = Some(range.start);
                }
                depth += 1;
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    && let Some(from) = start.take()
                {
                    ranges.push((from, range.end));
                }
            }
            Event::Rule | Event::Html(_) | Event::Text(_) | Event::Code(_)
                if depth == 0 =>
            {
                ranges.push((range.start, range.end));
            }
            _ => {}
        }
    }
    ranges.sort_by_key(|range| (range.0, range.1));
    let mut blocks = Vec::new();
    let mut cursor = 0usize;
    for (from, to) in ranges {
        let from = from.max(cursor);
        let to = to.min(markdown.len());
        if from >= to {
            continue;
        }
        if from > cursor {
            let gap = markdown[cursor..from].trim();
            if !gap.is_empty() {
                blocks.push(gap.to_string());
            }
        }
        let slice = markdown[from..to].trim();
        if !slice.is_empty() {
            blocks.push(slice.to_string());
        }
        cursor = to;
    }
    let tail = markdown[cursor..].trim();
    if !tail.is_empty() {
        blocks.push(tail.to_string());
    }
    blocks
}

/// 按字符预算切一段没有块边界的超长内容，尽量落在换行或空白之后。
fn hard_split(text: &str, budget: usize) -> Vec<String> {
    let limit = budget.max(200);
    let mut out = Vec::new();
    let mut rest = text;
    while rest.chars().count() > limit {
        let mut count = 0usize;
        let mut cut = 0usize;
        let mut preferred = 0usize;
        for (offset, ch) in rest.char_indices() {
            count += 1;
            let next = offset + ch.len_utf8();
            if count >= limit {
                cut = next;
                break;
            }
            if matches!(ch, '\n' | '。' | '！' | '？' | '!' | '?') {
                preferred = next;
            }
        }
        if cut == 0 {
            break;
        }
        if preferred >= cut / 2 && preferred > 0 {
            cut = preferred;
        }
        let (head, tail) = rest.split_at(cut);
        if !head.trim().is_empty() {
            out.push(head.trim_end().to_string());
        }
        rest = tail.trim_start();
    }
    if !rest.trim().is_empty() {
        out.push(rest.trim().to_string());
    }
    out
}

/// 切一个超大块：围栏代码块会保留围栏并分段闭合；普通块按行，行还超长再按字符。
fn split_large_block(block: &str, budget: usize) -> Vec<String> {
    let lines: Vec<&str> = block.lines().collect();
    let first = lines.first().map(|line| line.trim_start()).unwrap_or("");
    let fence = first
        .chars()
        .next()
        .filter(|ch| *ch == '`' || *ch == '~')
        .map(|ch| {
            let n = first.chars().take_while(|c| *c == ch).count();
            (n, first)
        })
        .filter(|(n, _)| *n >= 3 && lines.len() >= 2);
    if let Some((_, open)) = fence {
        let fence_char = open.chars().next().unwrap_or('`');
        let last = lines.last().copied().unwrap_or(open);
        if !last.trim_start().starts_with(fence_char) {
            return split_large_lines(lines, budget);
        }
        let close = last;
        let inner = &lines[1..lines.len().saturating_sub(1)];
        let mut out = Vec::new();
        let mut cur = String::new();
        for line in inner {
            let candidate = if cur.is_empty() {
                format!("{open}\n{line}\n{close}")
            } else {
                format!("{open}\n{cur}\n{line}\n{close}")
            };
            if block_weight(&candidate) > budget && !cur.is_empty() {
                out.push(format!("{open}\n{cur}\n{close}"));
                cur.clear();
            }
            if !cur.is_empty() {
                cur.push('\n');
            }
            cur.push_str(line);
            if block_weight(&format!("{open}\n{cur}\n{close}")) > budget {
                let chunks = hard_split(&cur, budget / 2);
                for chunk in chunks {
                    out.push(format!("{open}\n{chunk}\n{close}"));
                }
                cur.clear();
            }
        }
        if !cur.is_empty() {
            out.push(format!("{open}\n{cur}\n{close}"));
        }
        if out.is_empty() {
            out.push(block.to_string());
        }
        return out;
    }
    split_large_lines(lines, budget)
}

fn split_large_lines(lines: Vec<&str>, budget: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in lines {
        let candidate = if cur.is_empty() {
            line.to_string()
        } else {
            format!("{cur}\n{line}")
        };
        if block_weight(&candidate) > budget && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if block_weight(line) > budget {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            out.extend(hard_split(line, budget));
            continue;
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 把一条回复的 Markdown 按顶层块切成若干页；切点只在块边界，块过大时再块内细分。
pub(crate) fn split_markdown(markdown: &str, budget: usize) -> Vec<String> {
    let text = markdown.trim();
    if text.is_empty() {
        return Vec::new();
    }
    if block_weight(text) <= budget {
        return vec![text.to_string()];
    }
    let blocks = top_blocks(text);
    if blocks.is_empty() {
        return hard_split(text, budget);
    }
    let mut pages: Vec<String> = Vec::new();
    let mut current = String::new();
    for block in blocks {
        if block_weight(&block) > budget {
            if !current.is_empty() {
                pages.push(std::mem::take(&mut current));
            }
            pages.extend(split_large_block(&block, budget));
            continue;
        }
        let candidate = if current.is_empty() {
            block.clone()
        } else {
            format!("{current}\n\n{block}")
        };
        if block_weight(&candidate) > budget && !current.is_empty() {
            pages.push(std::mem::take(&mut current));
            current = block;
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        pages.push(current);
    }
    if pages.is_empty() {
        vec![text.to_string()]
    } else {
        pages
    }
}

/// 渲染成 base64 JPEG 列表。短回复是一张；长回复按块分页，标题带页码，来源与页脚
/// 只落在最后一页。`scale` 是出图倍率（1—4），由 `[oai] image_scale` 给。
pub(crate) async fn render_cards(card: Card<'_>, scale: f64) -> anyhow::Result<Vec<String>> {
    let chunks = split_markdown(card.markdown, PAGE_WEIGHT);
    let chunks = if chunks.is_empty() { vec![String::new()] } else { chunks };
    let total = chunks.len();
    let mut htmls = Vec::with_capacity(total);
    for (index, chunk) in chunks.iter().enumerate() {
        let title = if total > 1 {
            Some(format!("{} · {}/{}", card.title, index + 1, total))
        } else {
            None
        };
        let last = index + 1 == total;
        let page = Card {
            title: title.as_deref().unwrap_or(card.title),
            markdown: chunk,
            sources: if last { card.sources } else { &[] },
            figures: card.figures,
            footer: if last { card.footer.clone() } else { None },
        };
        htmls.push(build_html(&page));
    }
    // 多页并行截图，受 web::shoot 的全局渲染闸门约束；join_all 保持页序。
    let results = futures_util::future::join_all(htmls.iter().map(|html| {
        render::shoot(
            render::Shot::new(html, VIEWPORT_WIDTH)
                .scale(scale)
                .jpeg(88)
                .max_height(MAX_CARD_HEIGHT),
        )
    }))
    .await;
    let mut pages = Vec::with_capacity(results.len());
    for result in results {
        pages.push(result?);
    }
    Ok(pages)
}

fn build_html(card: &Card<'_>) -> String {
    // 正文里写的 HTML 一律当文本；图片由 `figures::place` 在这之后按位置放进去，
    // 所以那里生成的 HTML 是卡片自己的，不会被这一步误伤。
    // 公式先统一定界符：`\(…\)`、`\[…\]` 在 CommonMark 里是转义括号，不换就成了
    // 一串带反斜杠的源码。公式转 MathML 发生在「HTML 当文本」之后，生成的标记是卡片
    // 自己的。
    let markdown = math::normalize_delimiters(card.markdown);
    let events: Vec<_> = Parser::new_ext(&markdown, figures::options())
        .map(|event| match event {
            Event::Html(text) | Event::InlineHtml(text) => {
                Event::Text(text)
            }
            Event::InlineMath(tex) => {
                Event::InlineHtml(math::inline_html(&tex).into())
            }
            Event::DisplayMath(tex) => {
                Event::InlineHtml(math::display_html(&tex).into())
            }
            other => other,
        })
        .collect();
    let mut body = String::new();
    html::push_html(&mut body, figures::place(events, card.figures).into_iter());
    let body = label_code_blocks(&body);

    let sources = render_sources(card.sources);
    let footer = card.footer.as_ref().map(render_footer).unwrap_or_default();
    // 模型与耗时挪到页眉右端。它与页眉左边那句「谁在几点回的谁」是同一类信息
    // （这条回复的出处），放在页脚则在最不显眼处；页脚只留工具轨迹。
    let stamp = card
        .footer
        .as_ref()
        .map(|footer| footer.meta.trim().to_string())
        .unwrap_or_default();
    let stamp = if stamp.is_empty() {
        String::new()
    } else {
        format!(r#"<span class="md-stamp">{}</span>"#, esc(&stamp))
    };

    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:"><style>{SYSTEM}{CSS}{math_css}</style></head>
<body class="scheme-reply md-text"><div class="shot"><div class="card md-card"><div class="inner"><div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>智能回复<span class="md-kicker-en">REPLY</span></div>{stamp}</div><div class="head md-title md-type-title-small">{title}</div><hr class="md-divider"><div class="body">{body}</div></div>{sources}{footer}</div></div></body></html>"#,
        SYSTEM = crate::render::web::DESIGN_SYSTEM,
        // 数学字体只给真有公式的卡片。
        math_css = if body.contains("class=\"math") { math::css() } else { "" },
        title = esc(card.title),
    )
}

/// 把 `<pre><code class="language-x">` 改写成 `<pre data-lang="x">`，
/// 让 CSS 能用 `attr()` 在代码块角上标出语言——纯 CSS 拿不到子元素的类名。
fn label_code_blocks(html: &str) -> String {
    static CODE: OnceLock<Regex> = OnceLock::new();
    CODE.get_or_init(|| Regex::new(r#"(?is)<pre><code class="language-([^"]+)">"#).unwrap())
        .replace_all(html, |caps: &regex::Captures| {
            format!(r#"<pre data-lang="{}"><code>"#, esc(&caps[1]))
        })
        .into_owned()
}

/// 页脚只承载工具轨迹。
///
/// 模型与耗时挪去了页眉右端（与页眉左边那句「这是谁回的」同属「这条回复的出处」），
/// 所以这里没有 meta 可画时整块不出现——不为了「页脚有页脚的样子」留一条空边。
fn render_footer(footer: &Footer) -> String {
    if footer.trace.is_empty() {
        return String::new();
    }
    let mut out = String::from(r#"<div class="foot">"#);
    out.push_str(r#"<div class="trace">"#);
    for step in &footer.trace {
        out.push_str(&format!(
            r#"<div class="trace-row"><span class="trace-name">{}</span>"#,
            esc(&step.name)
        ));
        if !step.detail.is_empty() {
            out.push_str(&format!(
                r#"<span class="trace-arg">{}</span>"#,
                esc(&step.detail)
            ));
        }
        if step.repeats > 1 {
            out.push_str(&format!(
                r#"<span class="trace-rep">×{}</span>"#,
                step.repeats
            ));
        }
        out.push_str("</div>");
    }
    if footer.trace_overflow > 0 {
        out.push_str(&format!(
            r#"<div class="trace-more">另有 {} 次调用</div>"#,
            footer.trace_overflow
        ));
    }
    out.push_str("</div>");
    out.push_str("</div>");
    out
}

fn render_sources(sources: &[super::types::Source]) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let items = sources
        .iter()
        .take(12)
        .enumerate()
        .map(|(index, source)| {
            format!(
                r#"<li><span class="src-idx">{}</span><span class="src-title">{}</span><span class="src-host">{}</span></li>"#,
                index + 1,
                esc(&source.title),
                esc(&source.url),
            )
        })
        .collect::<String>();
    format!(r#"<div class="sources"><div class="src-head">参考来源</div><ol>{items}</ol></div>"#)
}

/// 回复卡的版式。
///
/// 令牌与组件基元在 `res/cards/m3e.css`（`crate::render::web::DESIGN_SYSTEM`），
/// 这里只写这张卡自己的位置与 Markdown 的元素样式，**不写色值与字号字面量**。
/// 与那五张卡的分工差别只有一条：这张卡的内容是 Markdown，元素由解析器产出，
/// 所以多出一段「HTML 元素 → 令牌」的映射，其余版式语言完全一致。
///
/// 卡上的小字只有两档：页脚轨迹、来源序号、智能体小卡走 `label-small`（11px），
/// 稍大一号的小标题走 `label-medium`（14px）。这两处原先是 10 / 10.5 / 11 / 11.5 /
/// 13 / 13.5 / 14 七个值——比整支字阶还密，等于在系统之外又养了一套字阶。
/// 行内代码的 `0.86em` 是例外：它相对父级字号，不属于这支字阶。
const CSS: &str = r"
/* `body` 只给版心宽度；相纸的底色与内边距由 `.shot` 给（见 m3e.css 的组件基元），
   出图范围也是 `.shot`——五张卡片的成图外围因此是同一种处理。 */
body{width:560px}
.card{width:520px}
/* 内芯吃左右内边距，来源与页脚两块「附录」则通栏铺到卡片边缘——
   附录是另一张纸，边界要看得见，不能和正文一样缩在版心内。 */
.inner{padding:var(--md-space-5) var(--md-space-6) var(--md-space-6)}
.head{margin-bottom:var(--md-space-3)}
.inner>.md-divider{margin-bottom:var(--md-space-5)}

/* —— 正文 —— */
.body{font-size:var(--md-type-body-medium-size);line-height:var(--md-type-body-medium-line);
  font-weight:var(--md-type-body-medium-weight);color:var(--md-sys-color-on-surface)}
.body>*:first-child{margin-top:0}
.body>*:last-child{margin-bottom:0}
p{margin:var(--md-space-3) 0;text-wrap:pretty}
h1,h2,h3,h4{margin:var(--md-space-5) 0 var(--md-space-3);line-height:1.45;
  font-weight:700;color:var(--md-sys-color-on-surface);text-wrap:balance}
h1{font-size:var(--md-type-title-large-size);padding-bottom:var(--md-space-2);
  border-bottom:1px solid var(--md-sys-color-outline-variant)}
/* h2 用一条主色短竖扛起「新一节」：字号只比 h3 大一档，要让人一眼看出层次 */
h2{font-size:var(--md-type-title-medium-size);padding-left:10px;
  border-left:4px solid var(--md-sys-color-primary)}
h3{font-size:var(--md-type-title-small-size)}
h4{font-size:var(--md-type-body-medium-size)}
ul,ol{margin:var(--md-space-3) 0;padding-left:22px}
li{margin:5px 0}
li>p{margin:var(--md-space-1) 0}
li::marker{color:var(--md-sys-color-outline)}
input[type=checkbox]{margin-right:6px;accent-color:var(--md-sys-color-primary)}
strong{font-weight:700;color:var(--md-sys-color-on-surface)}
em{color:var(--md-sys-color-on-surface-variant)}
del{color:var(--md-sys-color-on-surface-faint)}
a{color:var(--md-sys-color-primary);text-decoration:none;
  border-bottom:1px solid var(--md-sys-color-primary-line)}
code{padding:1px 6px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-secondary-container);color:var(--md-sys-color-on-secondary-container);
  font-family:var(--md-font-mono);font-size:0.86em;font-weight:600}
pre{position:relative;margin:var(--md-space-3) 0;padding:13px var(--md-space-4);
  background:var(--md-sys-color-inverse-surface);border-radius:var(--md-shape-m);
  overflow-wrap:anywhere}
pre[data-lang]{padding-top:26px}
pre[data-lang]::before{content:attr(data-lang);position:absolute;top:6px;left:var(--md-space-4);
  font-size:var(--md-type-label-small-size);font-weight:700;letter-spacing:.06em;text-transform:uppercase;
  color:color-mix(in srgb,var(--md-sys-color-on-inverse-surface) 55%,transparent)}
pre code{display:block;padding:0;background:none;color:var(--md-sys-color-on-inverse-surface);
  font-size:var(--md-type-label-medium-size);line-height:1.75;white-space:pre-wrap;word-break:break-word}
/* 引语与「推荐理由」同形：主色淡底 + 一条主色左界 + 收一个角 */
blockquote{margin:var(--md-space-3) 0;padding:var(--md-space-3) var(--md-space-4);
  background:var(--md-sys-color-primary-tint);border-left:3px solid var(--md-sys-color-primary);
  border-radius:var(--md-corner-notched);color:var(--md-sys-color-on-surface-variant)}
blockquote p{margin:var(--md-space-1) 0}
table{width:100%;margin:var(--md-space-3) 0;border-collapse:collapse;
  font-size:var(--md-type-label-large-size);table-layout:fixed;overflow-wrap:anywhere}
th,td{padding:10px var(--md-space-2);vertical-align:top;text-align:left;
  border:1px solid var(--md-sys-color-outline-variant)}
th{background:var(--md-sys-color-surface-container);font-weight:700;
  color:var(--md-sys-color-on-surface);white-space:normal}
tr:nth-child(2n) td{background:var(--md-sys-color-surface-container-low)}
hr{margin:var(--md-space-4) 0;border:0;border-top:1px solid var(--md-sys-color-outline-variant)}
/* 独占一段的图是带图注的 figure；行内的图（少见）只收一个圆角。
   细边框不是装饰：浅底的截图与图表贴在卡面上边缘会化掉。 */
.fig{margin:var(--md-space-4) 0}
.fig img{display:block;max-width:100%;height:auto;margin:0 auto;border-radius:var(--md-shape-m);
  border:1px solid var(--md-sys-color-outline-variant)}
.fig figcaption{margin-top:var(--md-space-2);text-align:center;line-height:1.5;
  font-size:var(--md-type-label-medium-size);color:var(--md-sys-color-on-surface-variant)}
.fig-inline{max-width:100%;height:auto;vertical-align:middle;border-radius:var(--md-shape-xs)}
/* 没能加载的图：留一块说明，读者至少知道这里本该有图 */
.fig-miss{display:inline-block;max-width:100%;padding:2px 10px;border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface-container);color:var(--md-sys-color-on-surface-variant);
  font-size:var(--md-type-label-medium-size);overflow-wrap:anywhere}
div.fig-miss{display:block;margin:var(--md-space-3) 0;padding:var(--md-space-3);text-align:center}
.footnote-definition{margin:6px 0;font-size:var(--md-type-label-medium-size);
  color:var(--md-sys-color-on-surface-variant)}
.footnote-definition p{display:inline;margin:0}

/* —— 参考来源 —— */
/* 中性面 + 顶线：它是正文之外的附录，不该和正文抢同一张纸的亮度 */
.sources{margin-top:var(--md-space-5);padding:var(--md-space-3) var(--md-space-6);
  background:var(--md-sys-color-surface-container-low);
  border-top:1px solid var(--md-sys-color-outline-variant)}
.src-head{font-size:var(--md-type-label-small-size);font-weight:var(--md-type-label-small-weight);
  letter-spacing:var(--md-type-label-small-track);color:var(--md-sys-color-on-surface-faint);
  margin-bottom:7px}
.sources ol{list-style:none;padding:0;margin:0}
.sources li{display:grid;grid-template-columns:20px minmax(0,1fr);align-items:baseline;
  gap:3px var(--md-space-2);margin:var(--md-space-1) 0;
  font-size:var(--md-type-label-medium-size);line-height:1.5}
/* 序号走 tertiary 容器：正文的主色已经用在链接上了，序号要另一支色才不混 */
.src-idx{flex:none;min-width:17px;height:17px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-tertiary-container);color:var(--md-sys-color-on-tertiary-container);
  font-size:var(--md-type-label-small-size);font-weight:800;display:flex;align-items:center;justify-content:center}
.src-title{min-width:0;color:var(--md-sys-color-on-surface-variant);overflow-wrap:anywhere}
.src-host{grid-column:2;color:var(--md-sys-color-on-surface-faint);
  font-size:var(--md-type-label-medium-size);overflow-wrap:anywhere}

/* —— 页脚：只有工具轨迹 —— */
.foot{margin-top:var(--md-space-5);padding:9px var(--md-space-6);
  background:var(--md-sys-color-surface-container-low);
  border-top:1px solid var(--md-sys-color-outline-variant);
  font-size:var(--md-type-label-small-size);color:var(--md-sys-color-on-surface-faint);
  line-height:1.6;overflow-wrap:anywhere}
.trace{margin-top:5px;display:flex;flex-direction:column;gap:3px}
.trace-row{display:flex;align-items:baseline;gap:6px}
.trace-name{flex:none;padding:0 5px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-secondary-container);
  color:var(--md-sys-color-on-secondary-container);font-family:var(--md-font-mono);
  font-size:var(--md-type-label-small-size);font-weight:700}
.trace-arg{flex:1;min-width:0;color:var(--md-sys-color-on-surface-faint);
  font-family:var(--md-font-mono);font-size:var(--md-type-label-small-size);line-height:1.5;
  overflow-wrap:anywhere;word-break:break-word}
.trace-rep{flex:none;color:var(--md-sys-color-on-surface-faint);font-size:var(--md-type-label-small-size)}
.trace-more{margin-top:2px;color:var(--md-sys-color-on-surface-faint);font-size:var(--md-type-label-small-size)}

/* —— 智能体与模型清单用的紧凑片段（以裸 HTML 嵌在 Markdown 里） —— */
.agent-card{margin:var(--md-space-3) 0;padding:var(--md-space-3);
  background:var(--md-sys-color-surface-container-low);
  border:1px solid var(--md-sys-color-outline-variant);border-radius:var(--md-shape-m)}
.agent-name{margin-bottom:7px;font-size:var(--md-type-label-large-size);font-weight:700;
  color:var(--md-sys-color-on-surface)}
.agent-info{font-size:var(--md-type-label-medium-size);line-height:1.85;
  color:var(--md-sys-color-on-surface-variant)}
.agent-info code{font-size:var(--md-type-label-small-size)}
.model-group{margin-bottom:15px;break-inside:avoid}
.model-header{display:flex;align-items:center;justify-content:space-between;
  margin-bottom:var(--md-space-2);padding:6px 10px;border-left:3px solid var(--md-sys-color-primary);
  border-radius:var(--md-shape-s);background:var(--md-sys-color-surface-container);
  font-size:var(--md-type-label-medium-size);font-weight:700;color:var(--md-sys-color-on-surface-variant)}
.model-count{padding:1px 6px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-surface-container-high);
  color:var(--md-sys-color-on-surface-faint);font-size:var(--md-type-label-small-size)}
.agent-grid{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:7px}
.agent-mini{padding:var(--md-space-2);border:1px solid var(--md-sys-color-outline-variant);
  border-radius:var(--md-shape-s);background:var(--md-sys-color-surface)}
.agent-mini-top{display:flex;align-items:center;margin-bottom:3px}
.agent-idx{flex:none;display:flex;align-items:center;justify-content:center;min-width:18px;
  height:18px;margin-right:6px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-tertiary-container);color:var(--md-sys-color-on-tertiary-container);
  font-size:var(--md-type-label-small-size);font-weight:800}
.agent-mini-name{overflow:hidden;white-space:nowrap;text-overflow:ellipsis;
  font-size:var(--md-type-label-medium-size);font-weight:700;color:var(--md-sys-color-on-surface)}
.agent-mini-desc{overflow:hidden;white-space:nowrap;text-overflow:ellipsis;font-size:var(--md-type-label-small-size);
  color:var(--md-sys-color-on-surface-faint)}
.mod-group{margin-bottom:15px;break-inside:avoid}
.mod-title{margin-bottom:var(--md-space-2);padding-left:7px;
  border-left:3px solid var(--md-sys-color-primary);font-size:var(--md-type-label-medium-size);
  font-weight:800;letter-spacing:.05em;color:var(--md-sys-color-on-surface-variant);
  text-transform:uppercase}
.chip-box,.chip-container{display:flex;flex-wrap:wrap;gap:7px}
.chip{display:flex;align-items:center;flex-wrap:wrap;gap:var(--md-space-1);padding:5px 9px;
  border:1px solid var(--md-sys-color-outline-variant);border-radius:var(--md-shape-s);
  background:var(--md-sys-color-surface);font-size:var(--md-type-label-medium-size);
  color:var(--md-sys-color-on-surface-variant)}
.chip-idx{margin-right:7px;padding:1px 5px;border-radius:var(--md-shape-xs);
  background:var(--md-sys-color-surface-container);
  color:var(--md-sys-color-on-surface-faint);font-family:var(--md-font-mono);
  font-size:var(--md-type-label-small-size);font-weight:700}
.chip-name{font-weight:500}
.chip-bad,.chip-badge{margin-left:7px;padding:1px 6px;border-radius:var(--md-shape-full);
  background:var(--md-sys-color-tertiary-container);color:var(--md-sys-color-on-tertiary-container);
  font-size:var(--md-type-label-small-size);font-weight:700}
.provider-section{margin-bottom:18px;break-inside:avoid}
.provider-title{margin-bottom:var(--md-space-2);padding-left:6px;
  border-left:3px solid var(--md-sys-color-outline);font-size:var(--md-type-label-medium-size);font-weight:800;
  color:var(--md-sys-color-on-surface-variant)}
.head,.agent-mini,.chip,.trace-name{min-width:0;overflow-wrap:anywhere}
";

#[cfg(test)]
mod tests {
    use super::*;

    fn html_of(markdown: &str) -> String {
        build_html(&Card {
            title: "t",
            markdown,
            sources: &[],
            figures: &figures::Figures::default(),
            footer: None,
        })
    }

    #[test]
    fn formulas_become_mathml_and_bring_their_font() {
        let html = html_of("根是 \\(x_1 = \\frac{-b}{2a}\\)，\n\n\\[\\sum_{k=1}^n k\\]");
        assert!(html.contains("<math"), "{html}");
        assert!(html.contains("display=\"block\""));
        assert!(html.contains("Acumen Math"));
        // 下标不再被当成强调吃掉。
        assert!(!html.contains("<em>"));
        // 没有公式的卡片不背字体。
        assert!(!html_of("普通回复").contains("Acumen Math"));
    }

    #[test]
    fn long_markdown_splits_on_block_boundaries_and_keeps_fences_closed() {
        let short = "# 标题\n\n短正文。";
        assert_eq!(split_markdown(short, 5200).len(), 1);

        let mut long = String::new();
        for i in 0..60 {
            long.push_str(&format!("## 第 {i} 节\n\n{}\n\n", "内容".repeat(60)));
        }
        let pages = split_markdown(&long, 5200);
        assert!(pages.len() > 1, "长文应分页");
        assert!(pages.iter().all(|page| block_weight(page) <= 5200), "{}", pages.iter().map(|p| block_weight(p)).max().unwrap());
        for heading in 0..60 {
            let needle = format!("## 第 {heading} 节");
            assert!(pages.iter().any(|page| page.contains(&needle)), "第 {heading} 节不能丢");
        }

        let code = format!("```rust\n{}\n```", (0..200).map(|i| format!("let value_{i} = {i};")).collect::<Vec<_>>().join("\n"));
        let pages = split_markdown(&format!("前言\n\n{code}\n\n后记"), 1200);
        assert!(pages.len() > 1);
        for page in &pages {
            let fences = page.matches("```").count();
            assert_eq!(fences % 2, 0, "代码围栏必须成对：{page}");
        }
        assert!(pages.iter().any(|page| page.contains("let value_0")));
        assert!(pages.iter().any(|page| page.contains("let value_199")));
    }
}
