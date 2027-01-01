//! 原生光栅画家（tiny-skia）：把排版 IR（`Page`/`Op`）画成不透明 RGB PNG。
//!
//! 所有坐标均为逻辑 px（480 版心），按 `scale` 放大到设备像素；
//! 字形走覆盖率位图缓存 + 亚像素相位，emoji 走彩色位图缓存。

use super::text::{self, FontBook};
use super::tokens::{Rgba, Role};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Shader, Stroke, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Bounds {
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32) -> Self {
        Self { x0, y0, x1, y1 }
    }
    pub fn xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self::new(x, y, x + w, y + h)
    }
    pub fn width(&self) -> f32 {
        (self.x1 - self.x0).max(0.0)
    }
    pub fn height(&self) -> f32 {
        (self.y1 - self.y0).max(0.0)
    }
    pub fn intersect_area(&self, o: &Bounds) -> f32 {
        let w = (self.x1.min(o.x1) - self.x0.max(o.x0)).max(0.0);
        let h = (self.y1.min(o.y1) - self.y0.max(o.y0)).max(0.0);
        w * h
    }
    pub fn contains(&self, o: &Bounds, tol: f32) -> bool {
        o.x0 >= self.x0 - tol && o.y0 >= self.y0 - tol && o.x1 <= self.x1 + tol && o.y1 <= self.y1 + tol
    }
    pub fn translated(&self, dx: f32, dy: f32) -> Bounds {
        Bounds::new(self.x0 + dx, self.y0 + dy, self.x1 + dx, self.y1 + dy)
    }
}

/// 绘制语义分组（审计 / HTML 镜像 / 舞台动画分组）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Shadow,
    Card,
    Chrome,
    Hero,
    Gauge,
    Section,
    Content,
    Footer,
    Deco,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub color: Rgba,
}

#[derive(Clone, Debug)]
pub struct ShapeOp {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// 圆角：上左 / 上右 / 下右 / 下左
    pub radii: [f32; 4],
    /// 右下角 45° 微切角（>0 时取代右下圆角）
    pub cut_br: f32,
    pub fill: Option<Rgba>,
    pub stroke: Option<StrokeStyle>,
    pub dash: Option<(f32, f32)>,
}

impl ShapeOp {
    pub fn fill(x: f32, y: f32, w: f32, h: f32, color: Rgba) -> Self {
        Self {
            x,
            y,
            w,
            h,
            radii: [0.0; 4],
            cut_br: 0.0,
            fill: Some(color),
            stroke: None,
            dash: None,
        }
    }
    pub fn round(x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgba) -> Self {
        let mut s = Self::fill(x, y, w, h, color);
        s.radii = [r; 4];
        s
    }
}

#[derive(Clone, Debug)]
pub struct TextRunOp {
    pub color: Rgba,
    pub size: f32,
    pub role: Role,
    pub weight: u16,
    pub underline: bool,
    pub strike: bool,
    pub x0: f32,
    pub x1: f32,
    pub glyphs: Vec<AbsGlyph>,
    /// 纯文本内容（HTML 镜像用）
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct AbsGlyph {
    pub x: f32,
    pub y: f32,
    pub font: u8,
    pub gid: u16,
    pub emoji: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TextOp {
    pub runs: Vec<TextRunOp>,
    /// 行盒（审计/镜像用）
    pub line_box: Bounds,
    /// 语义类（HTML 镜像，如 brand-name）
    pub class: &'static str,
    /// 舞台入场分组序号（0 = 无动画）
    pub reveal: u16,
}

#[derive(Clone, Debug)]
pub enum OpKind {
    Shape(ShapeOp),
    Text(TextOp),
    Icon {
        x: f32,
        y: f32,
        size: f32,
        name: &'static str,
        color: Rgba,
        stroke: f32,
    },
    Brand {
        x: f32,
        y: f32,
        size: f32,
    },
    /// 卡片投影：解析式圆角矩形 SDF 柔影（只扫描卡外环带，替代多层描边环）
    Shadow {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        /// 投影垂直偏移（逻辑 px，正=向下）
        dy: f32,
        /// 柔化半径（逻辑 px）
        spread: f32,
        color: Rgba,
    },
}

#[derive(Clone, Debug)]
pub struct Op {
    pub tag: Tag,
    pub kind: OpKind,
}

impl Op {
    pub fn bbox(&self) -> Bounds {
        match &self.kind {
            OpKind::Shape(s) => Bounds::xywh(s.x, s.y, s.w, s.h),
            OpKind::Text(t) => t.line_box,
            OpKind::Icon { x, y, size, .. } => Bounds::xywh(*x, *y, *size, *size),
            OpKind::Brand { x, y, size } => Bounds::xywh(*x, *y, *size, *size),
            OpKind::Shadow { x, y, w, h, .. } => Bounds::xywh(*x, *y, *w, *h),
        }
    }
    pub fn translated(&self, dx: f32, dy: f32) -> Op {
        let mut out = self.clone();
        match &mut out.kind {
            OpKind::Shape(s) => {
                s.x += dx;
                s.y += dy;
            }
            OpKind::Text(t) => {
                t.line_box = t.line_box.translated(dx, dy);
                for r in t.runs.iter_mut() {
                    r.x0 += dx;
                    r.x1 += dx;
                    for g in r.glyphs.iter_mut() {
                        g.x += dx;
                        g.y += dy;
                    }
                }
            }
            OpKind::Icon { x, y, .. } | OpKind::Brand { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            OpKind::Shadow { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub backdrop: Rgba,
    pub ops: Vec<Op>,
}

impl Page {
    pub fn translate_all(&mut self, dx: f32, dy: f32) {
        for op in self.ops.iter_mut() {
            *op = op.translated(dx, dy);
        }
    }
    pub fn push(&mut self, tag: Tag, kind: OpKind) {
        self.ops.push(Op { tag, kind });
    }
    pub fn extend(&mut self, ops: Vec<Op>) {
        self.ops.extend(ops);
    }
}

// ---------------------------------------------------------------------------
// 路径构造
// ---------------------------------------------------------------------------

const KAPPA: f32 = 0.552_284_8;

/// 顺时针四分之一圆角（y 向下）：`corner` = 0 上右 / 1 下右 / 2 下左 / 3 上左。
fn arc_corner(pb: &mut PathBuilder, corner: u8, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let k = r * KAPPA;
    match corner {
        0 => {
            // 上右：从 (x+w-r, y) 到 (x+w, y+r)
            pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
        }
        1 => {
            // 下右：从 (x+w, y+h-r) 到 (x+w-r, y+h)
            pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
        }
        2 => {
            // 下左：从 (x+r, y+h) 到 (x, y+h-r)
            pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
        }
        _ => {
            // 上左：从 (x, y+r) 到 (x+r, y)
            pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
        }
    }
}

/// 构建圆角 + 右下切角 + 可选虚线矩形的设备坐标路径。
fn rounded_path(s: &ShapeOp, scale: f32) -> Option<tiny_skia::Path> {
    let x = s.x * scale;
    let y = s.y * scale;
    let w = s.w * scale;
    let h = s.h * scale;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let [tl, tr, br, bl] = [s.radii[0] * scale, s.radii[1] * scale, s.radii[2] * scale, s.radii[3] * scale];
    let cut = s.cut_br * scale;
    let maxr = (w.min(h) / 2.0).max(0.0);
    let tl = tl.clamp(0.0, maxr);
    let tr = tr.clamp(0.0, maxr);
    let (br, cut) = if cut > 0.0 {
        let c = cut.min(w.min(h));
        (0.0, c)
    } else {
        (br.clamp(0.0, maxr), 0.0)
    };
    let bl = bl.clamp(0.0, maxr);
    if tl == 0.0 && tr == 0.0 && br == 0.0 && bl == 0.0 && cut == 0.0 {
        return Some(PathBuilder::from_rect(tiny_skia::Rect::from_xywh(x, y, w, h)?));
    }
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0.0 {
        arc_corner(&mut pb, 0, x, y, w, h, tr);
    }
    if cut > 0.0 {
        pb.line_to(x + w, y + h - cut);
        pb.line_to(x + w - cut, y + h);
    } else {
        pb.line_to(x + w, y + h - br);
        if br > 0.0 {
            arc_corner(&mut pb, 1, x, y, w, h, br);
        }
    }
    pb.line_to(x + bl, y + h);
    if bl > 0.0 {
        arc_corner(&mut pb, 2, x, y, w, h, bl);
    }
    pb.line_to(x, y + tl);
    if tl > 0.0 {
        arc_corner(&mut pb, 3, x, y, w, h, tl);
    }
    pb.close();
    pb.finish()
}

fn tcolor(c: Rgba) -> Color {
    Color::from_rgba8(c.r, c.g, c.b, c.a)
}

// ---------------------------------------------------------------------------
// 文字绘制
// ---------------------------------------------------------------------------

#[inline]
fn div255(v: u32) -> u32 {
    let t = v + 128;
    (t + (t >> 8)) >> 8
}

/// 把覆盖率位图按颜色混合到不透明（alpha=255）的预乘 RGBA 画布。
fn blend_mask(data: &mut [u8], stride: usize, dx: i32, dy: i32, w: u16, h: u16, cov: &[u8], color: Rgba) {
    let dh = (data.len() / 4) as i32 / stride as i32;
    let dw = stride as i32;
    let ca = color.a as u32;
    let cr = color.r as u32;
    let cg = color.g as u32;
    let cb = color.b as u32;
    for gy in 0..h as i32 {
        let py = dy + gy;
        if py < 0 || py >= dh {
            continue;
        }
        let row = &cov[(gy * w as i32) as usize..((gy + 1) * w as i32) as usize];
        let mut x_start = 0i32;
        while x_start < w as i32 && row[x_start as usize] == 0 {
            x_start += 1;
        }
        let mut x_end = w as i32;
        while x_end > x_start && row[(x_end - 1) as usize] == 0 {
            x_end -= 1;
        }
        if x_end <= x_start {
            continue;
        }
        let px0 = (dx + x_start).max(0);
        let px1 = (dx + x_end).min(dw);
        if px1 <= px0 {
            continue;
        }
        let base = (py as usize) * stride * 4;
        for px in px0..px1 {
            let c = row[(px - dx) as usize] as u32;
            if c == 0 {
                continue;
            }
            let sa = if ca == 255 { c } else { div255(c * ca) };
            if sa == 0 {
                continue;
            }
            let inv = 255 - sa;
            let o = base + px as usize * 4;
            data[o] = ((cr * sa + data[o] as u32 * inv + 127) / 255) as u8;
            data[o + 1] = ((cg * sa + data[o + 1] as u32 * inv + 127) / 255) as u8;
            data[o + 2] = ((cb * sa + data[o + 2] as u32 * inv + 127) / 255) as u8;
            data[o + 3] = 255;
        }
    }
}

/// 把预乘 RGBA 位图（emoji）混合到不透明画布。
fn blend_rgba(data: &mut [u8], stride: usize, dx: i32, dy: i32, w: u32, h: u32, src: &[u8]) {
    let dh = (data.len() / 4) as i32 / stride as i32;
    let dw = stride as i32;
    for gy in 0..h as i32 {
        let py = dy + gy;
        if py < 0 || py >= dh {
            continue;
        }
        for gx in 0..w as i32 {
            let px = dx + gx;
            if px < 0 || px >= dw {
                continue;
            }
            let s = ((gy as u32 * w + gx as u32) * 4) as usize;
            let sa = src[s + 3] as u32;
            if sa == 0 {
                continue;
            }
            let inv = 255 - sa;
            let o = (py as usize) * stride * 4 + px as usize * 4;
            data[o] = (src[s] as u32 + div255(data[o] as u32 * inv)).min(255) as u8;
            data[o + 1] = (src[s + 1] as u32 + div255(data[o + 1] as u32 * inv)).min(255) as u8;
            data[o + 2] = (src[s + 2] as u32 + div255(data[o + 2] as u32 * inv)).min(255) as u8;
            data[o + 3] = 255;
        }
    }
}

fn draw_text(
    data: &mut [u8],
    stride: usize,
    book: &FontBook,
    op: &TextOp,
    scale: f32,
    warnings: &mut Vec<String>,
) {
    for run in &op.runs {
        let ppem = run.size * scale;
        let ppem_q = (ppem * 4.0).round().max(1.0) as u32;
        for g in &run.glyphs {
            if let Some(emoji) = &g.emoji {
                let px_q = (run.size * scale * 4.0).round().max(16.0) as u32;
                if let Some(bmp) = text::emoji_bitmap(book, emoji, px_q) {
                    let dx = (g.x * scale).round() as i32 + bmp.left;
                    let dy = (g.y * scale).round() as i32 + bmp.top;
                    blend_rgba(data, stride, dx, dy, bmp.w, bmp.h, &bmp.rgba);
                }
                continue;
            }
            let xd = g.x * scale;
            let mut xi = xd.floor() as i32;
            let mut phase = ((xd - xi as f32) * 4.0).round() as i32;
            if phase >= 4 {
                xi += 1;
                phase -= 4;
            }
            let yi = (g.y * scale).round() as i32;
            match text::raster_glyph(book, g.font, g.gid, ppem_q, phase as u8, run.weight) {
                Some(rg) => {
                    if rg.w == 0 || rg.h == 0 {
                        continue;
                    }
                    blend_mask(
                        data,
                        stride,
                        xi + rg.left as i32,
                        yi + rg.top as i32,
                        rg.w,
                        rg.h,
                        &rg.cov,
                        run.color,
                    );
                }
                None => {
                    warnings.push(format!("glyph missing font={} gid={}", g.font, g.gid));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 图标（24 网格、圆头圆角、1.9 描边）与品牌磁贴
// ---------------------------------------------------------------------------

fn icon_rr(pb: &mut PathBuilder, ox: f32, oy: f32, s: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
    let ax = ox + x0 * s;
    let ay = oy + y0 * s;
    let bx = ox + x1 * s;
    let by = oy + y1 * s;
    let r = r * s;
    let k = r * KAPPA;
    pb.move_to(ax + r, ay);
    pb.line_to(bx - r, ay);
    pb.cubic_to(bx - r + k, ay, bx, ay + r - k, bx, ay + r);
    pb.line_to(bx, by - r);
    pb.cubic_to(bx, by - r + k, bx - r + k, by, bx - r, by);
    pb.line_to(ax + r, by);
    pb.cubic_to(ax + r - k, by, ax, by - r + k, ax, by - r);
    pb.line_to(ax, ay + r);
    pb.cubic_to(ax, ay + r - k, ax + r - k, ay, ax + r, ay);
    pb.close();
}

fn icon_path(pb: &mut PathBuilder, name: &str, ox: f32, oy: f32, s: f32) {
    let p = |x: f32, y: f32| (ox + x * s, oy + y * s);
    let line = |pb: &mut PathBuilder, a: (f32, f32), b: (f32, f32)| {
        let (ax, ay) = p(a.0, a.1);
        let (bx, by) = p(b.0, b.1);
        pb.move_to(ax, ay);
        pb.line_to(bx, by);
    };
    let circle = |pb: &mut PathBuilder, cx: f32, cy: f32, r: f32| {
        let (x, y) = p(cx, cy);
        pb.push_circle(x, y, r * s);
    };
    match name {
        "chat" => {
            // 圆角对话气泡 + 尾巴 + 三点
            icon_rr(pb, ox, oy, s, 4.0, 4.6, 20.0, 16.2, 4.6);
            line(pb, (8.4, 16.2), (6.9, 19.8));
            line(pb, (6.9, 19.8), (11.8, 16.2));
            for dx in [8.8, 12.0, 15.2] {
                circle(pb, dx, 10.4, 0.78);
            }
        }
        "sliders" => {
            for y in [7.0, 12.0, 17.0] {
                line(pb, (4.0, y), (20.0, y));
            }
            circle(pb, 9.0, 7.0, 2.0);
            circle(pb, 15.5, 12.0, 2.0);
            circle(pb, 8.0, 17.0, 2.0);
        }
        "rooms" => {
            icon_rr(pb, ox, oy, s, 3.6, 4.2, 20.4, 10.4, 2.8);
            icon_rr(pb, ox, oy, s, 3.6, 13.6, 20.4, 19.8, 2.8);
            circle(pb, 7.3, 7.3, 0.62);
            circle(pb, 7.3, 16.7, 0.62);
        }
        "models" => {
            let pts = [(12.0, 3.0), (20.0, 7.4), (20.0, 16.6), (12.0, 21.0), (4.0, 16.6), (4.0, 7.4)];
            for i in 0..pts.len() {
                line(pb, pts[i], pts[(i + 1) % pts.len()]);
            }
            line(pb, (4.5, 7.6), (12.0, 11.8));
            line(pb, (12.0, 11.8), (19.5, 7.6));
            line(pb, (12.0, 11.8), (12.0, 21.0));
        }
        "history" => {
            let (cx, cy) = p(12.0, 12.0);
            let r = 8.5 * s;
            let mut arc = PathBuilder::new();
            arc.move_to(cx + r * 0.6, cy - r * 0.8);
            arc.cubic_to(cx + r * 1.2, cy - r * 0.2, cx + r, cy + r, cx, cy + r);
            arc.cubic_to(cx - r * 0.7, cy + r, cx - r, cy + r * 0.5, cx - r * 0.9, cy - r * 0.42);
            if let Some(pth) = arc.finish() {
                pb.push_path(&pth);
            }
            line(pb, (3.5, 4.4), (3.5, 9.0));
            line(pb, (3.5, 4.4), (8.1, 4.4));
            line(pb, (12.0, 7.5), (12.0, 12.0));
            line(pb, (12.0, 12.0), (15.0, 14.0));
        }
        "prompt" => {
            line(pb, (5.0, 6.5), (19.0, 6.5));
            line(pb, (5.0, 11.0), (16.0, 11.0));
            line(pb, (5.0, 15.5), (13.0, 15.5));
        }
        "spark" => {
            let pts = [(12.0, 3.5), (14.0, 10.0), (20.5, 12.0), (14.0, 14.0), (12.0, 20.5), (10.0, 14.0), (3.5, 12.0), (10.0, 10.0)];
            for i in 0..pts.len() {
                line(pb, pts[i], pts[(i + 1) % pts.len()]);
            }
        }
        "help" => {
            circle(pb, 12.0, 12.0, 9.0);
            line(pb, (9.4, 9.2), (11.2, 7.8));
            line(pb, (11.2, 7.8), (13.7, 8.6));
            line(pb, (13.7, 8.6), (13.7, 11.1));
            line(pb, (13.7, 11.1), (12.0, 12.0));
            line(pb, (12.0, 12.0), (12.0, 13.8));
            circle(pb, 12.0, 17.0, 0.6);
        }
        "search" => {
            circle(pb, 10.5, 10.5, 6.0);
            line(pb, (15.0, 15.0), (19.5, 19.5));
        }
        "check" => {
            line(pb, (5.0, 12.5), (9.4, 16.8));
            line(pb, (9.4, 16.8), (19.0, 7.0));
        }
        "warn" => {
            line(pb, (12.0, 3.8), (21.0, 19.5));
            line(pb, (21.0, 19.5), (3.0, 19.5));
            line(pb, (3.0, 19.5), (12.0, 3.8));
            line(pb, (12.0, 9.5), (12.0, 14.0));
            circle(pb, 12.0, 16.8, 0.6);
        }
        "info" => {
            circle(pb, 12.0, 12.0, 9.0);
            line(pb, (12.0, 11.0), (12.0, 16.0));
            circle(pb, 12.0, 8.0, 0.6);
        }
        "book" => {
            line(pb, (4.0, 5.5), (10.0, 6.2));
            line(pb, (10.0, 6.2), (12.0, 6.8));
            line(pb, (12.0, 6.8), (14.0, 6.2));
            line(pb, (14.0, 6.2), (20.0, 5.5));
            line(pb, (20.0, 5.5), (20.0, 18.0));
            line(pb, (12.0, 6.8), (12.0, 19.0));
            line(pb, (4.0, 5.5), (4.0, 18.0));
            line(pb, (4.0, 18.0), (10.0, 18.5));
            line(pb, (10.0, 18.5), (12.0, 19.0));
            line(pb, (12.0, 19.0), (14.0, 18.5));
            line(pb, (14.0, 18.5), (20.0, 18.0));
        }
        "clock" => {
            circle(pb, 12.0, 12.0, 9.0);
            line(pb, (12.0, 7.5), (12.0, 12.0));
            line(pb, (12.0, 12.0), (15.0, 14.0));
        }
        "layers" => {
            let pts = [(12.0, 3.5), (20.5, 8.0), (12.0, 12.5), (3.5, 8.0)];
            for i in 0..4 {
                line(pb, pts[i], pts[(i + 1) % 4]);
            }
            line(pb, (3.5, 12.0), (12.0, 16.5));
            line(pb, (12.0, 16.5), (20.5, 12.0));
            line(pb, (3.5, 16.0), (12.0, 20.5));
            line(pb, (12.0, 20.5), (20.5, 16.0));
        }
        "shield" => {
            let pts = [(12.0, 3.5), (19.5, 6.0), (19.5, 11.4), (17.4, 15.9), (12.0, 20.5), (6.6, 15.9), (4.5, 11.4), (4.5, 6.0)];
            for i in 0..pts.len() {
                line(pb, pts[i], pts[(i + 1) % pts.len()]);
            }
            line(pb, (9.0, 12.0), (11.2, 14.2));
            line(pb, (11.2, 14.2), (15.2, 10.0));
        }
        "stats" => {
            line(pb, (4.0, 20.0), (4.0, 10.0));
            line(pb, (10.0, 20.0), (10.0, 4.0));
            line(pb, (16.0, 20.0), (16.0, 13.0));
            line(pb, (22.0, 20.0), (2.0, 20.0));
        }
        "puzzle" => {
            // 简化拼图块轮廓
            let pts = [(10.0, 4.5), (14.0, 4.5), (14.0, 6.0), (17.5, 6.0), (17.5, 9.5), (19.0, 9.5), (19.0, 13.5), (17.5, 13.5), (17.5, 18.5), (13.5, 18.5), (13.5, 20.0), (9.5, 20.0), (9.5, 18.5), (5.0, 18.5), (5.0, 14.0), (6.5, 14.0), (6.5, 10.0), (5.0, 10.0), (5.0, 6.0), (10.0, 6.0)];
            for i in 0..pts.len() {
                line(pb, pts[i], pts[(i + 1) % pts.len()]);
            }
        }
        _ => {
            circle(pb, 12.0, 12.0, 9.0);
            line(pb, (12.0, 11.0), (12.0, 16.0));
            circle(pb, 12.0, 8.0, 0.6);
        }
    }
}

fn draw_icon(
    pm: &mut Pixmap,
    x: f32,
    y: f32,
    size: f32,
    name: &str,
    color: Rgba,
    stroke_w: f32,
    scale: f32,
    tag_outline_only: bool,
) {
    let mut pb = PathBuilder::new();
    let s = (size * scale) / 24.0;
    icon_path(&mut pb, name, x * scale, y * scale, s);
    let Some(path) = pb.finish() else { return };
    let paint = Paint {
        shader: Shader::SolidColor(tcolor(color)),
        anti_alias: true,
        ..Default::default()
    };
    let stroke = Stroke {
        width: stroke_w * scale,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    if tag_outline_only {
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    } else {
        // 圆点等小元素也按描边画（圆头）
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

/// 知微品牌磁贴（翡翠明眸 · 双叶嫩芽）。
///
/// 几何、颜色、线宽与圆角全部来自 [`crate::brand`]，与 WebUI 站点图标
/// （`res/console/icon.svg` / `#i-logo`）逐点一致：平面翡翠牌面 `#007650`、
/// 纸白明眸、薄荷瞳孔与双叶、0.14 白色内描边；不随晨纸/夜墨换色。
fn draw_brand(pm: &mut Pixmap, x: f32, y: f32, size: f32, scale: f32) {
    use crate::brand;
    let k = size * scale / brand::GRID;
    if k <= 0.0 {
        return;
    }
    let ox = x * scale;
    let oy = y * scale;
    let px = |v: f32| ox + v * k;
    let py = |v: f32| oy + v * k;
    let solid = |rgb: [u8; 3], a: u8| -> Paint<'_> {
        Paint {
            shader: Shader::SolidColor(Color::from_rgba8(rgb[0], rgb[1], rgb[2], a)),
            anti_alias: true,
            ..Default::default()
        }
    };
    let push_cubics = |pb: &mut PathBuilder, start: (f32, f32), cubics: &[((f32, f32), (f32, f32), (f32, f32))]| {
        pb.move_to(px(start.0), py(start.1));
        for ((c1x, c1y), (c2x, c2y), (ex, ey)) in cubics {
            pb.cubic_to(px(*c1x), py(*c1y), px(*c2x), py(*c2y), px(*ex), py(*ey));
        }
    };

    // 1) 圆角牌面 #007650（rx=15 / 64 网格）
    let r = brand::TILE_RADIUS * k;
    let (x0, y0, x1, y1) = (ox, oy, ox + brand::GRID * k, oy + brand::GRID * k);
    let mut pb = PathBuilder::new();
    pb.move_to(x0 + r, y0);
    pb.line_to(x1 - r, y0);
    pb.cubic_to(x1 - r + r * KAPPA, y0, x1, y0 + r - r * KAPPA, x1, y0 + r);
    pb.line_to(x1, y1 - r);
    pb.cubic_to(x1, y1 - r + r * KAPPA, x1 - r + r * KAPPA, y1, x1 - r, y1);
    pb.line_to(x0 + r, y1);
    pb.cubic_to(x0 + r - r * KAPPA, y1, x0, y1 - r + r * KAPPA, x0, y1 - r);
    pb.line_to(x0, y0 + r);
    pb.cubic_to(x0, y0 + r - r * KAPPA, x0 + r - r * KAPPA, y0, x0 + r, y0);
    pb.close();
    if let Some(tile) = pb.finish() {
        pm.fill_path(&tile, &solid(brand::TILE_RGB, 255), FillRule::Winding, Transform::identity(), None);
        // 2) 明眸轮廓：纸白描边 4.1，圆头圆角
        let mut eye = PathBuilder::new();
        push_cubics(&mut eye, brand::EYE_START, &brand::EYE_CUBICS);
        eye.close();
        if let Some(path) = eye.finish() {
            let stroke = Stroke {
                width: brand::EYE_STROKE * k,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pm.stroke_path(&path, &solid(brand::INK_RGB, 255), &stroke, Transform::identity(), None);
        }
        // 3) 薄荷瞳孔
        let (cx, cy, pr) = brand::PUPIL;
        let mut pupil = PathBuilder::new();
        pupil.push_circle(px(cx), py(cy), pr * k);
        if let Some(path) = pupil.finish() {
            pm.fill_path(&path, &solid(brand::MINT_RGB, 255), FillRule::Winding, Transform::identity(), None);
        }
        // 4) 双叶嫩芽（大叶 + 小叶，同一薄荷色）
        for (start, cubics) in [
            (brand::LEAF_START, &brand::LEAF_CUBICS[..]),
            (brand::SPROUT_START, &brand::SPROUT_CUBICS[..]),
        ] {
            let mut leaf = PathBuilder::new();
            push_cubics(&mut leaf, start, cubics);
            leaf.close();
            if let Some(path) = leaf.finish() {
                pm.fill_path(&path, &solid(brand::MINT_RGB, 255), FillRule::Winding, Transform::identity(), None);
            }
        }
        // 5) 0.14 白色内描边（0.5 内缩，rx=14.5）
        let ins = brand::RIM_INSET * k;
        let rr = brand::RIM_RADIUS * k;
        let (rx0, ry0, rx1, ry1) = (x0 + ins, y0 + ins, x0 + ins + brand::RIM_SIZE * k, y0 + ins + brand::RIM_SIZE * k);
        let mut rim = PathBuilder::new();
        rim.move_to(rx0 + rr, ry0);
        rim.line_to(rx1 - rr, ry0);
        rim.cubic_to(rx1 - rr + rr * KAPPA, ry0, rx1, ry0 + rr - rr * KAPPA, rx1, ry0 + rr);
        rim.line_to(rx1, ry1 - rr);
        rim.cubic_to(rx1, ry1 - rr + rr * KAPPA, rx1 - rr + rr * KAPPA, ry1, rx1 - rr, ry1);
        rim.line_to(rx0 + rr, ry1);
        rim.cubic_to(rx0 + rr - rr * KAPPA, ry1, rx0, ry1 - rr + rr * KAPPA, rx0, ry1 - rr);
        rim.line_to(rx0, ry0 + rr);
        rim.cubic_to(rx0, ry0 + rr - rr * KAPPA, rx0 + rr - rr * KAPPA, ry0, rx0 + rr, ry0);
        rim.close();
        if let Some(path) = rim.finish() {
            let stroke = Stroke {
                width: brand::RIM_STROKE * k,
                ..Default::default()
            };
            pm.stroke_path(
                &path,
                &solid([brand::RIM_RGBA[0], brand::RIM_RGBA[1], brand::RIM_RGBA[2]], brand::RIM_RGBA[3]),
                &stroke,
                Transform::identity(),
                None,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 解析式投影：圆角矩形 SDF + 平方衰减（只写环带，不读回整面）
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn paint_shadow_px(
    data: &mut [u8], pw: u32, px: i32, py: i32,
    cx: f32, cy: f32, hx: f32, hy: f32, r: f32, spread: f32,
    base_a: f32, sr: f32, sg: f32, sb: f32,
) {
    let fx = px as f32 + 0.5;
    let fy = py as f32 + 0.5;
    let qx = (fx - cx).abs() - hx;
    let qy = (fy - cy).abs() - hy;
    let d = if qx > 0.0 && qy > 0.0 {
        (qx * qx + qy * qy).sqrt()
    } else {
        qx.max(qy)
    } - r;
    let a = shadow_alpha(base_a, d, spread);
    if a <= 0.002 {
        return;
    }
    let o = ((py as u32 * pw + px as u32) * 4) as usize;
    blend_shadow_px(data, o, sr, sg, sb, a);
}

#[inline(always)]
fn blend_shadow_px(data: &mut [u8], o: usize, sr: f32, sg: f32, sb: f32, a: f32) {
    let inv = 1.0 - a;
    // 画布为预乘 RGBA 不透明底：直通混合
    data[o] = (sr * a + data[o] as f32 * inv).min(255.0) as u8;
    data[o + 1] = (sg * a + data[o + 1] as f32 * inv).min(255.0) as u8;
    data[o + 2] = (sb * a + data[o + 2] as f32 * inv).min(255.0) as u8;
}

#[inline(always)]
fn shadow_alpha(base_a: f32, d: f32, spread: f32) -> f32 {
    if d >= spread {
        return 0.0;
    }
    let t = if d <= 0.0 { 0.0 } else { d / spread };
    let f = (1.0 - t) * (1.0 - t);
    base_a * f
}

fn paint_shadow(
    data: &mut [u8],
    pw: u32,
    ph: u32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    dy_logical: f32,
    spread_logical: f32,
    color: Rgba,
    scale: f32,
) {
    let rx0 = x * scale;
    let ry0 = (y + dy_logical) * scale;
    let rw = w * scale;
    let rh = h * scale;
    let r = radius * scale;
    let spread = spread_logical * scale;
    if rw <= 0.0 || rh <= 0.0 || spread <= 0.0 || color.a == 0 {
        return;
    }
    let cx = rx0 + rw / 2.0;
    let cy = ry0 + rh / 2.0;
    let hx = (rw / 2.0 - r).max(0.0);
    let hy = (rh / 2.0 - r).max(0.0);
    let base_a = color.a as f32 / 255.0;
    let sr = color.r as f32;
    let sg = color.g as f32;
    let sb = color.b as f32;
    let bx0 = (rx0 - spread).floor().max(0.0) as i32;
    let bx1 = (rx0 + rw + spread).ceil().min(pw as f32) as i32;
    let by0 = (ry0 - spread).floor().max(0.0) as i32;
    let by1 = (ry0 + rh + spread).ceil().min(ph as f32) as i32;
    let card_y0 = (y * scale) - spread;
    let card_y1 = (y + h) * scale + spread;
    let band_x0 = (rx0 - spread).floor().max(0.0) as i32;
    let band_x1 = (rx0 + rw + spread).ceil().min(pw as f32) as i32;
    // 左/右窄带（卡身高度内只扫两侧环带）
    let side_l0 = band_x0;
    let side_l1 = (rx0 + 2.0).ceil().min(pw as f32) as i32;
    let side_r0 = (rx0 + rw - 2.0).floor().max(0.0) as i32;
    let side_r1 = band_x1;

    // 中段列（qx <= 0，两侧圆角之外）在顶/底带内 alpha 只取决于 qy：
    // 预先收缩 1px 边界由 paint_px 兜底，避免浮点边界误差改变像素。
    let safe0 = ((cx - hx - 0.5) + 1.0).ceil() as i32;
    let safe1 = ((cx + hx - 0.5) - 1.0).floor() as i32;
    let mid0 = safe0.max(bx0);
    let mid1_excl = (safe1 + 1).min(bx1).max(mid0);
    let has_mid = mid1_excl > mid0;

    // 两侧窄带：qy<=0 的行里 alpha 只取决于 qx，提前算好每列 alpha。
    let build_side = |range: std::ops::Range<i32>| -> Vec<(i32, f32)> {
        let mut out = Vec::new();
        for px in range {
            let fx = px as f32 + 0.5;
            let qx = (fx - cx).abs() - hx;
            let a = shadow_alpha(base_a, qx - r, spread);
            if a > 0.002 {
                out.push((px, a));
            }
        }
        out
    };
    let left_side = build_side(side_l0..side_l1);
    let right_side = build_side(side_r0..side_r1);

    for py in by0..by1 {
        let fy = py as f32 + 0.5;
        let qy = (fy - cy).abs() - hy;
        let row_base = (py as usize) * pw as usize * 4;
        if fy < card_y0 || fy > card_y1 {
            // 顶 / 底整条带：两侧圆角区逐像素，中段恒定 alpha 向量化混合
            if has_mid {
                for px in bx0..mid0 {
                    paint_shadow_px(data, pw, px, py, cx, cy, hx, hy, r, spread, base_a, sr, sg, sb);
                }
                let a_mid = if qy > 0.0 { shadow_alpha(base_a, qy - r, spread) } else { base_a };
                if a_mid > 0.002 {
                    let inv = 1.0 - a_mid;
                    let mut o = row_base + mid0 as usize * 4;
                    for _ in mid0..mid1_excl {
                        data[o] = (sr * a_mid + data[o] as f32 * inv).min(255.0) as u8;
                        data[o + 1] = (sg * a_mid + data[o + 1] as f32 * inv).min(255.0) as u8;
                        data[o + 2] = (sb * a_mid + data[o + 2] as f32 * inv).min(255.0) as u8;
                        o += 4;
                    }
                }
                for px in mid1_excl..bx1 {
                    paint_shadow_px(data, pw, px, py, cx, cy, hx, hy, r, spread, base_a, sr, sg, sb);
                }
            } else {
                for px in bx0..bx1 {
                    paint_shadow_px(data, pw, px, py, cx, cy, hx, hy, r, spread, base_a, sr, sg, sb);
                }
            }
        } else if qy <= 0.0 {
            // 卡身中段行：两侧窄带按列恒定 alpha 直接混合
            for &(px, a) in &left_side {
                let o = row_base + px as usize * 4;
                blend_shadow_px(data, o, sr, sg, sb, a);
            }
            for &(px, a) in &right_side {
                let o = row_base + px as usize * 4;
                blend_shadow_px(data, o, sr, sg, sb, a);
            }
        } else {
            for px in side_l0..side_l1 {
                paint_shadow_px(data, pw, px, py, cx, cy, hx, hy, r, spread, base_a, sr, sg, sb);
            }
            for px in side_r0..side_r1 {
                paint_shadow_px(data, pw, px, py, cx, cy, hx, hy, r, spread, base_a, sr, sg, sb);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 入口：Page → PNG
// ---------------------------------------------------------------------------

pub fn render_png(page: &Page, book: &FontBook, scale: f32) -> Result<Vec<u8>, String> {
    let scale = scale.clamp(1.0, 4.0);
    let pw = (page.width * scale).round().max(1.0) as u32;
    let ph = (page.height * scale).round().max(1.0) as u32;
    if pw > 4000 || ph > 72_000 || (pw as u64) * (ph as u64) > 40_000_000 {
        return Err("卡片尺寸超出像素预算".into());
    }
    let t_alloc = std::time::Instant::now();
    let size = tiny_skia::IntSize::from_wh(pw, ph).ok_or("画布尺寸非法")?;
    let len = pw as usize * ph as usize * 4;
    let mut buf = SCRATCH.with(|cell| cell.borrow_mut().take()).unwrap_or_default();
    if buf.len() != len {
        buf.clear();
        buf.resize(len, 0);
    }
    // 快速铺纸面：u32 模式写（向量化），替代逐像素浮点转换
    let bg = page.backdrop;
    let pat = [bg.r, bg.g, bg.b, 255u8];
    for px in buf.chunks_exact_mut(4) {
        px.copy_from_slice(&pat);
    }
    let mut pm = Pixmap::from_vec(buf, size).ok_or("无法分配画布")?;
    let t_alloc_d = t_alloc.elapsed();
    let stride = pw as usize;
    let mut warnings: Vec<String> = Vec::new();
    let profile = std::env::var_os("ACUMEN_FOLIO_DEBUG").is_some();
    // 投影先画（位于所有内容之下），解析式 SDF 只扫描卡外环带
    let t_sh = std::time::Instant::now();
    for op in &page.ops {
        if let OpKind::Shadow { x, y, w, h, radius, dy, spread, color } = &op.kind {
            paint_shadow(pm.data_mut(), pw, ph, *x, *y, *w, *h, *radius, *dy, *spread, *color, scale);
        }
    }
    let t_sh_d = t_sh.elapsed();
    let t_paint = std::time::Instant::now();
    let mut t_shape = std::time::Duration::ZERO;
    let mut t_shadow = std::time::Duration::ZERO;
    let mut t_card = std::time::Duration::ZERO;
    let mut t_text = std::time::Duration::ZERO;
    let mut t_icon = std::time::Duration::ZERO;
    let mut n_text = 0usize;
    let mut n_shape = 0usize;

    for op in &page.ops {
        let t_op = std::time::Instant::now();
        match &op.kind {
            OpKind::Shape(s) => {
                let Some(path) = rounded_path(s, scale) else { continue };
                if let Some(fill) = s.fill {
                    let paint = Paint {
                        shader: Shader::SolidColor(tcolor(fill)),
                        anti_alias: true,
                        ..Default::default()
                    };
                    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }
                if let Some(st) = s.stroke {
                    let sw = st.width * scale;
                    let mut stroke = Stroke {
                        width: sw,
                        line_join: LineJoin::Round,
                        ..Default::default()
                    };
                    let odd = (sw.round() as i32) % 2 == 1 && (sw - sw.round()).abs() < 0.01;
                    if let Some((a, b)) = s.dash {
                        if let Some(d) = tiny_skia::StrokeDash::new(vec![a * scale, b * scale], 0.0) {
                            stroke.dash = Some(d);
                            stroke.line_cap = LineCap::Butt;
                        }
                    }
                    let paint = Paint {
                        shader: Shader::SolidColor(tcolor(st.color)),
                        anti_alias: true,
                        ..Default::default()
                    };
                    let ts = if odd {
                        Transform::from_translate(0.5, 0.5)
                    } else {
                        Transform::identity()
                    };
                    pm.stroke_path(&path, &paint, &stroke, ts, None);
                }
            }
            OpKind::Text(t) => {
                draw_text(pm.data_mut(), stride, book, t, scale, &mut warnings);
                // 下划线 / 删除线
                for run in &t.runs {
                    if !run.underline && !run.strike {
                        continue;
                    }
                    // 用近似字号与基线位置定位装饰线
                    let baseline = run.glyphs.iter().map(|g| g.y).fold(f32::MIN, f32::max);
                    let sizes = run.size;
                    let mut draw_bar = |y: f32, h: f32| {
                        let s = ShapeOp {
                            x: run.x0,
                            y,
                            w: (run.x1 - run.x0).max(1.0),
                            h,
                            radii: [0.0; 4],
                            cut_br: 0.0,
                            fill: Some(run.color),
                            stroke: None,
                            dash: None,
                        };
                        if let Some(p) = rounded_path(&s, scale) {
                            let paint = Paint {
                                shader: Shader::SolidColor(tcolor(run.color)),
                                anti_alias: true,
                                ..Default::default()
                            };
                            pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                        }
                    };
                    if run.underline {
                        draw_bar(baseline + sizes * 0.10, (sizes * 0.065).max(0.8));
                    }
                    if run.strike {
                        draw_bar(baseline - sizes * 0.30, (sizes * 0.06).max(0.8));
                    }
                }
            }
            OpKind::Icon {
                x,
                y,
                size,
                name,
                color,
                stroke,
            } => {
                draw_icon(&mut pm, *x, *y, *size, name, *color, *stroke, scale, false);
            }
            OpKind::Brand { x, y, size } => {
                draw_brand(&mut pm, *x, *y, *size, scale);
            }
            OpKind::Shadow { .. } => {}
        }
        let dt = t_op.elapsed();
        match &op.kind {
            OpKind::Shape(_) => {
                t_shape += dt;
                n_shape += 1;
                match op.tag {
                    Tag::Shadow => t_shadow += dt,
                    Tag::Card => t_card += dt,
                    _ => {}
                }
            }
            OpKind::Text(_) => { t_text += dt; n_text += 1; }
            OpKind::Icon { .. } | OpKind::Brand { .. } => t_icon += dt,
            OpKind::Shadow { .. } => {}
        }
    }
    if !warnings.is_empty() && profile {
        eprintln!("folio warnings: {:?}", &warnings[..warnings.len().min(8)]);
    }
    let t_paint_total = t_paint.elapsed();

    // 预乘 RGBA → 不透明 RGB（alpha 恒为 255）：复用线程缓冲 + NEON 去交织
    let t_conv = std::time::Instant::now();
    let data = pm.data();
    let rgb_len = pw as usize * ph as usize * 3;
    let mut rgb = SCRATCH_RGB.with(|cell| cell.borrow_mut().take()).unwrap_or_default();
    if rgb.len() != rgb_len {
        rgb.clear();
        rgb.resize(rgb_len, 0);
    }
    rgba_to_rgb(data, &mut rgb);
    let t_conv_d = t_conv.elapsed();
    let t_enc = std::time::Instant::now();
    let out = encode_png(&rgb, pw, ph);
    let t_enc_d = t_enc.elapsed();
    SCRATCH_RGB.with(|cell| *cell.borrow_mut() = Some(rgb));
    // 归还画布缓冲供下一次复用（避免反复清零 5MB 级内存）
    let recycled = pm.take();
    SCRATCH.with(|cell| *cell.borrow_mut() = Some(recycled));
    if profile {
        eprintln!(
            "folio profile {}x{} alloc={:.2} sh={:.2} paint={:.2}ms (shape={:.2}/{} card={:.2} text={:.2}/{} icon={:.2}) rgb={:.2} png_enc={:.2} bytes={}",
            pw, ph,
            t_alloc_d.as_secs_f64() * 1000.0,
            t_sh_d.as_secs_f64() * 1000.0,
            t_paint_total.as_secs_f64() * 1000.0,
            t_shape.as_secs_f64() * 1000.0, n_shape,
            t_card.as_secs_f64() * 1000.0,
            t_text.as_secs_f64() * 1000.0, n_text,
            t_icon.as_secs_f64() * 1000.0,
            t_conv_d.as_secs_f64() * 1000.0,
            t_enc_d.as_secs_f64() * 1000.0,
            out.as_ref().map(|v| v.len()).unwrap_or(0),
        );
    }
    out
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
    static SCRATCH_RGB: std::cell::RefCell<Option<Vec<u8>>> = const { std::cell::RefCell::new(None) };
}

/// RGBA → RGB 去交织：aarch64 走 NEON `vld4q_u8` + `vst3q_u8`（16 像素/拍），其余走标量循环。
fn rgba_to_rgb(src: &[u8], dst: &mut [u8]) {
    #[cfg(target_arch = "aarch64")]
    {
        use core::arch::aarch64::*;
        let pixels = src.len() / 4;
        let chunks = pixels / 16;
        unsafe {
            let mut sp = src.as_ptr();
            let mut dp = dst.as_mut_ptr();
            for _ in 0..chunks {
                let px = vld4q_u8(sp);
                let out = uint8x16x3_t(px.0, px.1, px.2);
                vst3q_u8(dp, out);
                sp = sp.add(64);
                dp = dp.add(48);
            }
            let mut i = chunks * 16;
            while i < pixels {
                *dp.add(0) = *sp.add(0);
                *dp.add(1) = *sp.add(1);
                *dp.add(2) = *sp.add(2);
                sp = sp.add(4);
                dp = dp.add(3);
                i += 1;
            }
        }
        return;
    }
    #[allow(unreachable_code)]
    {
        for (i, px) in src.chunks_exact(4).enumerate() {
            let o = i * 3;
            dst[o] = px[0];
            dst[o + 1] = px[1];
            dst[o + 2] = px[2];
        }
    }
}

fn encode_png(rgb: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut out: Vec<u8> = Vec::with_capacity(rgb.len() / 2 + 1024);
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        // 自适应滤波每行要试 5 种过滤器，是速报卡渲染最大单项耗时（960×3279：20.5ms）。
        // 卡片画面以纸面/纯色块/发丝线为主，固定 Paeth 过滤 + Fast 压缩把编码压到 ~11.9ms，
        // PNG 体积仅 +1.2%（882KB→892KB）；配合阴影带状混合优化，速报卡 43→32ms。
        enc.set_filter(png::Filter::Paeth);
        let mut writer = enc.write_header().map_err(|e| format!("png header: {e}"))?;
        writer
            .write_image_data(rgb)
            .map_err(|e| format!("png encode: {e}"))?;
    }
    Ok(out)
}
