//! Markdown → Folio Ops 渲染器（标题、列表、引用、代码板、表格、分隔线）。

use super::kit::{inline_spans, inline_spans_role, Doc, TextStyle};
use super::md::{highlight_line, parse_markdown, Inline, MdAlign, MdBlock, Tok};
use super::paint::{ShapeOp, StrokeStyle, Tag};
use super::text::{self, Align, Line, StyledSpan};
use super::tokens::*;

#[derive(Clone, Copy, Debug)]
pub struct MdStyle {
    pub base: f32,
    pub lh: f32,
    pub ink: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub accent_strong: Rgba,
    pub code_fg: Rgba,
    pub code_bg: Rgba,
    pub quote_bg: Rgba,
    pub quote_bar: Rgba,
    pub rule: Rgba,
    /// 紧凑模式（时间线气泡内）
    pub compact: bool,
    /// 行内代码芯片底色（普通正文用 accent_soft；气泡内可覆写）
    pub chip_bg: Rgba,
}

impl MdStyle {
    pub fn from_pal(pal: &Palette, base: f32, lh: f32) -> Self {
        Self {
            base,
            lh,
            ink: pal.ink,
            muted: pal.ink_muted,
            accent: pal.accent,
            accent_strong: pal.accent_strong,
            code_fg: pal.accent_strong,
            code_bg: pal.accent_soft,
            quote_bg: pal.accent_soft,
            quote_bar: pal.accent,
            rule: pal.hairline,
            compact: false,
            chip_bg: pal.accent_soft,
        }
    }

    pub fn on_tint(pal: &Palette, base: f32, lh: f32) -> Self {
        Self {
            base,
            lh,
            ink: pal.on_accent_tint,
            muted: pal.on_accent_tint,
            accent: pal.on_accent_tint,
            accent_strong: pal.on_accent_tint,
            code_fg: pal.on_accent_tint,
            code_bg: pal.accent_tint,
            quote_bg: pal.sheet.with_a(150),
            quote_bar: pal.on_accent_tint,
            rule: pal.accent_line,
            compact: true,
            chip_bg: pal.sheet.with_a(160),
        }
    }
}

fn styled_inline(doc: &Doc, st: &MdStyle, inlines: &[Inline], size: f32, weight: u16, role: Role, color: Rgba) -> Vec<StyledSpan> {
    let _ = doc;
    inline_spans_role(inlines, role, size, weight, color, st.accent_strong, st.code_fg, st.code_bg)
}

/// 解析并渲染 Markdown 文本，返回占用高度。
pub fn render_markdown(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    text: &str,
    st: &MdStyle,
    reveal: u16,
) -> f32 {
    let blocks = parse_markdown(text);
    render_blocks(doc, x, y, width, &blocks, st, reveal)
}

pub fn render_blocks(
    doc: &mut Doc,
    x: f32,
    y0: f32,
    width: f32,
    blocks: &[MdBlock],
    st: &MdStyle,
    reveal: u16,
) -> f32 {
    let pal = doc.pal;
    let mut y = y0;
    let mut first = true;
    let gap_scale = if st.compact { 0.78 } else { 1.0 };
    for b in blocks {
        match b {
            MdBlock::Heading { level, inlines } => match level {
                2 => {
                    if !first {
                        y += 14.0 * gap_scale;
                    }
                    let size = st.base + 5.5;
                    let lh = size * 1.34;
                    let spans = styled_inline(doc, st, inlines, size, 800, doc.display, st.ink);
                    let h = doc.paragraph(Tag::Content, x, y, width, &spans, lh, Align::Left, "md-h2", st.chip_bg, reveal);
                    y += h + 5.0;
                    doc.hline(Tag::Content, x, x + width, y, st.rule);
                    y += 1.0 + 10.0 * gap_scale;
                }
                3 => {
                    if !first {
                        y += 13.0 * gap_scale;
                    }
                    let size = st.base + 1.5;
                    let lh = size * 1.4;
                    let spans = styled_inline(doc, st, inlines, size, 800, Role::Sans, st.ink);
                    let h = doc.paragraph(Tag::Content, x, y, width, &spans, lh, Align::Left, "md-h3", st.chip_bg, reveal);
                    y += h + 5.0 * gap_scale;
                }
                _ => {
                    if !first {
                        y += 11.0 * gap_scale;
                    }
                    let size = st.base - 0.5;
                    let lh = size * 1.45;
                    let spans = styled_inline(doc, st, inlines, size, 800, Role::Sans, st.ink);
                    let h = doc.paragraph(Tag::Content, x, y, width, &spans, lh, Align::Left, "md-h4", st.chip_bg, reveal);
                    y += h + 4.0 * gap_scale;
                }
            },
            MdBlock::Paragraph { inlines } => {
                if !first {
                    y += 0.0;
                }
                let spans = styled_inline(doc, st, inlines, st.base, 400, Role::Sans, st.ink);
                let h = doc.paragraph(Tag::Content, x, y, width, &spans, st.lh, Align::Left, "md-p", st.chip_bg, reveal);
                y += h + 10.0 * gap_scale;
                first = false;
                continue;
            }
            MdBlock::List { ordered, start, items } => {
                let lh = st.lh - 1.2;
                let mut n = *start;
                for item in items {
                    let indent = if item.depth > 0 { 17.0 } else { 0.0 };
                    let is_task = item.checked.is_some();
                    let col = if is_task {
                        19.0
                    } else if *ordered {
                        23.0
                    } else {
                        15.0
                    };
                    let tx = x + indent + col;
                    let tw = width - indent - col;
                    let spans = styled_inline(doc, st, &item.inlines, st.base, 400, Role::Sans, st.ink);
                    let lines = doc.layout(&spans, tw, lh, Align::Left);
                    let h = lines.len() as f32 * lh;
                    let first_base = y + lines.first().map(|l| l.baseline).unwrap_or(lh * 0.78);
                    if let Some(checked) = item.checked {
                        let bx = x + indent + 1.0;
                        let by = first_base - 10.5;
                        if checked {
                            doc.shape(Tag::Content, ShapeOp::round(bx, by, 12.5, 12.5, 3.0, st.accent));
                            doc.icon(Tag::Content, bx + 1.5, by + 1.5, 9.5, "check", pal.on_accent, 2.2);
                        } else {
                            doc.shape(
                                Tag::Content,
                                ShapeOp {
                                    x: bx,
                                    y: by,
                                    w: 12.5,
                                    h: 12.5,
                                    radii: [3.0; 4],
                                    cut_br: 0.0,
                                    fill: None,
                                    stroke: Some(StrokeStyle {
                                        width: 1.4,
                                        color: st.muted,
                                    }),
                                    dash: None,
                                },
                            );
                        }
                    } else if *ordered {
                        let stn = TextStyle::new(Role::Mono, 12.0, 700, st.accent_strong);
                        let num = format!("{n}.");
                        let nw = doc.measure_style(&stn, &num);
                        doc.text_baseline(Tag::Content, x + indent + 20.0 - nw, first_base, &num, &stn, "md-ol", reveal);
                        n += 1;
                    } else {
                        let cx = x + indent + 5.5;
                        let cy = first_base - 4.4;
                        if item.depth == 0 {
                            doc.shape(Tag::Content, ShapeOp::round(cx - 2.2, cy - 2.2, 4.4, 4.4, 2.2, st.accent));
                        } else {
                            doc.shape(
                                Tag::Content,
                                ShapeOp {
                                    x: cx - 2.3,
                                    y: cy - 2.3,
                                    w: 4.6,
                                    h: 4.6,
                                    radii: [2.3; 4],
                                    cut_br: 0.0,
                                    fill: None,
                                    stroke: Some(StrokeStyle {
                                        width: 1.3,
                                        color: st.accent,
                                    }),
                                    dash: None,
                                },
                            );
                        }
                    }
                    doc.emit_lines(&lines, tx, y, Tag::Content, "md-li", st.chip_bg, reveal);
                    y += h + 4.5 * gap_scale;
                }
                y += 5.5 * gap_scale;
            }
            MdBlock::Quote { inlines } => {
                if !first {
                    y += 9.0 * gap_scale;
                }
                let size = st.base - 0.5;
                let lh = st.lh - 1.5;
                let px = x + 15.0;
                let pw = width - 15.0 - 13.0;
                let spans = styled_inline(doc, st, inlines, size, 400, Role::Sans, st.ink);
                let lines = doc.layout(&spans, pw, lh, Align::Left);
                let th = lines.len().max(1) as f32 * lh;
                let h = th + 10.0 + 11.0;
                doc.shape(
                    Tag::Content,
                    ShapeOp {
                        x,
                        y,
                        w: width,
                        h,
                        radii: [12.0, 12.0, 4.0, 12.0],
                        cut_br: 0.0,
                        fill: Some(st.quote_bg),
                        stroke: None,
                        dash: None,
                    },
                );
                doc.shape(Tag::Content, ShapeOp::round(x + 8.0, y + 10.0, 3.0, h - 20.0, 1.5, st.quote_bar));
                doc.emit_lines(&lines, px, y + 10.0, Tag::Content, "md-quote", st.chip_bg, reveal);
                y += h + 11.0 * gap_scale;
            }
            MdBlock::Code { lang, code } => {
                if !first {
                    y += 10.0 * gap_scale;
                }
                y += render_code_plate(doc, x, y, width, lang, code, reveal);
                y += 12.0 * gap_scale;
            }
            MdBlock::Table { aligns, head, rows } => {
                if !first {
                    y += 10.0 * gap_scale;
                }
                y += render_table(doc, x, y, width, aligns, head, rows, st, reveal);
                y += 12.0 * gap_scale;
            }
            MdBlock::Rule => {
                y += 12.0;
                doc.hline(Tag::Content, x, x + width, y, st.rule);
                y += 1.0 + 12.0;
            }
        }
        first = false;
    }
    y - y0
}

fn tok_color(tok: Tok, pal: &Palette) -> Rgba {
    match tok {
        Tok::Plain => pal.inverse_ink,
        Tok::Keyword => pal.code_kw,
        Tok::Key => pal.code_kw,
        Tok::Str => pal.code_str,
        Tok::Num => pal.code_num,
        Tok::Com => pal.code_com,
        Tok::Punct => pal.code_punct,
    }
}

/// 代码板：夜墨底板 + 语言栏 + 轻量语法高亮 + 预排换行。
fn render_code_plate(doc: &mut Doc, x: f32, y: f32, width: f32, lang: &str, code: &str, reveal: u16) -> f32 {
    let pal = doc.pal;
    let header_h = 26.0;
    let code_size = 13.0;
    let code_lh = 21.8;
    let pad_x = 13.0;
    let inner_w = width - pad_x * 2.0;
    let raw_lines: Vec<&str> = if code.is_empty() {
        vec![""]
    } else {
        code.split('\n').collect()
    };
    // 预排每行
    let mut all_lines: Vec<(f32, Vec<Line>)> = Vec::new();
    let mut total_display = 0usize;
    for raw in &raw_lines {
        let toks = highlight_line(lang, raw);
        let mut spans: Vec<StyledSpan> = Vec::new();
        for (t, s) in toks {
            let mut sp = StyledSpan::new(s, Role::Mono, code_size, 400, tok_color(t, &pal));
            sp.letter_spacing = 0.0;
            spans.push(sp);
        }
        if spans.is_empty() {
            spans.push(StyledSpan::new("", Role::Mono, code_size, 400, pal.inverse_ink));
        }
        let lines = text::layout_rich_opt(doc.book, &spans, inner_w, code_lh, Align::Left, true);
        total_display += lines.len().max(1);
        all_lines.push((0.0, lines));
    }
    let body_pad_top = 10.0;
    let body_pad_bottom = 11.0;
    let body_h = total_display as f32 * code_lh;
    let h = header_h + 1.0 + body_pad_top + body_h + body_pad_bottom;
    doc.shape(
        Tag::Content,
        ShapeOp {
            x,
            y,
            w: width,
            h,
            radii: [12.0; 4],
            cut_br: 0.0,
            fill: Some(pal.inverse),
            stroke: Some(StrokeStyle {
                width: 1.0,
                color: pal.inverse_line,
            }),
            dash: None,
        },
    );
    // 语言栏
    let label = if lang.trim().is_empty() {
        "CODE".to_string()
    } else {
        lang.trim().to_ascii_uppercase()
    };
    let label_st = TextStyle::new(Role::Mono, fs::MONO_LABEL, 700, pal.code_lang).ls(1.0);
    doc.text_baseline(Tag::Content, x + pad_x, y + 17.0, &label, &label_st, "code-lang", reveal);
    let cnt_st = TextStyle::new(Role::Sans, fs::MICRO_XS, 600, pal.inverse_faint);
    let cnt = format!("{} 行", raw_lines.len());
    doc.text_right(Tag::Content, x + width - pad_x, y + 17.0, &cnt, &cnt_st, "code-count", reveal);
    doc.hline(Tag::Content, x + 1.0, x + width - 1.0, y + header_h, pal.inverse_line);
    // 代码正文
    let mut cy = y + header_h + 1.0 + body_pad_top;
    for (_, lines) in &all_lines {
        doc.emit_lines(lines, x + pad_x, cy, Tag::Content, "code-line", pal.inverse_soft_chip(), reveal);
        cy += lines.len().max(1) as f32 * code_lh;
    }
    h
}

trait InverseSoftChip {
    fn inverse_soft_chip(&self) -> Rgba;
}
impl InverseSoftChip for Palette {
    fn inverse_soft_chip(&self) -> Rgba {
        // 代码板内行内代码芯片（若代码行里出现反引号原样文本不触发 chip，保留同色背景）
        self.inverse_line
    }
}

fn measure_inlines(doc: &Doc, st: &MdStyle, inlines: &[Inline], size: f32, weight: u16) -> f32 {
    let spans = styled_inline(doc, st, inlines, size, weight, Role::Sans, st.ink);
    let line = text::layout_rich(doc.book, &spans, 100_000.0, size * 1.5, Align::Left);
    line.first().map(|l| l.width).unwrap_or(0.0)
}

#[allow(clippy::too_many_arguments)]
fn render_table(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    aligns: &[MdAlign],
    head: &[Vec<Inline>],
    rows: &[Vec<Vec<Inline>>],
    st: &MdStyle,
    reveal: u16,
) -> f32 {
    let pal = doc.pal;
    let ncols = aligns.len().max(head.len()).max(1);
    let pad_x = 10.0;
    let pad_y = 8.0;
    let head_size = 12.5;
    let body_size = 13.0;
    let head_lh = head_size * 1.45;
    let body_lh = body_size * 1.55;
    // 各列自然宽度
    let mut nat = vec![44.0f32; ncols];
    for (c, cell) in head.iter().enumerate() {
        if c < ncols {
            nat[c] = nat[c].max(measure_inlines(doc, st, cell, head_size, 750) + pad_x * 2.0);
        }
    }
    for row in rows {
        for (c, cell) in row.iter().enumerate() {
            if c < ncols {
                nat[c] = nat[c].max(measure_inlines(doc, st, cell, body_size, 400) + pad_x * 2.0);
            }
        }
    }
    let total: f32 = nat.iter().sum();
    let mut widths: Vec<f32> = nat
        .iter()
        .map(|w| (w * width / total.max(1.0)).max(42.0).min(width))
        .collect();
    let sum: f32 = widths.iter().sum();
    for w in widths.iter_mut() {
        *w = *w * width / sum.max(1.0);
    }
    let col_align = |c: usize| -> Align {
        match aligns.get(c).copied().unwrap_or(MdAlign::Left) {
            MdAlign::Left => Align::Left,
            MdAlign::Center => Align::Center,
            MdAlign::Right => Align::Right,
        }
    };
    // 预排表头
    let head_spans: Vec<Vec<StyledSpan>> = (0..ncols)
        .map(|c| {
            let inl = head.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            styled_inline(doc, st, inl, head_size, 750, Role::Sans, st.muted)
        })
        .collect();
    let head_lines: Vec<Vec<Line>> = (0..ncols)
        .map(|c| doc.layout(&head_spans[c], widths[c] - pad_x * 2.0, head_lh, col_align(c)))
        .collect();
    let head_h = head_lines
        .iter()
        .map(|l| l.len().max(1))
        .max()
        .unwrap_or(1) as f32
        * head_lh
        + pad_y * 2.0;
    // 预排表体
    let mut body_cells: Vec<Vec<Vec<Line>>> = Vec::new();
    let mut body_row_h: Vec<f32> = Vec::new();
    for row in rows {
        let mut row_cells = Vec::with_capacity(ncols);
        let mut max_lines = 1usize;
        for c in 0..ncols {
            let inl = row.get(c).map(|v| v.as_slice()).unwrap_or(&[]);
            let spans = styled_inline(doc, st, inl, body_size, 400, Role::Sans, st.ink);
            let lines = doc.layout(&spans, widths[c] - pad_x * 2.0, body_lh, col_align(c));
            max_lines = max_lines.max(lines.len().max(1));
            row_cells.push(lines);
        }
        body_row_h.push(max_lines as f32 * body_lh + pad_y * 2.0);
        body_cells.push(row_cells);
    }
    let total_h = head_h + body_row_h.iter().sum::<f32>();
    // 容器底 + 表头底
    doc.shape(Tag::Content, ShapeOp::round(x, y, width, total_h, 12.0, pal.sheet));
    doc.shape(
        Tag::Content,
        ShapeOp {
            x: x + 1.0,
            y: y + 1.0,
            w: width - 2.0,
            h: head_h - 1.0,
            radii: [11.0, 11.0, 0.0, 0.0],
            cut_br: 0.0,
            fill: Some(pal.well_strong),
            stroke: None,
            dash: None,
        },
    );
    // 列分隔线
    let mut cx_edge = x;
    for (c, w) in widths.iter().enumerate() {
        if c > 0 {
            doc.vline(Tag::Content, cx_edge, y + 1.0, y + total_h - 1.0, pal.hairline_soft);
        }
        cx_edge += *w;
    }
    // 表头文字
    let mut cx = x;
    for c in 0..ncols {
        let lh = head_lh;
        let lines = &head_lines[c];
        let th = lines.len().max(1) as f32 * lh;
        let ty = y + (head_h - th) / 2.0;
        doc.emit_lines(lines, cx + pad_x, ty, Tag::Content, "tbl-th", pal.well_strong, reveal);
        cx += widths[c];
    }
    doc.hline(Tag::Content, x + 1.0, x + width - 1.0, y + head_h, pal.hairline);
    // 表体
    let mut ry = y + head_h;
    for (ri, row_cells) in body_cells.iter().enumerate() {
        let rh = body_row_h[ri];
        if ri > 0 {
            doc.hline(Tag::Content, x + 1.0, x + width - 1.0, ry, pal.hairline_soft);
        }
        let mut cx = x;
        for (c, lines) in row_cells.iter().enumerate() {
            let th = lines.len().max(1) as f32 * body_lh;
            let ty = ry + (rh - th) / 2.0;
            doc.emit_lines(lines, cx + pad_x, ty, Tag::Content, "tbl-td", pal.accent_soft, reveal);
            cx += widths[c];
        }
        ry += rh;
    }
    // 外框（覆盖在底色之上）
    doc.shape(
        Tag::Content,
        ShapeOp {
            x,
            y,
            w: width,
            h: total_h,
            radii: [12.0; 4],
            cut_br: 0.0,
            fill: None,
            stroke: Some(StrokeStyle {
                width: 1.0,
                color: pal.hairline,
            }),
            dash: None,
        },
    );
    total_h
}

/// 供 OAI 列表解析复用的内联样式映射。
pub fn inline_to_spans(inlines: &[Inline], st: &MdStyle, size: f32, weight: u16) -> Vec<StyledSpan> {
    inline_spans(inlines, size, weight, st.ink, st.accent_strong, st.code_fg, st.code_bg)
}
