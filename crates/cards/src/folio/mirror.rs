//! 排版 IR → HTML 镜像（设计舞台 / 离屏验收 / 可交互预览）。
//!
//! 与原生光栅共享同一份 `Page`/`Op` 几何：位置、换行、颜色、圆角切角全部来自
//! 布局结果，因此镜像不是「另一套实现」，而是同一设计系统的可交互投影；
//! 同时保留语义类（brand-name 等）供无障碍与验收脚本读取。

use super::paint::{OpKind, Page, ShapeOp, Tag};
use super::tokens::{Palette, Role};

pub struct MirrorOpts<'a> {
    pub dark: bool,
    /// 隐藏的诊断分类（display:none，仅 DOM 诊断用）
    pub kicker_en: &'a str,
    /// 是否附加「墨迹落纸」入场动画（舞台模式）
    pub animate: bool,
}

const KAPPA: f32 = 0.552_284_8;

fn svg_num(v: f32) -> String {
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 0.005 {
        format!("{}", r.round() as i64)
    } else {
        let s = format!("{r:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn svg_path(s: &ShapeOp) -> String {
    let (x, y, w, h) = (s.x, s.y, s.w, s.h);
    let [tl, tr, br, bl] = s.radii;
    let maxr = (w.min(h) / 2.0).max(0.0);
    let tl = tl.clamp(0.0, maxr);
    let tr = tr.clamp(0.0, maxr);
    let (br, cut) = if s.cut_br > 0.0 {
        (0.0, s.cut_br.min(w.min(h)))
    } else {
        (br.clamp(0.0, maxr), 0.0)
    };
    let bl = bl.clamp(0.0, maxr);
    let mut d = String::new();
    let m = |x: f32, y: f32, d: &mut String| {
        d.push('M');
        d.push_str(&svg_num(x));
        d.push(' ');
        d.push_str(&svg_num(y));
        d.push(' ');
    };
    let l = |x: f32, y: f32, d: &mut String| {
        d.push('L');
        d.push_str(&svg_num(x));
        d.push(' ');
        d.push_str(&svg_num(y));
        d.push(' ');
    };
    let c = |x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32, d: &mut String| {
        d.push('C');
        for v in [x1, y1, x2, y2, x, y] {
            d.push_str(&svg_num(v));
            d.push(' ');
        }
    };
    m(x + tl, y, &mut d);
    l(x + w - tr, y, &mut d);
    if tr > 0.0 {
        let k = tr * KAPPA;
        c(x + w - tr + k, y, x + w, y + tr - k, x + w, y + tr, &mut d);
    }
    if cut > 0.0 {
        l(x + w, y + h - cut, &mut d);
        l(x + w - cut, y + h, &mut d);
    } else {
        l(x + w, y + h - br, &mut d);
        if br > 0.0 {
            let k = br * KAPPA;
            c(x + w, y + h - br + k, x + w - br + k, y + h, x + w - br, y + h, &mut d);
        }
    }
    l(x + bl, y + h, &mut d);
    if bl > 0.0 {
        let k = bl * KAPPA;
        c(x + bl - k, y + h, x, y + h - bl + k, x, y + h - bl, &mut d);
    }
    l(x, y + tl, &mut d);
    if tl > 0.0 {
        let k = tl * KAPPA;
        c(x, y + tl - k, x + tl - k, y, x + tl, y, &mut d);
    }
    d.push('Z');
    d
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn font_stack(role: Role) -> &'static str {
    match role {
        Role::Sans => "'Noto Sans CJK SC','Noto Sans SC','Source Han Sans SC','PingFang SC','Microsoft YaHei',sans-serif",
        Role::Serif => "'Noto Serif CJK SC','Noto Serif SC','Source Han Serif SC','Songti SC',serif",
        Role::Mono => "'JetBrains Mono','DejaVu Sans Mono','Droid Sans Mono',monospace",
    }
}

/// 卡片片段 CSS（舞台与单卡镜像共用）。
pub fn mirror_css(pal: &Palette) -> String {
    format!(
        "html,body{{margin:0;padding:0;background:{paper};}}body{{width:480px;-webkit-font-smoothing:antialiased;text-rendering:optimizeLegibility;}}*{{box-sizing:border-box;}}.folio{{position:relative;width:480px;background:{paper};overflow:hidden;}}.folio .op{{position:absolute;}}.folio svg{{display:block;overflow:visible;}}.folio .t{{white-space:nowrap;margin:0;}}.folio .brand-tile{{width:100%;height:100%;}}.folio .ico svg{{width:100%;height:100%;}}.kicker-en{{display:none;}}",
        paper = pal.paper.css()
    )
}

/// 舞台动画 CSS（墨迹落纸：按纵向阅读带错峰上浮淡入；尊重减弱动效偏好）。
pub const STAGE_MOTION_CSS: &str = ".stage-canvas.anim [data-band]{animation:folio-rise .46s cubic-bezier(.2,.75,.25,1) both;animation-delay:calc(var(--band,0)*58ms + var(--k,0)*9ms);}@keyframes folio-rise{from{opacity:0;transform:translateY(8px);}to{opacity:1;transform:none;}}@media (prefers-reduced-motion:reduce){.stage-canvas.anim [data-band]{animation:none !important;}}";

/// 生成卡片本体片段：`<div class="card folio ...">…</div>`（不含 html/body 外壳）。
pub fn card_fragment(page: &Page, _pal: &Palette, opts: &MirrorOpts) -> String {
    let mut out = String::with_capacity(32 * 1024);
    let dark_cls = if opts.dark { "dark" } else { "" };
    let content_top = super::tokens::SHOT_PAD + super::tokens::PAD_TOP;
    out.push_str(&format!(
        "<div class=\"card folio {dark_cls}\" data-height=\"{}\" style=\"height:{}px\">",
        svg_num(page.height),
        svg_num(page.height)
    ));
    out.push_str(crate::brand_defs());
    let mut band_counter = 0u16;
    let mut last_band = u16::MAX;
    for op in &page.ops {
        if op.tag == Tag::Shadow {
            continue;
        }
        let b = op.bbox();
        let (band_attr, band_vars) = if opts.animate {
            let raw = ((b.y0 - content_top + 8.0) / 128.0).floor();
            let band = raw.clamp(0.0, 9.0) as u16;
            if band != last_band {
                band_counter = 0;
                last_band = band;
            }
            let k = band_counter.min(15);
            band_counter += 1;
            (
                format!(" data-band=\"{band}\""),
                format!("--band:{band};--k:{k};"),
            )
        } else {
            (String::new(), String::new())
        };
        match &op.kind {
            OpKind::Shape(s) => {
                let d = svg_path(s);
                let vw = s.w.max(1.0);
                let vh = s.h.max(1.0);
                out.push_str(&format!(
                    "<svg class=\"op s\" style=\"left:{}px;top:{}px\" width=\"{}\" height=\"{}\" viewBox=\"{} {} {} {}\"{}><path d=\"{}\" fill=\"{}\"",
                    svg_num(s.x),
                    svg_num(s.y),
                    svg_num(vw),
                    svg_num(vh),
                    svg_num(s.x),
                    svg_num(s.y),
                    svg_num(vw),
                    svg_num(vh),
                    band_attr,
                    d,
                    s.fill.map(|c| c.css()).unwrap_or_else(|| "none".into())
                ));
                if let Some(st) = s.stroke {
                    out.push_str(&format!(
                        " stroke=\"{}\" stroke-width=\"{}\" stroke-linejoin=\"round\"",
                        st.color.css(),
                        svg_num(st.width)
                    ));
                    if let Some((a, b)) = s.dash {
                        out.push_str(&format!(" stroke-dasharray=\"{} {}\"", svg_num(a), svg_num(b)));
                    }
                }
                out.push_str("/></svg>");
            }
            OpKind::Text(t) => {
                for run in &t.runs {
                    let top = t.line_box.y0;
                    let lh = t.line_box.height();
                    out.push_str("<div class=\"op t");
                    if !t.class.is_empty() {
                        out.push(' ');
                        out.push_str(t.class);
                    }
                    out.push('"');
                    out.push_str(&band_attr);
                    let mut style = format!(
                        "{band_vars}left:{}px;top:{}px;height:{}px;line-height:{}px;font-family:{};font-size:{}px;font-weight:{};color:{};white-space:pre;",
                        svg_num(run.x0),
                        svg_num(top),
                        svg_num(lh),
                        svg_num(lh),
                        font_stack(run.role),
                        svg_num(run.size),
                        run.weight,
                        run.color.css()
                    );
                    if run.underline {
                        style.push_str("text-decoration:underline;text-underline-offset:2px;");
                    }
                    if run.strike {
                        style.push_str("text-decoration:line-through;");
                    }
                    out.push_str(" style=\"");
                    out.push_str(&style);
                    out.push_str("\">");
                    out.push_str(&esc(&run.text));
                    out.push_str("</div>");
                }
            }
            OpKind::Icon { x, y, size, name, color, .. } => {
                out.push_str(&format!(
                    "<span class=\"op ico\" style=\"{band_vars}left:{}px;top:{}px;width:{}px;height:{}px;color:{}\"{}>{}</span>",
                    svg_num(*x),
                    svg_num(*y),
                    svg_num(*size),
                    svg_num(*size),
                    color.css(),
                    band_attr,
                    crate::icon(name)
                ));
            }
            OpKind::Brand { x, y, size } => {
                out.push_str(&format!(
                    "<span class=\"op brand\" style=\"{band_vars}left:{}px;top:{}px;width:{}px;height:{}px\"{}>{}</span>",
                    svg_num(*x),
                    svg_num(*y),
                    svg_num(*size),
                    svg_num(*size),
                    band_attr,
                    crate::brand_tile("brand-tile")
                ));
            }
            OpKind::Shadow { .. } => {}
        }
    }
    out.push_str(&format!(
        "<span class=\"kicker-en\">{}</span></div>",
        esc(opts.kicker_en)
    ));
    out
}

/// 生成完整独立 HTML 文档（480 版心，绝对定位，与原生 PNG 同几何）。
pub fn page_html(page: &Page, pal: &Palette, opts: &MirrorOpts) -> String {
    let mut out = String::with_capacity(40 * 1024);
    let dark_cls = if opts.dark { "dark" } else { "" };
    out.push_str("<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=480\"><title>知微</title><style>");
    out.push_str(&mirror_css(pal));
    if opts.animate {
        out.push_str(STAGE_MOTION_CSS);
    }
    out.push_str("</style></head><body class=\"");
    out.push_str(dark_cls);
    out.push_str("\"><div class=\"shot\">");
    out.push_str(&card_fragment(page, pal, opts));
    out.push_str("</div></body></html>");
    out
}
