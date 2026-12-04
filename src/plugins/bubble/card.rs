//! 把一串消息排成一张气泡图。
//!
//! 排版交给 Chromium（换行、字距、emoji 与字体回退都由它做），这个文件只管
//! 三件事：拼一页自带样式的 HTML、截图、把体积收进预算。样式表与令牌都编译在
//! 二进制里，页面不加载任何外部资源；头像以 data URL 内联，取不到就用首字。
//!
//! 宽度跟着内容走（`.shot` 的 max-content），所以短句是一张窄卡，缩略时字仍然
//! 够大；只有长句才铺到 `look.max_width` 换行。这是「缩略也看得清」的主要办法。

use super::theme::{self, Palette};
use super::{Bubble, Config};
use crate::event::Context;
use crate::render::web::{self, Shot};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::ImageReader;
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// 预览用的两句话：一句短的看留白，一句长的看换行。
pub const SAMPLE: &[&str] = &[
    "今晚的风很轻，适合把想说的话慢慢说。",
    "这是一张聊天气泡预览：字号、字体与配色都按当前设置渲染。",
];

const TOKENS: &str = include_str!("../../../res/cards/tokens.css");
const CSS: &str = include_str!("../../../res/cards/bubble.css");

/// 一张出好的图。
#[derive(Clone, Debug)]
pub struct Rendered {
    pub base64: String,
    pub bytes: usize,
    pub width: u32,
    pub height: u32,
    pub mime: &'static str,
}

impl Rendered {
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.mime, self.base64)
    }
}

/// 排一张图。`bubbles` 已按说话顺序排好，字号、配色与样式都取 `config`。
pub async fn render(ctx: &Context, config: &Config, bubbles: &[Bubble]) -> Result<Rendered, String> {
    if bubbles.is_empty() {
        return Err("没有可渲染的消息".into());
    }
    let html = build_html(ctx, config, bubbles).await;
    render_html(config, &html).await
}

/// 控制台里的预览。同一份设置在一刻钟内只截一次。
pub async fn render_preview(ctx: &Context, config: &Config) -> Result<Rendered, String> {
    // 同一分钟里预览的颜色与时间都一样，控制台重复打开时能命中下面那层缓存。
    let now = crate::clock::beijing_now().timestamp() / 60 * 60;
    let bubbles: Vec<Bubble> = SAMPLE
        .iter()
        .map(|text| Bubble {
            text: (*text).to_string(),
            at: now,
        })
        .collect();
    let html = build_html(ctx, config, &bubbles).await;
    let key = cache_key(&html, config);
    if let Some(hit) = cache::get(&key) {
        return Ok(hit);
    }
    let rendered = render_html(config, &html).await?;
    cache::put(key, rendered.clone());
    Ok(rendered)
}

fn cache_key(html: &str, config: &Config) -> String {
    format!(
        "{:x}@{}:{}:{}:{}:{}",
        md5::compute(html.as_bytes()),
        config.image.scale,
        config.image.format,
        config.image.jpeg_quality,
        config.image.max_kb,
        config.image.max_height
    )
}

// ==================== HTML ====================

async fn build_html(ctx: &Context, config: &Config, bubbles: &[Bubble]) -> String {
    let theme = theme::find_theme(&config.look.theme)
        .unwrap_or_else(|| &theme::THEMES[0]);
    let palette = theme::palette(theme, &config.colors.overrides());
    // 炫彩渐变：一次发言一组颜色，同一张图里的每条再各挪一小步。字色与时间色不动，
    // 对比度在 theme::gradient_palette 里逐色检查，挪不出安全值就退回主题原色。
    let gradient = theme::normalize_gradient(&config.look.gradient).unwrap_or("vivid");
    let seed = seed_for(bubbles);
    let page = theme::gradient_palette(&palette, gradient, seed ^ 0x9E37_79B9_7F4A_7C15, 0);
    // 纯净样式只留气泡：连头像都不去取，免得为一张不显示的图多等一次网络。
    let pure = config.look.style == "pure";
    let name = display_name(ctx, config);
    let avatar = if pure {
        String::new()
    } else {
        avatar_markup(ctx, config, &name).await
    };
    let name_html = if !pure && config.look.show_name && !name.is_empty() {
        format!("<div class=name>{}</div>", web::esc(&name))
    } else {
        String::new()
    };
    let bubbles_html: String = bubbles
        .iter()
        .enumerate()
        .map(|(index, bubble)| {
            let tone = theme::gradient_palette(&palette, gradient, seed, index);
            format!(
                "<div class=\"bubble\" style=\"{}\"\"><div class=\"text\">{}</div></div>",
                bubble_vars(&tone),
                web::esc(bubble.text.trim_matches('\n'))
            )
        })
        .collect();
    let time = if pure {
        String::new()
    } else {
        time_html(bubbles, config)
    };
    let vars = style_vars(&page, config);
    let style = config.look.style.as_str();
    let font = config.look.font.as_str();
    // 朝向只写在 body 上的一个类里：版式的左右镜像与尾巴的边全在 bubble.css 里换。
    let tail = config.look.tail.as_str();
    format!(
        r#"<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:">
<title>聊天气泡</title><style>{TOKENS}{CSS}</style></head>
<body class="bubble style-{style} font-{font} tail-{tail}"><main class="shot" style="{vars}">
<div class="chat"><div class="row"><div class="bubbles">{name_html}{bubbles_html}{time}</div>{avatar}</div></div>
</main></body></html>"#
    )
}

/// 一次发言的种子：内容与时间都算进去。同样的内容隔一会儿再发，颜色也会换一组。
fn seed_for(bubbles: &[Bubble]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for bubble in bubbles {
        for byte in bubble.text.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash ^= bubble.at as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 单条气泡自己的两种颜色。其余颜色仍从 `.shot` 继承，页面与纸面保持同一套。
fn bubble_vars(palette: &Palette) -> String {
    format!(
        "--bubble-bg:{};--bubble-bg-2:{};--bubble-accent:{}",
        palette.bg, palette.bg2, palette.accent
    )
}

fn style_vars(palette: &Palette, config: &Config) -> String {
    let look = &config.look;
    format!(
        "--bubble-bg:{};--bubble-bg-2:{};--bubble-ink:{};--bubble-page:{};--bubble-page-2:{};--bubble-meta:{};--bubble-stroke:{};--bubble-accent:{};--bubble-shadow:#000000;--bubble-max-width:{}px;--bubble-font-size:{}px;--bubble-line-height:{};--bubble-font:{}",
        palette.bg,
        palette.bg2,
        palette.ink,
        palette.page,
        palette.page2,
        palette.meta,
        palette.stroke,
        palette.accent,
        look.max_width,
        look.font_size,
        look.line_height,
        // 字面栈里有单引号，放进双引号包着的 style 属性是安全的。
        theme::font_stack(&look.font)
    )
}

fn display_name(ctx: &Context, config: &Config) -> String {
    let configured = config.look.name.trim();
    if !configured.is_empty() {
        return configured.to_string();
    }
    let login = ctx.bot.login_user.get();
    login
        .nick
        .as_deref()
        .or(login.name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("我")
        .to_string()
}

fn first_char(text: &str) -> String {
    text.chars()
        .find(|ch| !ch.is_whitespace())
        .map(|ch| ch.to_string())
        .unwrap_or_else(|| "我".to_string())
}

async fn avatar_markup(ctx: &Context, config: &Config, name: &str) -> String {
    match config.look.avatar.as_str() {
        "initial" => format!(
            "<div class=\"avatar avatar-initial\" aria-hidden=true>{}</div>",
            web::esc(&first_char(name))
        ),
        "photo" => match avatar_data(ctx).await {
            Some(url) => format!("<div class=avatar aria-hidden=true><img src=\"{url}\" alt=\"\"></div>"),
            None => format!(
                "<div class=\"avatar avatar-initial\" aria-hidden=true>{}</div>",
                web::esc(&first_char(name))
            ),
        },
        _ => String::new(),
    }
}

fn time_html(bubbles: &[Bubble], config: &Config) -> String {
    if !config.look.show_time || bubbles.is_empty() {
        return String::new();
    }
    let format = safe_time_format(&config.look.time_format);
    let render = |at: i64| {
        chrono::DateTime::from_timestamp(at, 0)
            .map(|at| {
                at.with_timezone(&crate::clock::beijing())
                    .format(format)
                    .to_string()
            })
            .unwrap_or_default()
    };
    let first = render(bubbles[0].at);
    let last = render(bubbles[bubbles.len() - 1].at);
    let text = if first.is_empty() {
        last
    } else if first == last || last.is_empty() {
        first
    } else {
        format!("{first}–{last}")
    };
    if text.is_empty() {
        String::new()
    } else {
        format!("<div class=time>{}</div>", web::esc(&text))
    }
}

/// 时间写法只认这几个占位符：其余字符原样输出。配置里写错了就退回 `%H:%M`，
/// 不让一个坏格式把整张图拖垮。
pub(super) fn safe_time_format(format: &str) -> &str {
    let mut chars = format.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            continue;
        }
        match chars.next() {
            Some('H' | 'M' | 'S' | 'm' | 'd' | 'Y' | 'p') => {}
            _ => return "%H:%M",
        }
    }
    if format.trim().is_empty() {
        "%H:%M"
    } else {
        format
    }
}

// ==================== 截图与体积 ====================

async fn render_html(config: &Config, html: &str) -> Result<Rendered, String> {
    let viewport = config.look.max_width.saturating_add(48);
    let jpeg = config.image.format == "jpeg";
    let mut shot = Shot::new(html, viewport)
        .scale(config.image.scale)
        .max_height(f64::from(config.image.max_height));
    if jpeg {
        shot = shot.jpeg(config.image.jpeg_quality);
    }
    let encoded = web::shoot(shot)
        .await
        .map_err(|error| format!("出图失败：{error}"))?;
    let mut bytes = STANDARD
        .decode(encoded.as_bytes())
        .map_err(|error| format!("截图结果读不出来：{error}"))?;
    let mut mime = if jpeg { "image/jpeg" } else { "image/png" };
    let budget = config.image.max_kb as usize * 1024;

    // 自动模式：PNG 先出。压不进预算时试一次 JPEG——文字图在手机上 JPEG 往往
    // 只有 PNG 的三分之一，画质 90 仍然清楚。
    if bytes.len() > budget
        && !jpeg
        && let Some(converted) = encode_jpeg(&bytes, config.image.jpeg_quality)
        && converted.len() < bytes.len()
    {
        bytes = converted;
        mime = "image/jpeg";
    }
    // 还超就按 85% 一档往下缩，最多四档。缩的是像素，不是字号；缩到比 1 倍
    // 出图还小就不再缩了，再小字就该糊了。
    let mut guard = 0;
    while bytes.len() > budget && guard < 4 {
        let Some(smaller) = shrink(&bytes, mime, config.image.jpeg_quality) else {
            break;
        };
        if smaller.len() >= bytes.len() {
            break;
        }
        bytes = smaller;
        guard += 1;
    }
    let (width, height) = dimensions(&bytes).unwrap_or((0, 0));
    Ok(Rendered {
        base64: STANDARD.encode(&bytes),
        bytes: bytes.len(),
        width,
        height,
        mime,
    })
}

fn encode_jpeg(bytes: &[u8], quality: u8) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode_image(&image)
        .ok()?;
    Some(out)
}

fn shrink(bytes: &[u8], mime: &str, quality: u8) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?;
    let (width, height) = (image.width(), image.height());
    if width < 320 || height < 120 {
        return None;
    }
    let next_w = (width * 85 / 100).max(320);
    let next_h = (height * 85 / 100).max(120);
    let smaller = image.resize(next_w, next_h, image::imageops::FilterType::Triangle);
    let mut out = Vec::new();
    if mime == "image/jpeg" {
        let rgb = smaller.to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
            .encode_image(&rgb)
            .ok()?;
    } else {
        smaller
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .ok()?;
    }
    Some(out)
}

fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

// ==================== 头像 ====================

/// `data/bubble/avatar-<账号>` 里的那一份；超过七天或读不出来才去网上取。
async fn avatar_data(ctx: &Context) -> Option<String> {
    let login = ctx.bot.login_user.get();
    let id = login.id.trim();
    let url = login
        .avatar
        .as_deref()
        .map(str::trim)
        .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
        .map(str::to_string)
        .or_else(|| qlogo(&ctx.bot.platform, id))?;
    let dir = crate::plugins::get_data_dir("bubble").await.ok()?;
    let path = dir.join(format!("avatar-{}", safe_file_name(id)));
    let cached = tokio::fs::read(&path).await.ok();
    let fresh = tokio::fs::metadata(&path)
        .await
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|at| std::time::SystemTime::now().duration_since(at).ok())
        .is_some_and(|age| age < Duration::from_hours(24 * 7));
    if fresh
        && let Some(bytes) = &cached
        && let Some(url) = data_url(bytes)
    {
        return Some(url);
    }
    let fetched = tokio::time::timeout(Duration::from_secs(4), async {
        let response = crate::http::client()
            .get(&url)
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?;
        if !response.status().is_success() {
            return None;
        }
        response.bytes().await.ok().map(|bytes| bytes.to_vec())
    })
    .await
    .ok()
    .flatten()
    .filter(|bytes| bytes.len() > 100);
    let bytes = match fetched {
        Some(bytes) => bytes,
        None => cached?,
    };
    if let Err(error) = crate::storage::write_atomic_async(path, bytes.clone()).await {
        debug!(target: super::LOG_TARGET, "头像缓存写不进去：{error}");
    }
    data_url(&bytes)
}

/// QQ 号能拼出公开头像；微信等平台没有可推导的地址，返回 None 走首字。
fn qlogo(platform: &str, id: &str) -> Option<String> {
    if !matches!(platform.to_ascii_lowercase().as_str(), "red" | "qq") {
        return None;
    }
    if id.is_empty() || !id.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    Some(format!(
        "https://q.qlogo.cn/headimg_dl?dst_uin={id}&spec=160"
    ))
}

fn data_url(bytes: &[u8]) -> Option<String> {
    let format = image::guess_format(bytes).ok()?;
    let mime = match format {
        image::ImageFormat::Png => "image/png",
        image::ImageFormat::Jpeg => "image/jpeg",
        image::ImageFormat::WebP => "image/webp",
        _ => return None,
    };
    // 头像只要 40 逻辑像素，太大的原图先缩到 160，省得每次截图都解一张大图。
    if let Ok(image) = image::load_from_memory(bytes)
        && (image.width() > 160 || image.height() > 160)
    {
        let small = image.resize_to_fill(160, 160, image::imageops::FilterType::Triangle);
        let mut out = Vec::new();
        let rgb = small.to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
            .encode_image(&rgb)
            .ok()?;
        return Some(format!(
            "data:image/jpeg;base64,{}",
            STANDARD.encode(out)
        ));
    }
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

fn safe_file_name(id: &str) -> String {
    let text: String = id
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect();
    if text.is_empty() {
        "self".to_string()
    } else {
        text.chars().take(64).collect()
    }
}

/// 预览的小缓存。只放进程内存，样式表与图片都不落盘。
mod cache {
    use super::{Instant, Mutex, OnceLock, Rendered, VecDeque};
    use std::time::Duration;

    const CAPACITY: usize = 6;
    const TTL: Duration = Duration::from_mins(15);

    static ENTRIES: OnceLock<Mutex<VecDeque<(String, Instant, Rendered)>>> = OnceLock::new();

    fn entries() -> std::sync::MutexGuard<'static, VecDeque<(String, Instant, Rendered)>> {
        ENTRIES
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn get(key: &str) -> Option<Rendered> {
        let mut entries = entries();
        entries.retain(|(_, at, _)| at.elapsed() < TTL);
        let index = entries.iter().position(|(entry, _, _)| entry == key)?;
        let entry = entries.remove(index)?;
        let image = entry.2.clone();
        entries.push_back((entry.0, entry.1, entry.2));
        Some(image)
    }

    pub(super) fn put(key: String, image: Rendered) {
        let mut entries = entries();
        entries.retain(|(entry, _, _)| entry != &key);
        while entries.len() >= CAPACITY {
            entries.pop_front();
        }
        entries.push_back((key, Instant::now(), image));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::default()
    }

    #[test]
    fn the_stylesheet_cannot_close_its_own_style_element() {
        assert!(!CSS.to_ascii_lowercase().contains("</style"));
        assert!(!TOKENS.to_ascii_lowercase().contains("</style"));
    }

    #[test]
    fn bad_time_formats_fall_back_instead_of_panicking() {
        assert_eq!(safe_time_format("%H:%M"), "%H:%M");
        assert_eq!(safe_time_format("%H点%M分"), "%H点%M分");
        assert_eq!(safe_time_format("%Q"), "%H:%M");
        assert_eq!(safe_time_format(""), "%H:%M");
    }

    #[test]
    fn time_range_shows_both_ends_only_when_they_differ() {
        let mut config = config();
        config.look.show_time = true;
        let one = [Bubble {
            text: "一".into(),
            at: 1_700_000_000,
        }];
        let two = [
            Bubble {
                text: "一".into(),
                at: 1_700_000_000,
            },
            Bubble {
                text: "二".into(),
                at: 1_700_003_600,
            },
        ];
        assert!(time_html(&one, &config).contains(':'));
        assert!(time_html(&two, &config).contains('–'));
        config.look.show_time = false;
        assert!(time_html(&one, &config).is_empty());
    }

    #[test]
    fn the_seed_changes_with_content_and_time_but_not_between_calls() {
        let one = [Bubble { text: "你好".into(), at: 1 }];
        let two = [Bubble { text: "你好".into(), at: 2 }];
        let other = [Bubble { text: "再见".into(), at: 1 }];
        assert_eq!(seed_for(&one), seed_for(&one.clone()));
        assert_ne!(seed_for(&one), seed_for(&two));
        assert_ne!(seed_for(&one), seed_for(&other));
    }

    #[test]
    fn bubble_vars_only_override_the_two_gradient_stops() {
        let base = theme::palette(&theme::THEMES[0], &theme::Overrides::default());
        let vars = bubble_vars(&base);
        assert!(vars.contains("--bubble-bg:"));
        assert!(vars.contains("--bubble-bg-2:"));
        assert!(!vars.contains("--bubble-page:"));
        assert!(!vars.contains("--bubble-ink:"));
    }

    #[test]
    fn pure_style_is_registered_and_has_no_decorations() {
        assert!(theme::normalize_style("纯净") == Some("pure"));
        assert!(theme::STYLES.iter().any(|(id, _, _)| *id == "pure"));
        assert!(CSS.contains(".style-pure .bubble::after"));
        assert!(CSS.contains(".style-pure .time"));
    }

    #[test]
    fn the_first_character_skips_whitespace() {
        assert_eq!(first_char("  小明"), "小");
        assert_eq!(first_char(""), "我");
    }

    #[test]
    fn avatar_file_names_stay_inside_the_directory() {
        assert_eq!(safe_file_name("123/456"), "123_456");
        assert_eq!(safe_file_name(""), "self");
        assert!(!safe_file_name("..").contains('.'));
    }
}
