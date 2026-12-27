#![allow(clippy::too_many_arguments, dead_code)]
use image::{GrayImage, ImageFormat, Luma};
use qrcode::bits::Bits;
use qrcode::{Color, EcLevel, QrCode, Version};
use std::io::Cursor;

const QUIET: u32 = 4;
const TARGET_SIDE: u32 = 720;
const MIN_MODULE: u32 = 6;
const MAX_MODULE: u32 = 28;
const DENSE_MODULES: usize = 85;

const TLDS: &[&str] = &[
    "com", "cn", "net", "org", "io", "cc", "me", "top", "xyz", "dev", "app", "ai", "co", "tv",
    "info", "edu", "gov", "biz", "site", "online", "tech", "club", "vip", "pro", "wang", "link",
    "ltd", "fun", "live", "store", "shop", "cloud", "art", "one", "icu", "ink", "ren", "work",
    "red", "mobi", "asia", "us", "uk", "jp", "kr", "hk", "tw", "de", "fr", "ru", "sg", "eu", "ly",
    "gg", "to", "im", "fm", "ws", "pw",
];

pub struct Prepared {
    pub text: String,
    pub completed: bool,
}

pub struct Rendered {
    pub png: Vec<u8>,
    pub modules: usize,
}

impl Rendered {
    pub fn is_dense(&self) -> bool {
        self.modules >= DENSE_MODULES
    }
}

pub fn prepare(raw: &str) -> Prepared {
    let text = raw.trim();
    if is_bare_domain(text) {
        return Prepared {
            text: format!("https://{text}"),
            completed: true,
        };
    }
    Prepared {
        text: text.to_string(),
        completed: false,
    }
}

fn is_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_bare_domain(text: &str) -> bool {
    if text.is_empty() || text.contains(char::is_whitespace) || text.contains('@') {
        return false;
    }
    let authority = text.split(['/', '?', '#']).next().unwrap_or("");
    let host = match authority.split_once(':') {
        Some((host, port)) => {
            if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
                return false;
            }
            host
        }
        None => authority,
    };
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 || !labels.iter().all(|l| is_label(l)) {
        return false;
    }
    let tld = labels[labels.len() - 1].to_ascii_lowercase();
    if !tld.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    TLDS.contains(&tld.as_str())
        || (labels.len() >= 3 && labels[0].eq_ignore_ascii_case("www") && tld.len() >= 2)
}

fn is_alphanumeric_mode(byte: u8) -> bool {
    byte.is_ascii_digit() || byte.is_ascii_uppercase() || b" $%*+-./:".contains(&byte)
}

fn encode(text: &str, level: EcLevel) -> Option<QrCode> {
    let data = text.as_bytes();
    let numeric = data.iter().all(u8::is_ascii_digit);
    let alphanumeric = data.iter().all(|&b| is_alphanumeric_mode(b));
    (1..=40).find_map(|version| {
        let mut bits = Bits::new(Version::Normal(version));
        if numeric {
            bits.push_numeric_data(data)
        } else if alphanumeric {
            bits.push_alphanumeric_data(data)
        } else {
            bits.push_byte_data(data)
        }
        .ok()?;
        bits.push_terminator(level).ok()?;
        QrCode::with_bits(bits, level).ok()
    })
}

pub fn generate(text: &str) -> Result<Rendered, usize> {
    let code = [EcLevel::M, EcLevel::L]
        .into_iter()
        .find_map(|level| encode(text, level))
        .ok_or_else(|| text.chars().count())?;
    let n = code.width() as u32;
    let total = n + QUIET * 2;
    let module = (TARGET_SIDE as f32 / total as f32)
        .round()
        .clamp(MIN_MODULE as f32, MAX_MODULE as f32) as u32;
    let colors = code.to_colors();
    let side = total * module;
    let image = GrayImage::from_fn(side, side, |x, y| {
        let (cx, cy) = (x / module, y / module);
        let dark = cx >= QUIET
            && cy >= QUIET
            && cx < QUIET + n
            && cy < QUIET + n
            && colors[((cy - QUIET) * n + (cx - QUIET)) as usize] == Color::Dark;
        Luma([if dark { 0 } else { 255 }])
    });
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|_| text.chars().count())?;
    Ok(Rendered {
        png,
        modules: n as usize,
    })
}

use image::{DynamicImage, ImageBuffer, Rgba, imageops};
use rxing::multi::MultipleBarcodeReader;
use rxing::qrcode::cpp_port::QrReader;
use rxing::{
    BarcodeFormat, Binarizer, BinaryBitmap, DecodeHints, Luma8LuminanceSource, RXingResult,
    common::{GlobalHistogramBinarizer, HybridBinarizer},
};
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Decoded {
    pub text: String,
    pub corners: [(f32, f32); 4],
}

impl Decoded {
    fn center(&self) -> (f32, f32) {
        let sum = self
            .corners
            .iter()
            .fold((0.0, 0.0), |acc, c| (acc.0 + c.0, acc.1 + c.1));
        (sum.0 / 4.0, sum.1 / 4.0)
    }
    fn size(&self) -> f32 {
        let [a, b, c, d] = self.corners;
        let diag =
            |p: (f32, f32), q: (f32, f32)| ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2)).sqrt();
        (diag(a, c) + diag(b, d)) / 2.0 / std::f32::consts::SQRT_2
    }
}

fn to_gray(image: &DynamicImage) -> GrayImage {
    if !image.color().has_alpha() {
        return image.to_luma8();
    }
    let rgba = image.to_rgba8();
    GrayImage::from_fn(rgba.width(), rgba.height(), |x, y| {
        let [r, g, b, a] = rgba.get_pixel(x, y).0;
        let luma = (u32::from(r) * 299 + u32::from(g) * 587 + u32::from(b) * 114) / 1000;
        let alpha = u32::from(a);
        image::Luma([((luma * alpha + 255 * (255 - alpha)) / 255) as u8])
    })
}

fn decode_all<B, F>(buffer: &GrayImage, binarizer: F) -> Vec<RXingResult>
where
    B: Binarizer,
    F: FnOnce(Luma8LuminanceSource) -> B,
{
    let Ok(source) =
        Luma8LuminanceSource::new(buffer.as_raw().clone(), buffer.width(), buffer.height())
    else {
        return Vec::new();
    };
    let mut formats = HashSet::new();
    formats.insert(BarcodeFormat::QR_CODE);
    formats.insert(BarcodeFormat::MICRO_QR_CODE);
    let hints = DecodeHints {
        TryHarder: Some(true),
        PossibleFormats: Some(formats),
        ..Default::default()
    };
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut bitmap = BinaryBitmap::new(binarizer(source));
        QrReader
            .decode_multiple_with_hints(&mut bitmap, &hints)
            .unwrap_or_default()
    }));
    outcome.unwrap_or_default()
}

fn rescue_gbk(text: &str, raw: &[u8]) -> Option<String> {
    if raw.len() < 2 || std::str::from_utf8(raw).is_ok() || text.chars().any(|c| c as u32 > 0xFF) {
        return None;
    }
    encoding_rs::GB18030
        .decode_without_bom_handling_and_without_replacement(raw)
        .map(|c| c.into_owned())
}

fn rescale(base: &GrayImage, scale: f32) -> GrayImage {
    if (scale - 1.0).abs() < 1e-3 {
        return base.clone();
    }
    let width = ((base.width() as f32 * scale).round() as u32).max(1);
    let height = ((base.height() as f32 * scale).round() as u32).max(1);
    let filter = if scale < 1.0 {
        imageops::FilterType::Triangle
    } else {
        imageops::FilterType::CatmullRom
    };
    imageops::resize(base, width, height, filter)
}

fn stretch_contrast(buffer: &mut GrayImage) {
    let mut histogram = [0u64; 256];
    for pixel in buffer.iter() {
        histogram[usize::from(*pixel)] += 1;
    }
    let total: u64 = histogram.iter().sum();
    let percentile = |fraction: f64| -> u8 {
        let target = (total as f64 * fraction) as u64;
        let mut seen = 0u64;
        for (value, count) in histogram.iter().enumerate() {
            seen += count;
            if seen >= target {
                return value as u8;
            }
        }
        255
    };
    let low = percentile(0.02);
    let high = percentile(0.98);
    if high.saturating_sub(low) >= 200 || high.saturating_sub(low) < 24 {
        return;
    }
    let span = (high - low) as f32;
    for pixel in buffer.iter_mut() {
        *pixel = (((*pixel as f32 - low as f32) / span).clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}

fn same_code(a: &Decoded, b: &Decoded) -> bool {
    if a.text != b.text {
        return false;
    }
    let (ca, cb) = (a.center(), b.center());
    let distance = ((ca.0 - cb.0).powi(2) + (ca.1 - cb.1).powi(2)).sqrt();
    distance < a.size().max(b.size()) * 0.6
}

fn decoded_from(result: &RXingResult, scale: f32) -> Option<Decoded> {
    let points = result.getPoints();
    if points.len() < 4 {
        return None;
    }
    let at = |index: usize| (points[index].x / scale, points[index].y / scale);
    let text = rescue_gbk(result.getText(), result.getRawBytes())
        .unwrap_or_else(|| result.getText().to_string());
    Some(Decoded {
        text,
        corners: [at(0), at(1), at(3), at(2)],
    })
}

fn run_pass(
    base: &GrayImage,
    scale: f32,
    invert: bool,
    stretch: bool,
    global: bool,
    found: &mut Vec<Decoded>,
    max_codes: usize,
    deadline: Instant,
) {
    if Instant::now() >= deadline || found.len() >= max_codes {
        return;
    }
    let mut buffer = rescale(base, scale);
    if invert {
        for p in buffer.iter_mut() {
            *p = 255 - *p;
        }
    }
    if stretch {
        stretch_contrast(&mut buffer);
    }
    let hits = if global {
        decode_all(&buffer, GlobalHistogramBinarizer::new)
    } else {
        decode_all(&buffer, HybridBinarizer::new)
    };
    for result in hits {
        let Some(code) = decoded_from(&result, scale) else {
            continue;
        };
        if found.iter().any(|known| same_code(known, &code)) {
            continue;
        }
        found.push(code);
        if found.len() >= max_codes {
            return;
        }
    }
}

pub fn scan_image(
    bytes: &[u8],
    max_codes: usize,
    timeout_secs: u64,
) -> Result<Vec<Decoded>, String> {
    let image = image::load_from_memory(bytes).map_err(|e| format!("图片读取失败：{e}"))?;
    let gray = to_gray(&image);
    let (w, h) = gray.dimensions();
    if w.min(h) < 21 {
        return Ok(Vec::new());
    }
    let deadline = Instant::now() + Duration::from_secs(timeout_secs.clamp(5, 120));
    let native = (4096.0 / w.max(h) as f32).min(1.0);
    let long = w.max(h) as f32 * native;
    let mut found: Vec<Decoded> = Vec::new();
    let mut first: Vec<(f32, bool, bool, bool)> = vec![(native, false, false, false)];
    if long >= 1000.0 {
        first.push((native * 0.5, false, false, false));
    }
    if long <= 700.0 {
        first.push((native * 2.0, false, false, false));
    }
    if long <= 300.0 {
        first.push((native * 3.0, false, false, false));
    }
    for (scale, invert, stretch, global) in first {
        run_pass(
            &gray, scale, invert, stretch, global, &mut found, max_codes, deadline,
        );
    }
    if found.is_empty() {
        let mut fallback: Vec<(f32, bool, bool, bool)> = vec![
            (native, false, false, true),
            (native, true, false, false),
            (native, false, true, false),
        ];
        if long >= 1000.0 {
            fallback.push((native * 0.5, true, false, false));
        }
        if long <= 700.0 {
            fallback.push((native * 2.0, true, false, false));
        }
        for (scale, invert, stretch, global) in fallback {
            run_pass(
                &gray, scale, invert, stretch, global, &mut found, max_codes, deadline,
            );
            if !found.is_empty() {
                break;
            }
        }
    }
    sort_reading_order(&mut found);
    Ok(found)
}

fn sort_reading_order(codes: &mut [Decoded]) {
    codes.sort_by(|a, b| {
        let (ca, cb) = (a.center(), b.center());
        let row_a = (ca.1 / 60.0).round() as i64;
        let row_b = (cb.1 / 60.0).round() as i64;
        row_a.cmp(&row_b).then(ca.0.total_cmp(&cb.0))
    });
}

const DIGITS: [&[&str]; 10] = [
    &[
        "01110", "10001", "10011", "10101", "11001", "10001", "01110",
    ],
    &[
        "00100", "01100", "00100", "00100", "00100", "00100", "01110",
    ],
    &[
        "01110", "10001", "00001", "00010", "00100", "01000", "11111",
    ],
    &[
        "11110", "00001", "00001", "01110", "00001", "00001", "11110",
    ],
    &[
        "00010", "00110", "01010", "10010", "11111", "00010", "00010",
    ],
    &[
        "11111", "10000", "11110", "00001", "00001", "10001", "01110",
    ],
    &[
        "00110", "01000", "10000", "11110", "10001", "10001", "01110",
    ],
    &[
        "11111", "00001", "00010", "00100", "01000", "01000", "01000",
    ],
    &[
        "01110", "10001", "10001", "01110", "10001", "10001", "01110",
    ],
    &[
        "01110", "10001", "10001", "01111", "00001", "00010", "01100",
    ],
];

fn put_px(buf: &mut ImageBuffer<Rgba<u8>, Vec<u8>>, x: i64, y: i64, color: Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < buf.width() && (y as u32) < buf.height() {
        buf.put_pixel(x as u32, y as u32, color);
    }
}

fn fill_rect(
    buf: &mut ImageBuffer<Rgba<u8>, Vec<u8>>,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    color: Rgba<u8>,
) {
    for y in y0.max(0)..y1.min(buf.height() as i64) {
        for x in x0.max(0)..x1.min(buf.width() as i64) {
            buf.put_pixel(x as u32, y as u32, color);
        }
    }
}

pub fn annotate_png(bytes: &[u8], codes: &[Decoded]) -> Result<Vec<u8>, String> {
    let image = image::load_from_memory(bytes).map_err(|e| format!("图片读取失败：{e}"))?;
    let mut canvas = image.to_rgba8();
    let red = Rgba([220, 40, 40, 255]);
    let white = Rgba([255, 255, 255, 255]);
    for (idx, code) in codes.iter().enumerate() {
        let xs: Vec<f32> = code.corners.iter().map(|c| c.0).collect();
        let ys: Vec<f32> = code.corners.iter().map(|c| c.1).collect();
        let min_x = xs.iter().cloned().fold(f32::INFINITY, f32::min).max(0.0) as i64 - 4;
        let min_y = ys.iter().cloned().fold(f32::INFINITY, f32::min).max(0.0) as i64 - 4;
        let max_x = xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max) as i64 + 4;
        let max_y = ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max) as i64 + 4;
        let thickness =
            ((canvas.width().max(canvas.height()) as f32 / 300.0).round() as i64).max(2);
        fill_rect(&mut canvas, min_x, min_y, max_x, min_y + thickness, red);
        fill_rect(&mut canvas, min_x, max_y - thickness, max_x, max_y, red);
        fill_rect(&mut canvas, min_x, min_y, min_x + thickness, max_y, red);
        fill_rect(&mut canvas, max_x - thickness, min_y, max_x, max_y, red);
        let label = (idx + 1).to_string();
        let scale = 3i64;
        let badge_w = (label.len() as i64) * 6 * scale + 6;
        let badge_h = 7 * scale + 6;
        let bx = min_x;
        let by = (min_y - badge_h).max(0);
        fill_rect(&mut canvas, bx, by, bx + badge_w, by + badge_h, red);
        for (ci, ch) in label.chars().enumerate() {
            let Some(digit) = ch.to_digit(10) else {
                continue;
            };
            let pattern = DIGITS[digit as usize];
            for (row, bits) in pattern.iter().enumerate() {
                for (col, b) in bits.chars().enumerate() {
                    if b == '1' {
                        let px = bx + 3 + (ci as i64 * 6 + col as i64) * scale;
                        let py = by + 3 + row as i64 * scale;
                        fill_rect(&mut canvas, px, py, px + scale, py + scale, white);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(canvas)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out)
}
