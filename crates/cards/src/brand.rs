//! 知微品牌标志「翡翠明眸 · 双叶嫩芽」——卡片与 WebUI 站点图标的唯一同源几何。
//!
//! 权威参照：`res/console/icon.svg`（由 `scripts/make-icons.py` 生成，同一份标记同步到
//! WebUI `#i-logo`、favicon / PWA 全套资产与宿主兜底页）。本模块：
//! - `LOGO_INNER` 与 WebUI `#i-logo` symbol 逐字符一致，供 HTML 镜像与 HTML 卡片内联；
//! - 几何常量供 `folio::paint::draw_brand` 用 tiny-skia 原生直绘同一图形；
//! - 单元测试同时锁定「SVG 文本同源」与「光栅像素同源」，两侧任一漂移都会立即失败。

/// 品牌图标网格边长（viewBox 0 0 64 64）。
pub const GRID: f32 = 64.0;
/// 牌面圆角（SVG `<rect rx>`）。
pub const TILE_RADIUS: f32 = 15.0;
/// 牌面主色：Lumen 澄明强调色 `#007650`（与 WebUI `--accent` 同值）。
pub const TILE_RGB: [u8; 3] = [0x00, 0x76, 0x50];
/// 明眸线条与纸白高光 `#F7FEFA`。
pub const INK_RGB: [u8; 3] = [0xF7, 0xFE, 0xFA];
/// 瞳孔与双叶薄荷 `#A7F3D0`。
pub const MINT_RGB: [u8; 3] = [0xA7, 0xF3, 0xD0];
/// 内描边白色（`stroke-opacity="0.14"`，8-bit 预乘 0.14 × 255 ≈ 36）。
pub const RIM_RGBA: [u8; 4] = [255, 255, 255, 36];
/// 内描边圆角（0.5 内缩后的 63×63 圆角）。
pub const RIM_RADIUS: f32 = 14.5;
/// 内描边内缩与边长。
pub const RIM_INSET: f32 = 0.5;
pub const RIM_SIZE: f32 = 63.0;
/// 内描边线宽（viewBox 单位）。
pub const RIM_STROKE: f32 = 1.0;
/// 明眸线宽（`stroke-width="4.1"`，圆头圆角）。
pub const EYE_STROKE: f32 = 4.1;

/// 明眸闭合路径（起点 + 4 段三次贝塞尔）。
pub const EYE_START: (f32, f32) = (13.1, 33.7);
pub const EYE_CUBICS: [((f32, f32), (f32, f32), (f32, f32)); 4] = [
    ((17.7, 25.5), (24.1, 21.2), (32.0, 21.2)),
    ((39.9, 21.2), (46.3, 25.5), (50.9, 33.7)),
    ((46.3, 41.9), (39.9, 46.1), (32.0, 46.1)),
    ((24.1, 46.1), (17.7, 41.9), (13.1, 33.7)),
];

/// 种子瞳孔：圆心 x / y / 半径。
pub const PUPIL: (f32, f32, f32) = (32.0, 33.4, 6.3);

/// 右侧大叶（起点 + 2 段三次贝塞尔）。
pub const LEAF_START: (f32, f32) = (34.4, 21.5);
pub const LEAF_CUBICS: [((f32, f32), (f32, f32), (f32, f32)); 2] = [
    ((34.8, 16.9), (38.2, 13.4), (43.4, 12.7)),
    ((42.9, 17.6), (39.8, 21.0), (34.4, 21.5)),
];

/// 右侧小叶（起点 + 2 段三次贝塞尔）。
pub const SPROUT_START: (f32, f32) = (34.9, 22.2);
pub const SPROUT_CUBICS: [((f32, f32), (f32, f32), (f32, f32)); 2] = [
    ((33.6, 18.9), (34.0, 15.8), (36.1, 13.1)),
    ((38.0, 16.0), (37.8, 19.8), (34.9, 22.2)),
];

/// 品牌标记内部 SVG（不含外层 `<svg>`），与 WebUI `#i-logo` symbol、`icon.svg` 逐字符一致。
/// 改动时必须同步运行 `scripts/make-icons.py` 并让 `brand::tests` 全部通过。
pub const LOGO_INNER: &str = r##"<rect width="64" height="64" rx="15" fill="#007650"/><g transform="translate(32 32) scale(1.0000) translate(-32 -32)"><path d="M13.1 33.7C17.7 25.5 24.1 21.2 32 21.2C39.9 21.2 46.3 25.5 50.9 33.7C46.3 41.9 39.9 46.1 32 46.1C24.1 46.1 17.7 41.9 13.1 33.7Z" fill="none" stroke="#F7FEFA" stroke-width="4.1" stroke-linecap="round" stroke-linejoin="round"/><circle cx="32" cy="33.4" r="6.3" fill="#A7F3D0"/><path d="M34.4 21.5C34.8 16.9 38.2 13.4 43.4 12.7C42.9 17.6 39.8 21 34.4 21.5Z" fill="#A7F3D0"/><path d="M34.9 22.2C33.6 18.9 34 15.8 36.1 13.1C38 16 37.8 19.8 34.9 22.2Z" fill="#A7F3D0"/></g><rect x=".5" y=".5" width="63" height="63" rx="14.5" fill="none" stroke="#FFFFFF" stroke-opacity="0.14"/>"##;

/// 知微品牌磁贴 SVG（与 WebUI 站点图标 / `#i-logo` 同源，无渐变、无外链）。
pub fn brand_tile(class: &str) -> String {
    format!(
        r#"<svg class="{class}" viewBox="0 0 64 64" aria-hidden="true">{LOGO_INNER}</svg>"#,
        class = class,
        LOGO_INNER = LOGO_INNER
    )
}

/// 历史兼容：旧版渐变标志需要在页面放一份 `<defs>`；Lumen 澄明平面标志不依赖任何 defs，
/// 保留空串函数让既有调用方（HTML 卡片模板）无需条件分支。
pub fn brand_defs() -> &'static str {
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    fn webui_icon_inner() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../res/console/icon.svg");
        let svg = std::fs::read_to_string(path).expect("res/console/icon.svg");
        let open_end = svg.find('>').expect("svg open tag");
        let close = svg.rfind("</svg>").expect("svg close tag");
        svg[open_end + 1..close].trim().to_string()
    }

    fn webui_symbol_inner() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../res/console/index.html");
        let html = std::fs::read_to_string(path).expect("res/console/index.html");
        let marker = r#"<symbol id="i-logo" viewBox="0 0 64 64">"#;
        let start = html.find(marker).expect("i-logo symbol") + marker.len();
        let end = html[start..].find("</symbol>").expect("i-logo end") + start;
        html[start..end].to_string()
    }

    #[test]
    fn brand_tile_matches_webui_icon_svg_byte_for_byte() {
        assert_eq!(LOGO_INNER, webui_icon_inner());
        assert_eq!(LOGO_INNER, webui_symbol_inner());
    }

    #[test]
    fn brand_tile_is_flat_and_self_contained() {
        let svg = brand_tile("brand-tile");
        assert!(svg.starts_with(r#"<svg class="brand-tile" viewBox="0 0 64 64" aria-hidden="true">"#));
        assert!(svg.contains(LOGO_INNER));
        for banned in ["url(#", "Gradient", "opacity=\"."] {
            assert!(!svg.contains(banned), "legacy gradient residue: {banned}");
        }
        assert!(brand_defs().is_empty());
    }

    #[test]
    fn native_brand_raster_matches_webui_icon() {
        // 原生 tiny-skia 直绘 vs resvg 渲染权威 icon.svg，逐像素比对（同机同 AA 引擎）。
        use crate::folio::paint::{Op, OpKind, Page, Tag};
        use crate::folio::tokens::Palette;

        let size = 63.0_f32;
        let scale = 4.0_f32;
        let pal = Palette::DAY;
        let page = Page {
            width: size,
            height: size,
            backdrop: pal.paper,
            ops: vec![Op {
                tag: Tag::Chrome,
                kind: OpKind::Brand { x: 0.0, y: 0.0, size },
            }],
        };
        let png = crate::folio::render_png(&page, &crate::folio::fonts().expect("fonts"), scale).expect("render native brand");
        let mut dec = png::Decoder::new(std::io::Cursor::new(&png));
        dec.set_transformations(png::Transformations::STRIP_16);
        let mut reader = dec.read_info().expect("png info");
        let mut buf = vec![0u8; reader.output_buffer_size().expect("png buffer")];
        let info = reader.next_frame(&mut buf).expect("png frame");
        let native = &buf[..info.buffer_size()];
        let w = info.width as usize;
        let h = info.height as usize;
        assert_eq!((w, h), ((size * scale).round() as usize, (size * scale).round() as usize));

        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 64 64">{LOGO_INNER}</svg>"#,
            size = size * scale,
        );
        let tree = usvg::Tree::from_str(&svg, &usvg::Options::default()).expect("parse webui icon");
        let mut pm = tiny_skia::Pixmap::new(w as u32, h as u32).expect("pixmap");
        let paper = tiny_skia::Color::from_rgba8(pal.paper.r, pal.paper.g, pal.paper.b, 255);
        pm.fill(paper);
        resvg::render(&tree, tiny_skia::Transform::default(), &mut pm.as_mut());
        let data = pm.data();

        let mut sum = 0u64;
        let mut max = 0u64;
        let mut n = 0u64;
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                // pixmap 为预乘 RGBA 且整面不透明（纸面 alpha=255），RGB 即最终像素
                let (sr, sg, sb) = (data[o] as i64, data[o + 1] as i64, data[o + 2] as i64);
                let no = (y * w + x) * 3;
                let (nr, ng, nb) = (native[no] as i64, native[no + 1] as i64, native[no + 2] as i64);
                for (a, b) in [(sr, nr), (sg, ng), (sb, nb)] {
                    let d = (a - b).unsigned_abs();
                    sum += d;
                    max = max.max(d);
                    n += 1;
                }
            }
        }
        let mean = sum as f64 / n as f64;
        println!("native brand vs webui icon @{}x{}: mean_abs_diff={mean:.4} max_diff={max}", w, h);
        assert!(mean < 0.15, "native brand vs WebUI icon mean abs diff {mean:.3} (max {max})");
        assert!(max <= 96, "native brand vs WebUI icon outlier pixel diff {max}");
    }
}
