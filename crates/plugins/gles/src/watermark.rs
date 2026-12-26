//! 打印 PDF 的门号大字水印：深灰矢量轮廓画在原内容下方，不改原页内容、不栅格化。

use std::fmt::Write as _;

const GLYPHS: &[(char, i32, &str)] = &[
    (
        '0',
        590,
        "M 295 -14 C 446 -14 546 118 546 374 C 546 628 446 754 295 754 C 144 754 44 629 44 374 C 44 118 144 -14 295 -14 Z M 295 101 C 231 101 183 165 183 374 C 183 580 231 641 295 641 C 359 641 406 580 406 374 C 406 165 359 101 295 101 Z",
    ),
    (
        '1',
        590,
        "M 82 0 L 527 0 L 527 120 L 388 120 L 388 741 L 279 741 C 232 711 182 692 107 679 L 107 587 L 242 587 L 242 120 L 82 120 Z",
    ),
    (
        '2',
        590,
        "M 43 0 L 539 0 L 539 124 L 379 124 C 344 124 295 120 257 115 C 392 248 504 392 504 526 C 504 664 411 754 271 754 C 170 754 104 715 35 641 L 117 562 C 154 603 198 638 252 638 C 323 638 363 592 363 519 C 363 404 245 265 43 85 Z",
    ),
    (
        '3',
        590,
        "M 273 -14 C 415 -14 534 64 534 200 C 534 298 470 360 387 383 L 387 388 C 465 419 510 477 510 557 C 510 684 413 754 270 754 C 183 754 112 719 48 664 L 124 573 C 167 614 210 638 263 638 C 326 638 362 604 362 546 C 362 479 318 433 183 433 L 183 327 C 343 327 386 282 386 209 C 386 143 335 106 260 106 C 192 106 139 139 95 182 L 26 89 C 78 30 157 -14 273 -14 Z",
    ),
    (
        '4',
        590,
        "M 337 0 L 474 0 L 474 192 L 562 192 L 562 304 L 474 304 L 474 741 L 297 741 L 21 292 L 21 192 L 337 192 Z M 337 304 L 164 304 L 279 488 C 300 528 320 569 338 609 L 343 609 C 340 565 337 498 337 455 Z",
    ),
    (
        '5',
        590,
        "M 277 -14 C 412 -14 535 81 535 246 C 535 407 432 480 307 480 C 273 480 247 474 218 460 L 232 617 L 501 617 L 501 741 L 105 741 L 85 381 L 152 338 C 196 366 220 376 263 376 C 337 376 388 328 388 242 C 388 155 334 106 257 106 C 189 106 136 140 94 181 L 26 87 C 82 32 159 -14 277 -14 Z",
    ),
    (
        '6',
        590,
        "M 316 -14 C 442 -14 548 82 548 234 C 548 392 459 466 335 466 C 288 466 225 438 184 388 C 191 572 260 636 346 636 C 388 636 433 611 459 582 L 537 670 C 493 716 427 754 336 754 C 187 754 50 636 50 360 C 50 100 176 -14 316 -14 Z M 187 284 C 224 340 269 362 308 362 C 372 362 414 322 414 234 C 414 144 369 97 313 97 C 251 97 201 149 187 284 Z",
    ),
    (
        '7',
        590,
        "M 186 0 L 334 0 C 347 289 370 441 542 651 L 542 741 L 50 741 L 50 617 L 383 617 C 242 421 199 257 186 0 Z",
    ),
    (
        '8',
        590,
        "M 295 -14 C 444 -14 544 72 544 184 C 544 285 488 345 419 382 L 419 387 C 467 422 514 483 514 556 C 514 674 430 753 299 753 C 170 753 76 677 76 557 C 76 479 117 423 174 382 L 174 377 C 105 341 47 279 47 184 C 47 68 152 -14 295 -14 Z M 341 423 C 264 454 206 488 206 557 C 206 617 246 650 296 650 C 358 650 394 607 394 547 C 394 503 377 460 341 423 Z M 298 90 C 229 90 174 133 174 200 C 174 256 202 305 242 338 C 338 297 407 266 407 189 C 407 125 361 90 298 90 Z",
    ),
    (
        '9',
        590,
        "M 255 -14 C 402 -14 539 107 539 387 C 539 644 414 754 273 754 C 146 754 40 659 40 507 C 40 350 128 274 252 274 C 302 274 365 304 404 354 C 397 169 329 106 247 106 C 203 106 157 129 130 159 L 52 70 C 96 25 163 -14 255 -14 Z M 402 459 C 366 401 320 379 280 379 C 216 379 175 420 175 507 C 175 598 220 643 275 643 C 338 643 389 593 402 459 Z",
    ),
    (
        '号',
        1000,
        "M 292 710 L 700 710 L 700 617 L 292 617 Z M 172 815 L 172 513 L 828 513 L 828 815 Z M 53 450 L 53 342 L 241 342 C 221 276 197 207 176 158 L 689 158 C 676 86 661 46 642 32 C 629 24 616 23 594 23 C 563 23 489 24 422 30 C 444 -2 462 -50 464 -84 C 533 -88 599 -87 637 -85 C 684 -82 717 -75 747 -47 C 783 -13 807 62 827 217 C 830 233 833 267 833 267 L 352 267 L 376 342 L 943 342 L 943 450 Z",
    ),
    (
        '门',
        1000,
        "M 110 795 C 161 734 225 651 253 598 L 351 669 C 321 721 253 799 202 856 Z M 80 628 L 80 -88 L 203 -88 L 203 628 Z M 365 817 L 365 702 L 802 702 L 802 48 C 802 28 795 22 776 22 C 756 21 687 21 628 24 C 645 -6 663 -57 669 -89 C 762 -90 825 -88 867 -69 C 909 -50 924 -19 924 46 L 924 817 Z",
    ),
];
const SUMMARY_UTF16: &[u8] = &[0x96, 0xf6, 0x4e, 0xf6, 0x6c, 0x47, 0x60, 0x3b];
const SUMMARY_HEX: &[u8] = b"96f64ef66c47603b";
const WATERMARK_SHADE: f64 = 0.55;
const WATERMARK_ANGLE: f64 = 32.0;

fn glyph(ch: char) -> Option<(i32, &'static str)> {
    GLYPHS
        .iter()
        .find(|(c, _, _)| *c == ch)
        .map(|(_, w, d)| (*w, *d))
}

/// 叉车工看的门号：雾灯与配送单不加水印，轮眉后段 11 号门、前轮眉前段 21 号门，其余 4 号门。
pub(crate) fn door_label(part: &str, delivery: bool) -> Option<&'static str> {
    if delivery {
        return None;
    }
    let text = part.trim();
    if text.contains("雾灯") {
        return None;
    }
    if text.contains("轮眉后段") {
        return Some("11号门");
    }
    if text.contains("前轮眉前段") {
        return Some("21号门");
    }
    Some("4号门")
}

pub(crate) fn is_summary(content: &[u8]) -> bool {
    if content
        .windows(SUMMARY_UTF16.len())
        .any(|window| window == SUMMARY_UTF16)
    {
        return true;
    }
    content
        .windows(SUMMARY_HEX.len())
        .any(|window| window.eq_ignore_ascii_case(SUMMARY_HEX))
}

fn number(value: f64) -> String {
    let text = format!("{value:.4}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// 生成一页的水印内容流：页面中心旋转 32° 的 0.55 深灰大字，只含路径与填色，不引用字体资源。
/// 水印画在原内容流之前（页面底层），原文字与条码始终在最上层不被遮挡。
pub(crate) fn content(
    door: &str,
    box_x: f64,
    box_y: f64,
    width: f64,
    height: f64,
) -> Option<Vec<u8>> {
    if door.is_empty() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let mut units = 0i32;
    let mut glyphs = Vec::with_capacity(door.chars().count());
    for ch in door.chars() {
        let (glyph_width, path) = glyph(ch)?;
        units += glyph_width;
        glyphs.push((glyph_width, path));
    }
    if units <= 0 {
        return None;
    }
    let size = 190.0_f64.min(505.0 / (units as f64 / 1000.0));
    let scale = size / 1000.0;
    let angle = WATERMARK_ANGLE.to_radians();
    let (sin, cos) = angle.sin_cos();
    let a = scale * cos;
    let b = scale * sin;
    let cx = box_x + width / 2.0;
    let cy = box_y + height / 2.0;
    let mut ops = String::with_capacity(4096);
    write!(
        ops,
        "q\n{} g\n{} {} {} {} {} {} cm\n",
        number(WATERMARK_SHADE),
        number(a),
        number(b),
        number(-b),
        number(a),
        number(cx),
        number(cy)
    )
    .ok()?;
    let mut cursor = -units / 2;
    for (glyph_width, path) in glyphs {
        let tokens: Vec<&str> = path.split_whitespace().collect();
        let mut index = 0usize;
        while index < tokens.len() {
            let command = tokens[index];
            index += 1;
            if command == "Z" {
                ops.push_str("h\n");
                continue;
            }
            let coords = if command == "C" { 6 } else { 2 };
            let mut step = 0;
            while step < coords {
                let x: i32 = tokens[index].parse().ok()?;
                let y: i32 = tokens[index + 1].parse().ok()?;
                index += 2;
                step += 2;
                let _ = write!(ops, "{} {} ", x + cursor, y - 400);
            }
            ops.push_str(match command {
                "M" => "m\n",
                "L" => "l\n",
                _ => "c\n",
            });
        }
        cursor += glyph_width;
    }
    ops.push_str("f\nQ\n");
    Some(ops.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn door_mapping_matches_forklift_rules() {
        assert_eq!(door_label("雾灯", false), None);
        assert_eq!(door_label("后轮眉后段", false), Some("11号门"));
        assert_eq!(door_label("左后轮眉后段", false), Some("11号门"));
        assert_eq!(door_label("前轮眉前段", false), Some("21号门"));
        assert_eq!(door_label("后轮眉前段", false), Some("4号门"));
        assert_eq!(door_label("门下装饰板", false), Some("4号门"));
        assert_eq!(door_label("门下装饰板", true), None);
    }

    #[test]
    fn watermark_stream_is_vector_and_dark_gray() {
        let bytes = content("21号门", 0.0, 0.0, 595.0, 842.0).expect("content");
        let text = String::from_utf8(bytes).expect("ascii");
        assert!(text.starts_with("q\n0.55 g\n"));
        assert!(text.ends_with("f\nQ\n"));
        assert!(text.contains(" cm\n"));
        assert!(text.contains(" c\n"));
        assert_eq!(
            String::from_utf8(content("4号门", 0.0, 0.0, 595.0, 842.0).unwrap())
                .unwrap()
                .matches("0.55 g")
                .count(),
            1
        );
        assert!(is_summary(&[
            b'x', 0x96, 0xf6, 0x4e, 0xf6, 0x6c, 0x47, 0x60, 0x3b
        ]));
        assert!(is_summary(b"<96F64EF66C47603B>"));
        assert!(!is_summary(b"plain"));
    }
}
