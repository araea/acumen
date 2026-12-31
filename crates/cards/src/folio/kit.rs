//! Folio 组件工具箱：`Doc` 排版构建器 + 通用版块（仪表带 / 分节头 / 指令表 /
//! 芯片格 / 键值面板 / 提示块 / 空态 / 提示词板）。OAI 及后续插件只组合这些原语。

use super::md::Inline;
use super::paint::{AbsGlyph, Bounds, Op, OpKind, Page, ShapeOp, StrokeStyle, Tag, TextOp, TextRunOp};
use super::text::{self, Align, FontBook, ItemKind, Line, StyledSpan};
use super::tokens::*;

#[derive(Clone, Copy, Debug)]
pub struct TextStyle {
    pub role: Role,
    pub size: f32,
    pub weight: u16,
    pub color: Rgba,
    pub ls: f32,
}

impl TextStyle {
    pub fn new(role: Role, size: f32, weight: u16, color: Rgba) -> Self {
        Self {
            role,
            size,
            weight,
            color,
            ls: 0.0,
        }
    }
    pub fn ls(mut self, ls: f32) -> Self {
        self.ls = ls;
        self
    }
    pub fn to_span(&self, text: impl Into<String>) -> StyledSpan {
        let mut s = StyledSpan::new(text, self.role, self.size, self.weight, self.color);
        s.letter_spacing = self.ls;
        s
    }
}

pub struct Doc<'a> {
    pub book: &'a FontBook,
    pub pal: Palette,
    pub ops: Vec<Op>,
    pub warnings: Vec<String>,
    /// 展示字族：刊本默认宋体（衬线），可切换为无衬线做方案对比
    pub display: Role,
}

impl<'a> Doc<'a> {
    pub fn new(book: &'a FontBook, pal: Palette) -> Self {
        Self {
            book,
            pal,
            ops: Vec::new(),
            warnings: Vec::new(),
            display: Role::Serif,
        }
    }

    pub fn with_display(mut self, display: Role) -> Self {
        self.display = display;
        self
    }

    /// 同字体/同主题的临时文档（用于气泡等内容先量后画）。
    pub fn sub(&self) -> Doc<'a> {
        Doc {
            book: self.book,
            pal: self.pal,
            ops: Vec::new(),
            warnings: Vec::new(),
            display: self.display,
        }
    }

    pub fn push(&mut self, tag: Tag, kind: OpKind) {
        self.ops.push(Op { tag, kind });
    }

    pub fn shape(&mut self, tag: Tag, s: ShapeOp) {
        if s.w > 0.0 && s.h > 0.0 {
            self.push(tag, OpKind::Shape(s));
        }
    }

    /// 面板：填充 + 1px 发丝边。
    pub fn panel(&mut self, tag: Tag, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], fill: Rgba, border: Rgba) {
        self.shape(
            tag,
            ShapeOp {
                x,
                y,
                w,
                h,
                radii,
                cut_br: 0.0,
                fill: Some(fill),
                stroke: Some(StrokeStyle { width: 1.0, color: border }),
                dash: None,
            },
        );
    }

    pub fn hline(&mut self, tag: Tag, x0: f32, x1: f32, y: f32, color: Rgba) {
        if x1 > x0 {
            self.shape(tag, ShapeOp::fill(x0, y, x1 - x0, 1.0, color));
        }
    }

    pub fn vline(&mut self, tag: Tag, x: f32, y0: f32, y1: f32, color: Rgba) {
        if y1 > y0 {
            self.shape(tag, ShapeOp::fill(x, y0, 1.0, y1 - y0, color));
        }
    }

    pub fn icon(&mut self, tag: Tag, x: f32, y: f32, size: f32, name: &'static str, color: Rgba, stroke: f32) {
        self.push(
            tag,
            OpKind::Icon {
                x,
                y,
                size,
                name,
                color,
                stroke,
            },
        );
    }

    pub fn brand(&mut self, x: f32, y: f32, size: f32) {
        self.push(Tag::Chrome, OpKind::Brand { x, y, size });
    }

    pub fn measure(&self, role: Role, weight: u16, size: f32, ls: f32, text: &str) -> f32 {
        text::measure_line(self.book, role, weight, size, ls, text)
    }

    pub fn measure_style(&self, style: &TextStyle, text: &str) -> f32 {
        self.measure(style.role, style.weight, style.size, style.ls, text)
    }

    pub fn layout(&self, spans: &[StyledSpan], width: f32, lh: f32, align: Align) -> Vec<Line> {
        text::layout_rich(self.book, spans, width, lh, align)
    }

    /// 把行排版结果（相对坐标）落成绝对坐标的 Op（含行内代码芯片底）。
    pub fn emit_lines(
        &mut self,
        lines: &[Line],
        x: f32,
        y: f32,
        tag: Tag,
        class: &'static str,
        chip_bg: Rgba,
        reveal: u16,
    ) {
        for l in lines {
            let line_top = y + l.y;
            let base = y + l.baseline;
            let mut runs: Vec<TextRunOp> = Vec::new();
            for it in &l.items {
                let ax = x + it.x;
                if let ItemKind::Code { .. } = it.kind {
                    let h = it.size * 1.5;
                    let top = base - it.size * 1.1;
                    self.shape(
                        tag,
                        ShapeOp {
                            x: ax,
                            y: top,
                            w: it.width,
                            h,
                            radii: [5.0; 4],
                            cut_br: 0.0,
                            fill: Some(chip_bg),
                            stroke: None,
                            dash: None,
                        },
                    );
                }
                let glyphs: Vec<AbsGlyph> = it
                    .glyphs
                    .iter()
                    .map(|g| AbsGlyph {
                        x: ax + g.dx,
                        y: base + g.dy,
                        font: g.font,
                        gid: g.gid,
                        emoji: g.emoji.clone(),
                    })
                    .collect();
                if glyphs.is_empty() && !it.underline && !it.strike {
                    continue;
                }
                let x0 = ax;
                let x1 = ax + it.width;
                runs.push(TextRunOp {
                    color: it.color,
                    size: it.size,
                    role: it.role,
                    weight: it.weight,
                    underline: it.underline,
                    strike: it.strike,
                    x0,
                    x1,
                    glyphs,
                    text: it.text.clone(),
                });
            }
            if runs.is_empty() {
                continue;
            }
            let line_box = Bounds::new(
                x + l.x_off,
                line_top,
                x + l.x_off + l.width.max(1.0),
                line_top + l.height,
            );
            self.ops.push(Op {
                tag,
                kind: OpKind::Text(TextOp {
                    runs,
                    line_box,
                    class,
                    reveal,
                }),
            });
        }
    }

    /// 单行文本，基线定位；返回文本宽度。
    pub fn text_baseline(
        &mut self,
        tag: Tag,
        x: f32,
        baseline: f32,
        text: &str,
        style: &TextStyle,
        class: &'static str,
        reveal: u16,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let span = style.to_span(text);
        let lines = text::layout_rich(self.book, &[span], 100_000.0, style.size * 1.5, Align::Left);
        let Some(l) = lines.first() else { return 0.0 };
        let y = baseline - l.baseline;
        self.emit_lines(&lines, x, y, tag, class, self.pal.accent_soft, reveal);
        l.width
    }

    pub fn text_right(
        &mut self,
        tag: Tag,
        right: f32,
        baseline: f32,
        text: &str,
        style: &TextStyle,
        class: &'static str,
        reveal: u16,
    ) -> f32 {
        let w = self.measure_style(style, text);
        self.text_baseline(tag, right - w, baseline, text, style, class, reveal);
        w
    }

    pub fn text_center(
        &mut self,
        tag: Tag,
        cx: f32,
        baseline: f32,
        text: &str,
        style: &TextStyle,
        class: &'static str,
        reveal: u16,
    ) -> f32 {
        let w = self.measure_style(style, text);
        self.text_baseline(tag, cx - w / 2.0, baseline, text, style, class, reveal);
        w
    }

    /// 多行段落（支持行内样式），返回占用高度。
    pub fn paragraph(
        &mut self,
        tag: Tag,
        x: f32,
        y: f32,
        width: f32,
        spans: &[StyledSpan],
        lh: f32,
        align: Align,
        class: &'static str,
        chip_bg: Rgba,
        reveal: u16,
    ) -> f32 {
        if spans.iter().all(|s| s.text.trim().is_empty()) {
            return 0.0;
        }
        let lines = self.layout(spans, width, lh, align);
        let h = lines.len() as f32 * lh;
        self.emit_lines(&lines, x, y, tag, class, chip_bg, reveal);
        h
    }
}

/// 把内联模型（Markdown 解析结果）映射成 Folio 行内样式。
pub fn inline_spans(
    inlines: &[Inline],
    base: f32,
    base_weight: u16,
    ink: Rgba,
    accent_strong: Rgba,
    code_fg: Rgba,
    code_bg: Rgba,
) -> Vec<StyledSpan> {
    inline_spans_role(inlines, Role::Sans, base, base_weight, ink, accent_strong, code_fg, code_bg)
}

#[allow(clippy::too_many_arguments)]
pub fn inline_spans_role(
    inlines: &[Inline],
    role: Role,
    base: f32,
    base_weight: u16,
    ink: Rgba,
    accent_strong: Rgba,
    code_fg: Rgba,
    code_bg: Rgba,
) -> Vec<StyledSpan> {
    let _ = code_bg;
    let mut out: Vec<StyledSpan> = Vec::new();
    for inl in inlines {
        let weight = if inl.bold { 800u16 } else { base_weight };
        let mut sp = if inl.code {
            let mut s = StyledSpan::new(inl.text.clone(), Role::Mono, base, 700, code_fg);
            s.code = true;
            s
        } else {
            StyledSpan::new(inl.text.clone(), role, base, weight, ink)
        };
        if inl.link.is_some() {
            sp.color = accent_strong;
            sp.underline = true;
        }
        if inl.strike {
            sp.strike = true;
        }
        if inl.italic {
            sp.weight = sp.weight.max(500);
        }
        out.push(sp);
    }
    out
}

/// 估算单行文字宽度（无代码芯片），用于容器定高。
pub fn text_w(book: &FontBook, role: Role, weight: u16, size: f32, ls: f32, s: &str) -> f32 {
    text::measure_line(book, role, weight, size, ls, s)
}

/// 两行截断：超出 `max_lines` 时在末尾补省略号。
pub fn clamp_text(
    book: &FontBook,
    role: Role,
    weight: u16,
    size: f32,
    ls: f32,
    text: &str,
    width: f32,
    lh: f32,
    max_lines: usize,
) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut span = StyledSpan::new(flat.clone(), role, size, weight, Rgba::hex(0));
    span.letter_spacing = ls;
    let lines = text::layout_rich(book, &[span], width, lh, Align::Left);
    if lines.len() <= max_lines {
        return flat;
    }
    let chars: Vec<char> = flat.chars().collect();
    let mut k = chars.len();
    while k > 0 {
        k = k.saturating_sub(if k > 24 { 6 } else { 1 });
        let mut probe: String = chars[..k].iter().collect();
        probe.push('…');
        let mut span = StyledSpan::new(probe.clone(), role, size, weight, Rgba::hex(0));
        span.letter_spacing = ls;
        let lines = text::layout_rich(book, &[span], width, lh, Align::Left);
        if lines.len() <= max_lines {
            return probe;
        }
    }
    "…".to_string()
}

/// 内容区内的水平分隔线偏移与内边距常量。
pub const PAD_CELL_X: f32 = 12.0;

/// 通用分节标题：`01 · 标题 ————— 6 条`
pub fn section_head(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    index: Option<usize>,
    title: &str,
    count: Option<&str>,
    icon: Option<&'static str>,
    reveal: u16,
) -> f32 {
    let pal = doc.pal;
    let mut cx = x;
    let row_h = 26.0;
    // 卷号（朱砂）
    if let Some(n) = index {
        let idx = format!("{:02}", n);
        let st = TextStyle::new(Role::Mono, fs::MICRO_XS, 700, pal.seal).ls(0.06);
        let w = doc.text_baseline(Tag::Section, cx, y + 17.0, &idx, &st, "sec-index", reveal);
        cx += w + 8.0;
    }
    if let Some(ic) = icon {
        if !ic.is_empty() {
            doc.icon(Tag::Section, cx, y + 5.5, 15.0, ic, pal.accent_strong, 1.75);
            cx += 15.0 + 6.0;
        }
    }
    let title_style = TextStyle::new(doc.display, fs::SEC, 800, pal.ink).ls(if doc.display == Role::Serif { -0.005 } else { -0.01 });
    // 标题（单行，过长截断）
    let count_w = count
        .map(|c| {
            let st = TextStyle::new(Role::Sans, fs::MICRO, 700, pal.ink_muted);
            doc.measure_style(&st, c) + 16.0
        })
        .unwrap_or(0.0);
    let avail = (width - (cx - x) - if count.is_some() { count_w + 10.0 } else { 0.0 }).max(40.0);
    let title_text = if doc.measure_style(&title_style, title) > avail {
        text::truncate_line(doc.book, title_style.role, title_style.weight, title_style.size, title_style.ls, title, avail)
    } else {
        title.to_string()
    };
    let tw = doc.text_baseline(Tag::Section, cx, y + 18.0, &title_text, &title_style, "sec-title", reveal);
    // 标题与计数之间的发丝导线
    let rule_x0 = cx + tw + 10.0;
    let rule_x1 = x + width - count_w - 8.0;
    if rule_x1 > rule_x0 + 8.0 {
        doc.hline(Tag::Section, rule_x0, rule_x1, y + 13.0, pal.hairline);
    }
    if let Some(c) = count {
        let st = TextStyle::new(Role::Sans, fs::MICRO, 700, pal.ink_muted);
        let w = doc.measure_style(&st, c);
        let cw = w + 16.0;
        let pill_x = x + width - cw;
        doc.shape(Tag::Section, ShapeOp::round(pill_x, y + 4.0, cw, 19.0, r::FULL, pal.well_strong));
        doc.text_baseline(Tag::Section, pill_x + 8.0, y + 17.5, c, &st, "sec-count", reveal);
    }
    let _ = row_h;
    row_h
}

/// 仪表带：单容器 + 发丝分隔的读数条。
pub struct GaugeStat<'s> {
    pub label: &'s str,
    pub value: &'s str,
    pub mono: bool,
}

pub fn gauge(doc: &mut Doc, x: f32, y: f32, width: f32, stats: &[GaugeStat], reveal: u16) -> f32 {
    if stats.is_empty() {
        return 0.0;
    }
    let pal = doc.pal;
    let n = stats.len() as f32;
    let cell_w = width / n;
    let pad = 11.0;
    let label_lh = 14.0;
    let value_lh = 20.0;
    // 先量所有值行
    let mut value_lines: Vec<Vec<Line>> = Vec::new();
    let mut max_lines = 1usize;
    for s in stats {
        let st = if s.mono {
            TextStyle::new(Role::Mono, 13.0, 700, pal.accent_strong)
        } else {
            TextStyle::new(Role::Sans, 15.5, 800, pal.ink)
        };
        let span = st.to_span(s.value);
        let lines = text::layout_rich(doc.book, &[span], cell_w - pad * 2.0, value_lh, Align::Left);
        max_lines = max_lines.max(lines.len());
        value_lines.push(lines);
    }
    let h = 9.0 + label_lh + 1.0 + max_lines as f32 * value_lh + 8.0;
    doc.panel(Tag::Gauge, x, y, width, h, [r::BLOCK; 4], pal.well, pal.hairline);
    for (i, s) in stats.iter().enumerate() {
        let cx = x + i as f32 * cell_w;
        if i > 0 {
            doc.vline(Tag::Gauge, cx, y + 1.0, y + h - 1.0, pal.hairline_soft);
        }
        let label_st = TextStyle::new(Role::Sans, fs::MICRO, 650, pal.ink_faint).ls(0.02);
        doc.text_baseline(Tag::Gauge, cx + pad, y + 9.0 + 11.5, s.label, &label_st, "g-label", reveal);
        let lines = &value_lines[i];
        let st = if s.mono {
            TextStyle::new(Role::Mono, 13.0, 700, pal.accent_strong)
        } else {
            TextStyle::new(Role::Sans, 15.5, 800, pal.ink)
        };
        let _ = st;
        doc.emit_lines(lines, cx + pad, y + 9.0 + label_lh + 1.0, Tag::Gauge, "g-value", pal.accent_soft, reveal);
    }
    h
}

/// 指令表：双列栅格 + 发丝分隔（替代散落的独立卡片）。
pub struct CmdRow<'s> {
    pub code: &'s str,
    pub note: Vec<StyledSpan>,
}

pub fn command_grid(doc: &mut Doc, x: f32, y: f32, width: f32, items: &[CmdRow], reveal: u16) -> f32 {
    if items.is_empty() {
        return 0.0;
    }
    let pal = doc.pal;
    let cols = 2usize;
    let rows = items.len().div_ceil(cols);
    let col_w = (width - 1.0) / 2.0;
    let pad_l = 12.0;
    let pad_r = 11.0;
    let code_st = TextStyle::new(Role::Mono, 12.5, 700, pal.accent_strong);
    let code_lh = 18.0;
    let note_lh = 18.5;
    // 预排
    struct Cell {
        code: Vec<Line>,
        note: Vec<Line>,
    }
    let mut cells: Vec<Cell> = Vec::new();
    let inner_w = col_w - pad_l - pad_r;
    for it in items {
        let code_lines = text::layout_rich(doc.book, &[code_st.to_span(it.code)], inner_w, code_lh, Align::Left);
        let note_lines = if it.note.is_empty() {
            Vec::new()
        } else {
            text::layout_rich(doc.book, &it.note, inner_w, note_lh, Align::Left)
        };
        cells.push(Cell {
            code: code_lines,
            note: note_lines,
        });
    }
    let mut row_heights: Vec<f32> = Vec::with_capacity(rows);
    for r in 0..rows {
        let mut hmax = 0f32;
        for c in 0..cols {
            if let Some(cell) = cells.get(r * cols + c) {
                let ch = cell.code.len() as f32 * code_lh;
                let nh = cell.note.len() as f32 * note_lh;
                let gap = if nh > 0.0 && ch > 0.0 { 2.0 } else { 0.0 };
                hmax = hmax.max(ch + gap + nh);
            }
        }
        row_heights.push(hmax + 9.0 + 10.0);
    }
    let total_h: f32 = row_heights.iter().sum();
    doc.panel(Tag::Section, x, y, width, total_h, [12.0; 4], pal.well, pal.hairline);
    // 行列分隔线
    doc.vline(Tag::Section, x + col_w, y + 1.0, y + total_h - 1.0, pal.hairline_soft);
    let mut ry = y;
    for (r, rh) in row_heights.iter().enumerate() {
        if r > 0 {
            doc.hline(Tag::Section, x + 1.0, x + width - 1.0, ry, pal.hairline_soft);
        }
        for c in 0..cols {
            if let Some(cell) = cells.get(r * cols + c) {
                let cx = x + c as f32 * (col_w + 1.0) + pad_l;
                let mut cy = ry + 9.0;
                let ch = cell.code.len() as f32 * code_lh;
                doc.emit_lines(&cell.code, cx, cy, Tag::Section, "cmd-code", pal.well_strong, reveal);
                cy += ch;
                if !cell.note.is_empty() {
                    if ch > 0.0 {
                        cy += 2.0;
                    }
                    doc.emit_lines(&cell.note, cx, cy, Tag::Section, "cmd-note", pal.well_strong, reveal);
                }
            }
        }
        ry += rh;
    }
    total_h
}

/// 芯片格：双列模型芯片（可高亮当前默认）。
pub fn chips_grid(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    items: &[String],
    highlight: &[String],
    numbered: bool,
    reveal: u16,
) -> f32 {
    if items.is_empty() {
        return 0.0;
    }
    let pal = doc.pal;
    let gap = 6.0;
    let col_w = (width - gap) / 2.0;
    let pad_x = 8.0;
    let inner_w = col_w - pad_x * 2.0;
    let st = TextStyle::new(Role::Mono, fs::CODE_SM, 650, pal.ink);
    let hl_st = TextStyle::new(Role::Mono, fs::CODE_SM, 700, pal.on_accent);
    let lh = 15.5;
    let mut laid: Vec<(Vec<Line>, bool)> = Vec::new();
    for it in items {
        let is_hl = highlight.iter().any(|h| h.eq_ignore_ascii_case(it));
        let style = if is_hl { &hl_st } else { &st };
        let lines = text::layout_rich(doc.book, &[style.to_span(it.clone())], inner_w, lh, Align::Left);
        laid.push((lines, is_hl));
    }
    let rows = items.len().div_ceil(2);
    let mut row_h: Vec<f32> = Vec::with_capacity(rows);
    for r in 0..rows {
        let mut h = 26.0f32;
        for c in 0..2 {
            if let Some((lines, _)) = laid.get(r * 2 + c) {
                h = h.max(lines.len() as f32 * lh + 10.5);
            }
        }
        row_h.push(h);
    }
    let mut cy = y;
    for r in 0..rows {
        let h = row_h[r];
        for c in 0..2 {
            if let Some((lines, is_hl)) = laid.get(r * 2 + c) {
                let cx = x + c as f32 * (col_w + gap);
                let hl_bg = if pal.is_dark { pal.accent } else { pal.accent_strong };
                let (fill, border) = if *is_hl {
                    (hl_bg, hl_bg)
                } else {
                    (pal.sheet, pal.hairline)
                };
                doc.panel(Tag::Section, cx, cy, col_w, h, [8.0; 4], fill, border);
                let _ = numbered;
                let text_y = cy + (h - lines.len() as f32 * lh) / 2.0;
                doc.emit_lines(lines, cx + pad_x, text_y, Tag::Section, "mchip", hl_bg, reveal);
            }
        }
        cy += h + gap;
    }
    cy - gap - y
}

/// 键值面板。
pub fn kv_panel(doc: &mut Doc, x: f32, y: f32, width: f32, rows: &[(String, String, bool)], reveal: u16) -> f32 {
    if rows.is_empty() {
        return 0.0;
    }
    let pal = doc.pal;
    let pad_x = 12.0;
    let k_st = TextStyle::new(Role::Sans, 12.5, 650, pal.ink_muted);
    let lh = 20.0;
    struct RowLay {
        v_lines: Vec<Line>,
        k_w: f32,
        h: f32,
    }
    let mut lays: Vec<RowLay> = Vec::new();
    for (k, v, mono) in rows {
        let k_w = doc.measure_style(&k_st, k);
        let v_st = if *mono {
            TextStyle::new(Role::Mono, 12.5, 600, pal.accent_strong)
        } else {
            TextStyle::new(Role::Sans, 13.5, 650, pal.ink)
        };
        let avail = (width - pad_x * 2.0 - k_w - 14.0).max(40.0);
        let v_lines = text::layout_rich(doc.book, &[v_st.to_span(v.clone())], avail, lh, Align::Right);
        let h = (v_lines.len() as f32 * lh).max(lh) + 17.0;
        lays.push(RowLay { v_lines, k_w, h });
    }
    let total: f32 = lays.iter().map(|r| r.h).sum();
    doc.panel(Tag::Section, x, y, width, total, [12.0; 4], pal.well, pal.hairline);
    let mut ry = y;
    for (i, row) in lays.iter().enumerate() {
        if i > 0 {
            doc.hline(Tag::Section, x + pad_x, x + width - pad_x, ry, pal.hairline_soft);
        }
        let cy = ry + (row.h - row.v_lines.len().max(1) as f32 * lh) / 2.0;
        doc.text_baseline(Tag::Section, x + pad_x, cy + 14.5, &rows[i].0, &k_st, "kv-k", reveal);
        let avail = (width - pad_x * 2.0 - row.k_w - 14.0).max(40.0);
        doc.emit_lines(&row.v_lines, x + width - pad_x - avail, cy, Tag::Section, "kv-v", pal.well_strong, reveal);
        ry += row.h;
    }
    let _ = lays.iter().map(|r| r.k_w).fold(0f32, f32::max);
    total
}

/// 提示块（切角签名 + 左侧直条 + 语义色调）。
pub fn callout(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    tone: ToneColors,
    icon: Option<&'static str>,
    title: Option<&str>,
    spans: &[StyledSpan],
    reveal: u16,
) -> f32 {
    let pal = doc.pal;
    let pad_top = 11.0;
    let pad_bottom = 12.0;
    let has_icon = icon.is_some();
    let content_x_off = if has_icon { 45.0 } else { 25.0 };
    let content_w = width - content_x_off - 14.0;
    let title_lh = 20.0;
    let body_lh = 22.0;
    let title_h = if title.map(|t| !t.is_empty()).unwrap_or(false) {
        title_lh + 1.0
    } else {
        0.0
    };
    let body_lines = if spans.is_empty() {
        Vec::new()
    } else {
        text::layout_rich(doc.book, spans, content_w, body_lh, Align::Left)
    };
    let body_h = body_lines.len() as f32 * body_lh;
    let h = pad_top + title_h + body_h + pad_bottom;
    // 容器（右下微切角）
    doc.shape(
        Tag::Section,
        ShapeOp {
            x,
            y,
            w: width,
            h,
            radii: [r::BLOCK, r::BLOCK, 0.0, r::BLOCK],
            cut_br: 7.0,
            fill: Some(tone.bg),
            stroke: Some(StrokeStyle {
                width: 1.0,
                color: tone.line,
            }),
            dash: None,
        },
    );
    // 左侧直条
    doc.shape(Tag::Section, ShapeOp::round(x + 10.0, y + 11.0, 4.0, h - 22.0, 2.0, tone.bar));
    if let Some(ic) = icon {
        doc.icon(Tag::Section, x + 21.0, y + 12.0, 17.0, ic, tone.fg, 1.9);
    }
    let mut cy = y + pad_top;
    if let Some(t) = title {
        if !t.is_empty() {
            let st = TextStyle::new(Role::Sans, 14.0, 800, tone.fg);
            doc.text_baseline(Tag::Section, x + content_x_off, cy + 14.5, t, &st, "callout-title", reveal);
            cy += title_h;
        }
    }
    if !body_lines.is_empty() {
        let chip_bg = tone.line;
        doc.emit_lines(&body_lines, x + content_x_off, cy, Tag::Section, "callout-text", chip_bg, reveal);
    }
    let _ = pal;
    h
}

/// 空态（虚线框 + 图标 + 标题 + 说明）。
pub fn empty_state(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    icon: &'static str,
    title: &str,
    detail: &[StyledSpan],
    reveal: u16,
) -> f32 {
    let pal = doc.pal;
    let pad_top = 16.0;
    let pad_bottom = 17.0;
    let icon_size = 26.0;
    let title_lh = 21.0;
    let body_lh = 20.5;
    let body_lines = if detail.is_empty() {
        Vec::new()
    } else {
        text::layout_rich(doc.book, detail, width - 40.0, body_lh, Align::Center)
    };
    let body_h = body_lines.len() as f32 * body_lh;
    let h = pad_top + icon_size + 7.0 + title_lh + if body_h > 0.0 { 3.0 + body_h } else { 0.0 } + pad_bottom;
    doc.shape(
        Tag::Section,
        ShapeOp {
            x,
            y,
            w: width,
            h,
            radii: [r::BLOCK; 4],
            cut_br: 0.0,
            fill: Some(pal.well),
            stroke: Some(StrokeStyle {
                width: 1.5,
                color: pal.hairline,
            }),
            dash: Some((5.0, 4.0)),
        },
    );
    doc.icon(Tag::Section, x + width / 2.0 - icon_size / 2.0, y + pad_top, icon_size, icon, pal.accent_strong, 1.8);
    let t_st = TextStyle::new(Role::Sans, 14.5, 800, pal.ink);
    doc.text_center(Tag::Section, x + width / 2.0, y + pad_top + icon_size + 7.0 + 15.0, title, &t_st, "empty-title", reveal);
    if !body_lines.is_empty() {
        let cy = y + pad_top + icon_size + 7.0 + title_lh + 3.0;
        doc.emit_lines(&body_lines, x + 20.0, cy, Tag::Section, "empty-detail", pal.well_strong, reveal);
    }
    h
}

/// 提示词板（左侧信号条 + 等宽/正文预排）。
pub fn prompt_plate(doc: &mut Doc, x: f32, y: f32, width: f32, text: &str, reveal: u16) -> f32 {
    let pal = doc.pal;
    let pad_top = 12.0;
    let pad_bottom = 13.0;
    let content_x = x + 21.0;
    let content_w = width - 21.0 - 14.0;
    let lh = 25.5;
    let st = TextStyle::new(Role::Sans, fs::BODY, 400, pal.ink);
    let lines = text::layout_rich(doc.book, &[st.to_span(text.to_string())], content_w, lh, Align::Left);
    let body_h = lines.len().max(1) as f32 * lh;
    let h = pad_top + body_h + pad_bottom;
    doc.panel(Tag::Section, x, y, width, h, [12.0; 4], pal.well, pal.hairline);
    doc.shape(Tag::Section, ShapeOp::round(x + 9.0, y + 12.0, 3.0, h - 24.0, 1.5, pal.accent));
    if !lines.is_empty() {
        doc.emit_lines(&lines, content_x, y + pad_top, Tag::Section, "prompt-text", pal.well_strong, reveal);
    }
    h
}

/// 最大 x 延伸（气泡自适应宽度用）。
pub fn ops_extent_x(ops: &[Op]) -> f32 {
    ops.iter()
        .filter(|o| o.tag != Tag::Deco)
        .map(|o| o.bbox().x1)
        .fold(0f32, f32::max)
}

/// 顶栏品牌磁贴边长（逻辑 px）；与 WebUI 站点图标同源的 64 网格标志等比缩放。
pub const BRAND_TILE: f32 = 28.0;
/// 顶栏品牌锁定位（品牌磁贴、宋体「知微」、发丝竖线、语境标签）的几何锚点。
///
/// 所有 Folio 刊本共用同一套版式语言：OAI 回复卡片与 AI 资讯卡片（以及未来新增卡片）
/// 必须调用 [`masthead_brand`]，不得各自复制坐标，以保证左上角图标、刊名与语境标签
/// 在所有卡片和 WebUI 之间始终对齐。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MastheadBrand {
    pub tile_x: f32,
    pub tile_y: f32,
    pub tile_size: f32,
    pub brand_baseline: f32,
    /// 刊名右边界（发丝竖线所在 x）。
    pub divider_x: f32,
    pub kicker_x: f32,
    pub kicker_baseline: f32,
}

/// 绘制顶栏品牌锁定位并返回锚点（右侧指令/时间戳胶囊按内容栏右缘自行定位）。
pub fn masthead_brand(doc: &mut Doc, x: f32, y: f32, kicker_zh: &str) -> MastheadBrand {
    let pal = doc.pal;
    let tile = BRAND_TILE;
    doc.brand(x, y + 1.0, tile);
    let brand_st = TextStyle::new(doc.display, 16.5, 900, pal.ink).ls(0.04);
    let bw = doc.text_baseline(Tag::Chrome, x + tile + 9.0, y + 20.5, "知微", &brand_st, "brand-name", 0);
    let kx = x + tile + 9.0 + bw + 9.0;
    doc.vline(Tag::Chrome, kx, y + 7.0, y + 21.0, pal.hairline);
    let kick = TextStyle::new(Role::Sans, fs::MICRO, 650, pal.ink_faint).ls(0.08);
    doc.text_baseline(Tag::Chrome, kx + 9.0, y + 19.5, kicker_zh, &kick, "kicker-zh", 0);
    MastheadBrand {
        tile_x: x,
        tile_y: y + 1.0,
        tile_size: tile,
        brand_baseline: y + 20.5,
        divider_x: kx,
        kicker_x: kx + 9.0,
        kicker_baseline: y + 19.5,
    }
}

/// 顶栏右侧胶囊（时间戳 / 页序 / 指令）：单行等宽，超长按 `max_w` 截断。
/// 返回胶囊实际宽度，调用方按右缘定位。`accent` 为真时使用翡翠强调色。
pub fn masthead_pill(
    doc: &mut Doc,
    right: f32,
    y: f32,
    text: &str,
    accent: bool,
    max_w: f32,
) -> f32 {
    let pal = doc.pal;
    let (fg, bg, border) = if accent {
        (pal.accent_strong, pal.accent_soft, pal.accent_line)
    } else {
        (pal.ink_muted, pal.well, pal.hairline)
    };
    let st = TextStyle::new(Role::Mono, 11.5, 700, fg);
    let natural = doc.measure_style(&st, text);
    let w = (natural + 20.0).min(max_w.max(40.0));
    let x = right - w;
    doc.panel(Tag::Chrome, x, y, w, 24.0, [r::FULL; 4], bg, border);
    let txt = if natural > w - 16.0 {
        text::truncate_line(doc.book, Role::Mono, 700, 11.5, 0.0, text, w - 16.0)
    } else {
        text.to_string()
    };
    doc.text_baseline(Tag::Chrome, x + 10.0, y + 16.4, &txt, &st, "pill", 0);
    w
}

/// 页脚带：发丝线 + 左侧来源 strip（翡翠圆点 + 等宽 meta）+ 可换行提示 + 右侧朱砂印「微」。
/// `y` 为发丝线所在位置，返回页脚内容底边 y（调用方据此收口卡片高度）。
pub fn footer_bar(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    meta: &str,
    hint: &str,
    reveal: u16,
) -> f32 {
    let pal = doc.pal;
    let seal = 20.0;
    doc.hline(Tag::Footer, x, x + width, y, pal.hairline_soft);
    let row_top = y + 11.0;
    let left_max = width - seal - 12.0;
    let mut cy = row_top;
    if !meta.trim().is_empty() {
        doc.shape(
            Tag::Footer,
            ShapeOp::round(x, cy + 5.5, 6.0, 6.0, 3.0, pal.accent),
        );
        let st = TextStyle::new(Role::Mono, 11.5, 600, pal.ink_faint);
        let txt = text::truncate_line(
            doc.book,
            Role::Mono,
            600,
            11.5,
            0.0,
            meta.trim(),
            left_max - 12.0,
        );
        doc.text_baseline(
            Tag::Footer,
            x + 12.0,
            cy + 11.5,
            &txt,
            &st,
            "foot-meta",
            reveal,
        );
        cy += 18.0;
    }
    if !hint.trim().is_empty() {
        let st = TextStyle::new(Role::Sans, 11.5, 500, pal.ink_faint);
        let lines = doc.layout(
            &[st.to_span(hint.trim().to_string())],
            left_max,
            17.5,
            Align::Left,
        );
        let h = lines.len() as f32 * 17.5;
        doc.emit_lines(
            &lines,
            x,
            cy,
            Tag::Footer,
            "foot-hint",
            pal.accent_soft,
            reveal,
        );
        cy += h;
    }
    let left_h = (cy - row_top).max(seal);
    let sx = x + width - seal;
    doc.shape(
        Tag::Footer,
        ShapeOp::round(sx, row_top, seal, seal, 5.0, pal.seal),
    );
    let seal_st = TextStyle::new(Role::Serif, 12.5, 900, pal.on_seal);
    doc.text_center(
        Tag::Footer,
        sx + seal / 2.0,
        row_top + 14.8,
        "微",
        &seal_st,
        "seal",
        reveal,
    );
    row_top + left_h
}

/// 收口一张 Folio 卡片：把内容 ops 装入带柔影、24px 圆角、右下 14px 微切角的卡面。
/// `content_bottom` 为最后一块内容（含页脚）底边 y；超出 `max_height` 返回错误以便回退。
pub fn finish_card(
    ops: Vec<Op>,
    content_bottom: f32,
    dark: bool,
    max_height: f32,
) -> Result<Page, String> {
    let pal = Theme::by(dark).pal;
    let card_y = SHOT_PAD;
    let card_w = CARD_WIDTH - 2.0 * SHOT_PAD;
    let card_h = (content_bottom - card_y) + PAD_BOTTOM;
    if card_h > max_height {
        return Err("内容超出卡片最大高度".into());
    }
    let page_h = card_y + card_h + SHOT_PAD;
    let mut out: Vec<Op> = Vec::new();
    out.push(Op {
        tag: Tag::Shadow,
        kind: OpKind::Shadow {
            x: SHOT_PAD,
            y: card_y,
            w: card_w,
            h: card_h,
            radius: CARD_RADIUS,
            dy: 2.4,
            spread: 13.0,
            color: if dark {
                Rgba::rgba(0, 0, 0, 150)
            } else {
                Rgba::rgba(20, 22, 26, 34)
            },
        },
    });
    let card_border = if dark {
        Rgba::hex(0x343D4B)
    } else {
        pal.hairline
    };
    out.push(Op {
        tag: Tag::Card,
        kind: OpKind::Shape(ShapeOp {
            x: SHOT_PAD,
            y: card_y,
            w: card_w,
            h: card_h,
            radii: [CARD_RADIUS, CARD_RADIUS, 0.0, CARD_RADIUS],
            cut_br: CARD_CUT,
            fill: Some(pal.sheet),
            stroke: Some(StrokeStyle {
                width: 1.0,
                color: card_border,
            }),
            dash: None,
        }),
    });
    out.extend(ops);
    Ok(Page {
        width: CARD_WIDTH,
        height: page_h,
        backdrop: pal.paper,
        ops: out,
    })
}

/// 通用卡面骨架：统一顶栏 / 刊头 / 仪表带 / 分节 / 收口的版心推进器。
/// 供群务刊本（潜水清理、入群欢迎）等新卡片复用，几何与 OAI / AI 资讯同源。
pub struct FolioShell<'a> {
    pub doc: Doc<'a>,
    pub y: f32,
    pub sec: usize,
    pub display: Role,
}

impl<'a> FolioShell<'a> {
    pub fn new(book: &'a FontBook, pal: Palette, display: Role) -> Self {
        Self {
            doc: Doc::new(book, pal).with_display(display),
            y: SHOT_PAD + PAD_TOP,
            sec: 0,
            display,
        }
    }

    pub fn pal(&self) -> Palette {
        self.doc.pal
    }

    pub fn masthead(&mut self, kicker_zh: &str, right_pill: &str, accent: bool) {
        masthead_brand(&mut self.doc, CONTENT_X, self.y, kicker_zh);
        if !right_pill.trim().is_empty() {
            masthead_pill(
                &mut self.doc,
                CONTENT_X + CONTENT_W,
                self.y + 2.0,
                right_pill.trim(),
                accent,
                CONTENT_W * 0.42,
            );
        }
        self.y += 28.0;
    }

    pub fn hero(&mut self, title: &str, subtitle: &str) {
        let pal = self.doc.pal;
        let title = title.trim();
        let subtitle = subtitle.trim();
        if title.is_empty() && subtitle.is_empty() {
            return;
        }
        self.y += 13.0;
        if !title.is_empty() {
            let count = title.chars().count();
            let size = if count > 17 {
                fs::HERO_TINY
            } else if count > 10 {
                fs::HERO_LONG
            } else {
                fs::HERO
            };
            let lh = size * lh::HERO;
            let st = TextStyle::new(self.display, size, 900, pal.ink).ls(-0.012);
            let lines =
                self.doc
                    .layout(&[st.to_span(title.to_string())], CONTENT_W, lh, Align::Left);
            let h = lines.len() as f32 * lh;
            self.doc.emit_lines(
                &lines,
                CONTENT_X,
                self.y,
                Tag::Hero,
                "hero-title",
                pal.accent_soft,
                1,
            );
            self.y += h;
        }
        if !subtitle.is_empty() {
            self.y += 5.0;
            let st = TextStyle::new(Role::Sans, fs::SUB, 400, pal.ink_muted);
            let h = self.doc.paragraph(
                Tag::Hero,
                CONTENT_X,
                self.y,
                CONTENT_W,
                &[st.to_span(subtitle.to_string())],
                21.0,
                Align::Left,
                "hero-sub",
                pal.accent_soft,
                1,
            );
            self.y += h;
        }
    }

    pub fn gauge(&mut self, stats: &[GaugeStat], reveal: u16) {
        if stats.is_empty() {
            return;
        }
        self.y += 12.0;
        let h = gauge(&mut self.doc, CONTENT_X, self.y, CONTENT_W, stats, reveal);
        self.y += h;
    }

    /// 分节头：使用递增卷号；返回本节标题底边 y。调用前可先加间距。
    pub fn section(
        &mut self,
        title: &str,
        count: Option<&str>,
        icon: Option<&'static str>,
        reveal: u16,
    ) {
        self.sec += 1;
        let idx = self.sec;
        let h = section_head(
            &mut self.doc,
            CONTENT_X,
            self.y,
            CONTENT_W,
            Some(idx),
            title,
            count,
            icon,
            reveal,
        );
        self.y += h;
    }

    pub fn hline(&mut self, color: Rgba) {
        self.doc.hline(
            Tag::Section,
            CONTENT_X,
            CONTENT_X + CONTENT_W,
            self.y,
            color,
        );
    }

    pub fn footer(&mut self, meta: &str, hint: &str, reveal: u16) {
        self.y += 14.0;
        self.y = footer_bar(
            &mut self.doc,
            CONTENT_X,
            self.y,
            CONTENT_W,
            meta,
            hint,
            reveal,
        );
    }

    pub fn finish(self, dark: bool, max_height: f32) -> Result<Page, String> {
        let ops = self.doc.ops;
        finish_card(ops, self.y, dark, max_height)
    }
}

/// 群务刊本 · 成员名录行（潜水清理名单 / 验证留档 / 移出确认共用）。
pub struct LedgerTag {
    pub text: String,
    pub tone: ToneRole,
}

/// 名录行：序号 + 首字名章 + 姓名 / 元信息 / 标签 + 右侧主读数与副说明。
pub struct LedgerRow {
    pub index: String,
    pub initial: String,
    /// 首字名章色调种子（同一成员跨卡片同色）。
    pub seed: u32,
    pub name: String,
    pub meta: String,
    pub big: String,
    pub unit: String,
    pub right_sub: String,
    pub tags: Vec<LedgerTag>,
    pub dim: bool,
}

fn fnv1a(text: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in text.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// 名录行种子：由账号/名称稳定派生 0..4。
pub fn ledger_seed(key: &str) -> u32 {
    fnv1a(key) % 4
}

/// 连续名录：单容器 + 发丝分隔；每行 序号 · 名章 · 姓名/元信息/标签 · 右侧读数。
/// 自动按行高排版并返回整体高度；调用方负责放在内容栏内。
pub fn ledger_rows(
    doc: &mut Doc,
    x: f32,
    y: f32,
    width: f32,
    rows: &[LedgerRow],
    reveal: u16,
) -> f32 {
    if rows.is_empty() {
        return 0.0;
    }
    let pal = doc.pal;
    let pad_x = 10.0;
    let pad_y = 9.0;
    let idx_w = 22.0;
    let avatar = 34.0;
    let gap = 9.0;
    let right_w = 80.0;
    let main_x_off = pad_x + idx_w + avatar + gap * 2.0;
    let main_w = (width - main_x_off - right_w - pad_x).max(90.0);
    let name_st = TextStyle::new(doc.display, 15.0, 800, pal.ink).ls(0.0);
    let meta_st = TextStyle::new(Role::Sans, 11.5, 450, pal.ink_muted);
    let sub_st = TextStyle::new(Role::Sans, 10.5, 500, pal.ink_faint);
    let big_st = TextStyle::new(Role::Sans, 15.5, 800, pal.accent_strong);
    let unit_st = TextStyle::new(Role::Sans, 11.0, 650, pal.ink_muted);
    let tag_st = TextStyle::new(Role::Sans, 10.5, 700, pal.ink_muted);
    let idx_st = TextStyle::new(Role::Mono, 11.5, 750, pal.accent_strong);

    struct PillLay {
        text: String,
        x: f32,
        y: f32,
        w: f32,
        tone: ToneColors,
    }
    struct RowLay {
        name: String,
        meta_lines: Vec<Line>,
        pills: Vec<PillLay>,
        h: f32,
        content_h: f32,
    }
    let mut lays: Vec<RowLay> = Vec::with_capacity(rows.len());
    for r in rows {
        let name = text::truncate_line(
            doc.book,
            name_st.role,
            name_st.weight,
            name_st.size,
            name_st.ls,
            &r.name,
            main_w,
        );
        let meta_flat = r.meta.split_whitespace().collect::<Vec<_>>().join(" ");
        let meta_clamped = clamp_text(
            doc.book,
            Role::Sans,
            450,
            11.5,
            0.0,
            &meta_flat,
            main_w,
            16.0,
            2,
        );
        let meta_lines = if meta_clamped.trim().is_empty() {
            Vec::new()
        } else {
            doc.layout(&[meta_st.to_span(meta_clamped)], main_w, 16.0, Align::Left)
        };
        let mut pills: Vec<PillLay> = Vec::new();
        let mut px = 0.0f32;
        let mut py = 0.0f32;
        for tg in &r.tags {
            let tone = pal.tone(tg.tone);
            let label = text::truncate_line(
                doc.book,
                Role::Sans,
                700,
                10.5,
                0.0,
                tg.text.trim(),
                main_w - 14.0,
            );
            let w = doc.measure(tag_st.role, tag_st.weight, tag_st.size, 0.0, &label) + 14.0;
            if px > 0.0 && px + w > main_w {
                px = 0.0;
                py += 22.0;
            }
            pills.push(PillLay {
                text: label,
                x: px,
                y: py,
                w,
                tone,
            });
            px += w + 5.0;
        }
        let tags_h = if pills.is_empty() { 0.0 } else { py + 18.0 };
        let text_h =
            20.0 + meta_lines.len() as f32 * 16.0 + if tags_h > 0.0 { 4.0 + tags_h } else { 0.0 };
        let right_sub_w = doc.measure(sub_st.role, sub_st.weight, sub_st.size, 0.0, &r.right_sub);
        let mut right_h: f32 = 0.0;
        if !r.big.trim().is_empty() {
            right_h = 21.0;
        }
        if !r.right_sub.trim().is_empty() && right_sub_w > 0.0 {
            right_h += 15.0;
        }
        let content_h = text_h.max(avatar).max(right_h.max(18.0));
        lays.push(RowLay {
            name,
            meta_lines,
            pills,
            h: content_h + pad_y * 2.0,
            content_h,
        });
    }
    let total_h: f32 = lays.iter().map(|r| r.h).sum();
    doc.panel(
        Tag::Section,
        x,
        y,
        width,
        total_h,
        [12.0; 4],
        pal.well,
        pal.hairline,
    );
    let mut ry = y;
    for (i, (r, lay)) in rows.iter().zip(lays.iter()).enumerate() {
        if i > 0 {
            doc.hline(
                Tag::Section,
                x + pad_x,
                x + width - pad_x,
                ry,
                pal.hairline_soft,
            );
        }
        let top = ry + pad_y;
        // 序号
        let idx = if r.index.trim().is_empty() {
            "—"
        } else {
            r.index.trim()
        };
        let idx_color = if r.dim {
            pal.ink_faint
        } else {
            pal.accent_strong
        };
        let st_idx = TextStyle {
            color: idx_color,
            ..idx_st
        };
        doc.text_baseline(
            Tag::Section,
            x + pad_x,
            top + 16.5,
            idx,
            &st_idx,
            "ledger-no",
            reveal,
        );
        // 首字名章
        let ax = x + pad_x + idx_w + 2.0;
        let ay = top + (lay.content_h - avatar).max(0.0) / 2.0;
        let (bg, fg, line) = match r.seed % 4 {
            0 => (pal.accent_soft, pal.accent_strong, pal.accent_line),
            1 => (pal.info.bg, pal.info.fg, pal.info.line),
            2 => (pal.warn.bg, pal.warn.fg, pal.warn.line),
            _ => (pal.well_strong, pal.ink_muted, pal.hairline),
        };
        doc.shape(
            Tag::Section,
            ShapeOp {
                x: ax,
                y: ay,
                w: avatar,
                h: avatar,
                radii: [10.0; 4],
                cut_br: 0.0,
                fill: Some(bg),
                stroke: Some(StrokeStyle {
                    width: 1.0,
                    color: line,
                }),
                dash: None,
            },
        );
        let initial: String = r
            .initial
            .chars()
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_else(|| "?".into());
        let ini_st = TextStyle::new(doc.display, 15.0, 800, fg);
        doc.text_center(
            Tag::Section,
            ax + avatar / 2.0,
            ay + 22.5,
            &initial,
            &ini_st,
            "ledger-initial",
            reveal,
        );
        // 主文本
        let mx = x + main_x_off;
        doc.text_baseline(
            Tag::Section,
            mx,
            top + 15.0,
            &lay.name,
            &name_st,
            "ledger-name",
            reveal,
        );
        let mut my = top + 20.0;
        if !lay.meta_lines.is_empty() {
            doc.emit_lines(
                &lay.meta_lines,
                mx,
                my,
                Tag::Section,
                "ledger-meta",
                pal.well_strong,
                reveal,
            );
            my += lay.meta_lines.len() as f32 * 16.0;
        }
        for p in &lay.pills {
            let py = my + 4.0 + p.y;
            doc.shape(
                Tag::Section,
                ShapeOp {
                    x: mx + p.x,
                    y: py,
                    w: p.w,
                    h: 18.0,
                    radii: [r::FULL; 4],
                    cut_br: 0.0,
                    fill: Some(p.tone.bg),
                    stroke: Some(StrokeStyle {
                        width: 1.0,
                        color: p.tone.line,
                    }),
                    dash: None,
                },
            );
            let st_tag = TextStyle {
                color: p.tone.fg,
                ..tag_st
            };
            doc.text_baseline(
                Tag::Section,
                mx + p.x + 7.0,
                py + 12.8,
                &p.text,
                &st_tag,
                "ledger-tag",
                reveal,
            );
        }
        // 右侧读数
        let rx = x + width - pad_x;
        if !r.big.trim().is_empty() {
            let unit_w = if r.unit.trim().is_empty() {
                0.0
            } else {
                doc.measure(
                    unit_st.role,
                    unit_st.weight,
                    unit_st.size,
                    0.0,
                    r.unit.trim(),
                ) + 2.0
            };
            let big_w = doc.measure(big_st.role, big_st.weight, big_st.size, 0.0, r.big.trim());
            let total_w = big_w + unit_w;
            let bx = rx - total_w.min(right_w);
            doc.text_baseline(
                Tag::Section,
                bx,
                top + 15.0,
                &r.big,
                &big_st,
                "ledger-big",
                reveal,
            );
            if !r.unit.trim().is_empty() {
                doc.text_baseline(
                    Tag::Section,
                    bx + big_w + 2.0,
                    top + 15.0,
                    r.unit.trim(),
                    &unit_st,
                    "ledger-unit",
                    reveal,
                );
            }
        }
        if !r.right_sub.trim().is_empty() {
            let sub = text::truncate_line(
                doc.book,
                sub_st.role,
                sub_st.weight,
                sub_st.size,
                0.0,
                r.right_sub.trim(),
                right_w,
            );
            doc.text_right(
                Tag::Section,
                rx,
                top + 36.5,
                &sub,
                &sub_st,
                "ledger-sub",
                reveal,
            );
        }
        ry += lay.h;
    }
    total_h
}
