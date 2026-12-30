//! 排版零容忍审计：把「不重叠、不越界、字号不低于下限、行宽不超栏」
//! 变成可程序化验证的不变量。每张夹具卡片都必须零违规。

use super::paint::{Bounds, OpKind, Page};
use super::tokens::{CONTENT_W, CONTENT_X, SHOT_PAD};

#[derive(Clone, Debug)]
pub struct Violation {
    pub rule: &'static str,
    pub detail: String,
}

pub fn audit_page(page: &Page) -> Vec<Violation> {
    let mut out: Vec<Violation> = Vec::new();
    let mut push = |rule: &'static str, detail: String| {
        if out.len() < 24 {
            out.push(Violation { rule, detail });
        }
    };
    let content_left = CONTENT_X;
    let content_right = CONTENT_X + CONTENT_W;
    let top_limit = SHOT_PAD;
    let bottom_limit = page.height - SHOT_PAD;

    let mut text_boxes: Vec<(Bounds, String)> = Vec::new();
    for op in &page.ops {
        let b = op.bbox();
        if b.x0 < -0.51 || b.y0 < -0.51 || b.x1 > page.width + 0.51 || b.y1 > page.height + 0.51 {
            push("out-of-page", format!("{:?} {:?}", op.tag, b));
        }
        if let OpKind::Text(t) = &op.kind {
            // 栏宽与安全边距
            if b.x0 < content_left - 0.51 || b.x1 > content_right + 0.51 {
                push(
                    "text-out-of-column",
                    format!("class={} x=[{:.1},{:.1}]", t.class, b.x0, b.x1),
                );
            }
            if b.y0 < top_limit - 0.51 || b.y1 > bottom_limit + 0.51 {
                push(
                    "text-out-of-safe-area",
                    format!("class={} y=[{:.1},{:.1}] page_h={:.1}", t.class, b.y0, b.y1, page.height),
                );
            }
            for run in &t.runs {
                if run.size < 10.0 {
                    push("tiny-text", format!("class={} size={:.2}", t.class, run.size));
                }
            }
            let snippet: String = t
                .runs
                .iter()
                .flat_map(|r| r.glyphs.iter())
                .take(8)
                .map(|g| g.emoji.clone().unwrap_or_else(|| "·".into()))
                .collect();
            text_boxes.push((b, format!("{} {}", t.class, snippet)));
        }
    }
    // 文本行盒两两不重叠
    for i in 0..text_boxes.len() {
        for j in i + 1..text_boxes.len() {
            let a = &text_boxes[i];
            let b = &text_boxes[j];
            let area = a.0.intersect_area(&b.0);
            if area > 0.6 {
                push(
                    "text-overlap",
                    format!("area={:.1} [{}] × [{}]", area, a.1, b.1),
                );
            }
        }
    }
    out
}
