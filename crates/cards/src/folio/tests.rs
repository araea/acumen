//! Folio 2030 设计系统不变量测试：令牌对比度、断行禁则、排版审计、镜像结构。

use super::kit::{Doc, TextStyle};
use super::md::parse_inline;
use super::md_render::{render_markdown, MdStyle};
use super::mirror::{card_fragment, page_html, MirrorOpts};
use super::paint::{Op, OpKind, Page, TextOp, TextRunOp, Tag};
use super::text::{self, Align, StyledSpan};
use super::tokens::*;
use super::{audit_page, fonts};

fn assert_pairs(_pal: &Palette, name: &str, pairs: &[(&str, Rgba, Rgba)]) {
    for (label, fg, bg) in pairs {
        let ratio = fg.contrast(*bg);
        assert!(
            ratio >= 4.5,
            "{name}: {label} contrast {ratio:.2} < 4.5 ({:?} on {:?})",
            fg,
            bg
        );
    }
}

#[test]
fn tokens_meet_wcag_aa_day_and_night() {
    for (name, p) in [("day", Palette::DAY), ("night", Palette::NIGHT)] {
        assert_pairs(
            &p,
            name,
            &[
                ("ink/sheet", p.ink, p.sheet),
                ("ink/well", p.ink, p.well),
                ("ink/paper", p.ink, p.paper),
                ("muted/sheet", p.ink_muted, p.sheet),
                ("muted/well", p.ink_muted, p.well),
                ("faint/sheet", p.ink_faint, p.sheet),
                ("faint/well", p.ink_faint, p.well),
                ("accent_strong/sheet", p.accent_strong, p.sheet),
                ("accent_strong/well", p.accent_strong, p.well),
                ("accent_strong/accent_soft", p.accent_strong, p.accent_soft),
                ("on_accent_tint/accent_tint", p.on_accent_tint, p.accent_tint),
                ("on_accent/accent", p.on_accent, p.accent),
                ("on_accent/accent_strong", p.on_accent, p.accent_strong),
                ("seal/on_seal", p.seal, p.on_seal),
                ("on_seal/seal", p.on_seal, p.seal),
                ("inverse_ink/inverse", p.inverse_ink, p.inverse),
                ("inverse_faint/inverse", p.inverse_faint, p.inverse),
                ("code_kw/inverse", p.code_kw, p.inverse),
                ("code_str/inverse", p.code_str, p.inverse),
                ("code_num/inverse", p.code_num, p.inverse),
                ("code_com/inverse", p.code_com, p.inverse),
                ("code_punct/inverse", p.code_punct, p.inverse),
            ],
        );
        for (tone, tc) in [
            ("info", p.info),
            ("success", p.success),
            ("warn", p.warn),
            ("danger", p.danger),
        ] {
            assert_pairs(
                &p,
                &format!("{name}:{tone}"),
                &[("fg/bg", tc.fg, tc.bg), ("fg/well", tc.fg, p.well)],
            );
            // 图形条属于非文本元素：按 WCAG 1.4.11 要求 ≥ 3:1
            let bar_ratio = tc.bar.contrast(tc.bg);
            assert!(bar_ratio >= 3.0, "{name}:{tone} bar/bg {bar_ratio:.2} < 3.0");
        }
    }
}

#[test]
fn kinsoku_prevents_leading_punctuation() {
    let Ok(book) = fonts() else { return };
    let one = book;
    // 宽度约 3 个汉字：强制在标点前折行时，标点必须跟随上一字一起换行
    let span = StyledSpan::new("甲乙丙，丁戊己。庚辛壬！", Role::Sans, 15.0, 400, Rgba::hex(0));
    let lines = text::layout_rich(one, &[span], 50.0, 25.0, Align::Left);
    assert!(lines.len() >= 2, "expected wrap, got {}", lines.len());
    for l in &lines {
        let first_line_text: String = l.items.iter().map(|i| i.text.as_str()).collect();
        let first = first_line_text.chars().next().unwrap_or(' ');
        assert!(
            !matches!(first, '，' | '。' | '！' | '？' | '、' | '；' | '：'),
            "line starts with forbidden punctuation: {first_line_text:?}"
        );
        assert!(l.width <= 50.0 + 0.6, "line overflow: {} > 50", l.width);
    }
}

#[test]
fn long_unbreakable_word_wraps_without_overflow() {
    let Ok(book) = fonts() else { return };
    let text = "A".repeat(120);
    let span = StyledSpan::new(text.clone(), Role::Mono, 13.0, 400, Rgba::hex(0));
    let lines = text::layout_rich(book, &[span], 100.0, 22.0, Align::Left);
    assert!(lines.len() > 3);
    let joined: String = lines.iter().flat_map(|l| l.items.iter().map(|i| i.text.clone())).collect();
    assert_eq!(joined, text);
    for l in &lines {
        assert!(l.width <= 100.0 + 8.0, "line too wide: {}", l.width);
    }
}

#[test]
fn code_span_reserves_chip_padding() {
    let Ok(book) = fonts() else { return };
    let plain = StyledSpan::new("abc", Role::Sans, 15.0, 400, Rgba::hex(0));
    let mut code = StyledSpan::new("abc", Role::Mono, 15.0, 700, Rgba::hex(0));
    code.code = true;
    let lp = text::layout_rich(book, &[plain], 400.0, 25.0, Align::Left);
    let lc = text::layout_rich(book, &[code], 400.0, 25.0, Align::Left);
    assert_eq!(lp.len(), 1);
    assert_eq!(lc.len(), 1);
    let cw = lc[0].width;
    let gw: f32 = lc[0].items[0].glyphs.iter().map(|g| g.dx).fold(0.0, f32::max) + 1.0;
    assert!(cw >= gw + 7.0, "code chip lacks padding: width={cw} glyphs={gw}");
}

#[test]
fn audit_detects_overlap_and_out_of_column_text() {
    let mk_text = |x: f32, y: f32| {
        Op {
            tag: Tag::Content,
            kind: OpKind::Text(TextOp {
                runs: vec![TextRunOp {
                    color: Rgba::hex(0),
                    size: 15.0,
                    role: Role::Sans,
                    weight: 400,
                    underline: false,
                    strike: false,
                    x0: x,
                    x1: x + 100.0,
                    glyphs: vec![],
                    text: "x".into(),
                }],
                line_box: super::paint::Bounds::new(x, y, x + 100.0, y + 24.0),
                class: "probe",
                reveal: 0,
            }),
        }
    };
    let mut page = Page {
        width: 480.0,
        height: 400.0,
        backdrop: Palette::DAY.paper,
        ops: vec![mk_text(CONTENT_X, 60.0), mk_text(CONTENT_X + 20.0, 70.0)],
    };
    let v = audit_page(&page);
    assert!(v.iter().any(|x| x.rule == "text-overlap"), "{v:?}");
    page.ops.push(mk_text(430.0, 200.0));
    let v = audit_page(&page);
    assert!(v.iter().any(|x| x.rule == "text-out-of-column"), "{v:?}");
}

#[test]
fn mirror_projects_ops_with_single_brand_and_anim_bands() {
    let Ok(book) = fonts() else { return };
    let pal = Palette::DAY;
    let mut doc = Doc::new(book, pal);
    let st = TextStyle::new(Role::Serif, 29.0, 900, pal.ink);
    doc.text_baseline(Tag::Hero, CONTENT_X, 112.0, "测试标题", &st, "hero-title", 1);
    let bst = TextStyle::new(Role::Serif, 16.5, 900, pal.ink);
    doc.text_baseline(Tag::Chrome, CONTENT_X, 34.0, "知微", &bst, "brand-name", 0);
    let spans = super::kit::inline_spans(&parse_inline("**粗体** 与 `a<b`"), 15.0, 400, pal.ink, pal.accent_strong, pal.accent_strong, pal.accent_soft);
    let md_h = render_markdown(&mut doc, CONTENT_X, 130.0, CONTENT_W, "## 小标题\n\n正文段落。", &MdStyle::from_pal(&pal, 15.0, 25.5), 2);
    assert!(md_h > 40.0);
    let ph = doc.paragraph(Tag::Content, CONTENT_X, 300.0, CONTENT_W, &spans, 25.0, Align::Left, "md-p", pal.accent_soft, 2);
    assert!(ph > 20.0);
    let page = Page {
        width: CARD_WIDTH,
        height: 460.0,
        backdrop: pal.paper,
        ops: doc.ops,
    };
    assert!(audit_page(&page).is_empty(), "{:?}", audit_page(&page));
    let html = page_html(
        &page,
        &pal,
        &MirrorOpts {
            dark: false,
            kicker_en: "AI REPLY",
            animate: true,
        },
    );
    assert_eq!(html.matches("brand-name").count(), 1);
    assert!(html.contains(">知微</div>"));
    assert!(html.contains("data-band="));
    assert!(html.contains("folio-rise"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("kicker-en"));
    let frag = card_fragment(
        &page,
        &pal,
        &MirrorOpts {
            dark: false,
            kicker_en: "AI REPLY",
            animate: false,
        },
    );
    assert!(frag.starts_with("<div class=\"card folio"));
    assert!(!frag.contains("data-band="));
    assert!(frag.contains("测试标题"));
    assert!(frag.contains("粗体"));
    assert!(frag.contains("a&lt;b"));
}
