//! 聊天气泡：把号主在 QQ 客户端亲手发的文字，撤回后换成一张排版好的气泡图再发。
//!
//! 只认 `manual_self` 的纯文字消息：机器人自己发出去的回声、别人说的话、带图片 /
//! @ / 表情 / 卡片的消息都不动。指令与带链接的消息默认也不动——前者要照常被别的
//! 插件接住，后者换成图就没法点了。单条超过 `max_chars` 的原样留着，宁可不出图。
//!
//! 连发的几条先攒一小会儿（`merge_seconds`，最长 `merge_max_seconds`）：停了手才
//! 算说完，合成一张图比每句一张更自然，也少刷几次图。出图在撤回之前：渲染失败就
//! 什么也不做，原文还在；渲染成功才撤回，撤不掉的（超过两分钟、没有权限）留在
//! 那里，并用真正撤掉的那几条重新出一张，不让同一句话出现两遍。图发不出去时把
//! 原文补发回去，内容不会丢。
//!
//! 图只在内存里，落盘的只有可选的头像缓存（一个账号一个文件，七天有效）。样式、
//! 配色、字体、字号、倍率与体积预算都在配置里，控制台能对着实时预览调；群里发
//! `气泡 样式` 这类指令可以临时换，`气泡 保存` 写进配置。临时开关与临时样式按会话
//! 记在内存里，重启回到配置值。

mod card;
mod theme;

use crate::adapters::satori::{self, LockedWriter, api, send_msg};
use crate::command::{extract_text_arg, find_urls, first_command_match, get_prefixes};
use crate::event::{Context, EventType};
use crate::message::Message;
use crate::plugins::{ChannelConfig, PluginConfig, PluginError, get_config_or_default, update_config};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use simd_json::base::ValueAsArray;
use simd_json::derived::{ValueObjectAccess, ValueObjectAccessAsScalar};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(super) const LOG_TARGET: &str = "Plugin/Bubble";

/// 一条待出图的消息。
#[derive(Clone)]
pub struct Bubble {
    pub text: String,
    pub at: i64,
}

// ==================== 配置 ====================

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    /// 私聊里号主亲手发的也这样处理。
    private: bool,
    /// 停下来多久算说完一句（秒）。0 = 每条各出一张。
    merge_seconds: f64,
    /// 一直在打字时最多等多久（秒）。
    merge_max_seconds: f64,
    /// 一张图最多合并几条。
    merge_max: usize,
    /// 单条最多多少字；再长就原样留着。
    max_chars: usize,
    /// 号主亲手敲的指令不处理。
    skip_commands: bool,
    /// 带链接的消息不处理。
    skip_links: bool,
    /// 原消息是引用回复时，出的图也引用同一条。
    keep_reply: bool,
    /// 出图或发送失败时往号主私聊说一声。
    notify_errors: bool,
    look: Look,
    image: Image,
    colors: Colors,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Look {
    style: String,
    /// 尾巴朝哪边：right（自己那份）、left（群里别人看到的样子）、none（不画）。
    /// 一张图只有一个方向，不可能同时对上两边，所以做成可选项。
    tail: String,
    theme: String,
    gradient: String,
    font: String,
    font_size: u32,
    max_width: u32,
    line_height: f64,
    show_time: bool,
    time_format: String,
    avatar: String,
    show_name: bool,
    name: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Image {
    scale: f64,
    format: String,
    jpeg_quality: u8,
    max_kb: u32,
    max_height: u32,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Colors {
    custom: bool,
    bubble: String,
    text: String,
    page: String,
    meta: String,
    accent: String,
}

impl Colors {
    pub(super) fn overrides(&self) -> theme::Overrides {
        theme::Overrides {
            custom: self.custom,
            bubble: self.bubble.clone(),
            text: self.text.clone(),
            page: self.page.clone(),
            meta: self.meta.clone(),
            accent: self.accent.clone(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            private: false,
            // 默认把「停手十秒内」连发的几句当一句说完（上限三十秒）。
            merge_seconds: 10.0,
            merge_max_seconds: 30.0,
            merge_max: 6,
            max_chars: 600,
            skip_commands: true,
            skip_links: true,
            keep_reply: true,
            notify_errors: false,
            look: Look::default(),
            image: Image::default(),
            colors: Colors::default(),
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Self {
            // 默认这一套：琉璃底 + 素色，透明度低、没有花纹，字最清楚。
            style: "glass".into(),
            tail: "right".into(),
            theme: "mono".into(),
            gradient: "vivid".into(),
            font: "sans".into(),
            font_size: 21,
            max_width: 500,
            line_height: 1.6,
            show_time: true,
            time_format: "%H:%M".into(),
            avatar: "none".into(),
            show_name: false,
            name: String::new(),
        }
    }
}

impl Default for Image {
    fn default() -> Self {
        Self {
            scale: 2.0,
            format: "auto".into(),
            jpeg_quality: 90,
            max_kb: 900,
            max_height: 4800,
        }
    }
}

impl PluginConfig for Config {
    const NAME: &'static str = "bubble";

    fn check(&self) -> Result<(), String> {
        if theme::normalize_style(&self.look.style) != Some(self.look.style.as_str()) {
            return Err(format!(
                "look.style 只能是 {}",
                theme::STYLES
                    .iter()
                    .map(|(id, _, _)| *id)
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if theme::normalize_theme(&self.look.theme) != Some(self.look.theme.as_str()) {
            return Err("look.theme 只能是 jade、indigo、sky、sakura、sand、ink、mono 或 auto".into());
        }
        if theme::normalize_gradient(&self.look.gradient) != Some(self.look.gradient.as_str()) {
            return Err("look.gradient 只能是 off、theme 或 vivid".into());
        }
        if theme::normalize_font(&self.look.font) != Some(self.look.font.as_str()) {
            return Err("look.font 只能是 sans、serif、hei、fangsong 或 mono".into());
        }
        if !matches!(self.look.avatar.as_str(), "none" | "initial" | "photo") {
            return Err("look.avatar 只能是 none、initial 或 photo".into());
        }
        if self.look.name.chars().count() > 32 {
            return Err("look.name 最多 32 个字".into());
        }
        if !(14..=36).contains(&self.look.font_size) {
            return Err("look.font_size 需在 14—36 之间".into());
        }
        if !(240..=760).contains(&self.look.max_width) {
            return Err("look.max_width 需在 240—760 之间".into());
        }
        if !(1.2..=2.2).contains(&self.look.line_height) {
            return Err("look.line_height 需在 1.2—2.2 之间".into());
        }
        if self.look.show_time && card::safe_time_format(&self.look.time_format) != self.look.time_format {
            return Err("look.time_format 只认 %H %M %S %m %d %Y %p 这些占位符".into());
        }
        if !matches!(self.look.tail.as_str(), "right" | "left" | "none") {
            return Err("look.tail 只能是 right（朝右）、left（朝左）或 none（不画）".into());
        }
        if !(0.0..=10.0).contains(&self.merge_seconds) {
            return Err("merge_seconds 需在 0—10 之间".into());
        }
        if !(0.0..=30.0).contains(&self.merge_max_seconds) {
            return Err("merge_max_seconds 需在 0—30 之间".into());
        }
        if self.merge_max_seconds < self.merge_seconds {
            return Err("merge_max_seconds 不能小于 merge_seconds".into());
        }
        if !(1..=20).contains(&self.merge_max) {
            return Err("merge_max 需在 1—20 之间".into());
        }
        if !(20..=2000).contains(&self.max_chars) {
            return Err("max_chars 需在 20—2000 之间".into());
        }
        if !(1.0..=4.0).contains(&self.image.scale) {
            return Err("image.scale 需在 1—4 之间".into());
        }
        if !matches!(self.image.format.as_str(), "auto" | "png" | "jpeg") {
            return Err("image.format 只能是 auto、png 或 jpeg".into());
        }
        if !(60..=100).contains(&self.image.jpeg_quality) {
            return Err("image.jpeg_quality 需在 60—100 之间".into());
        }
        if !(100..=4096).contains(&self.image.max_kb) {
            return Err("image.max_kb 需在 100—4096 之间".into());
        }
        if !(800..=10_000).contains(&self.image.max_height) {
            return Err("image.max_height 需在 800—10000 之间".into());
        }
        self.colors.overrides().check()?;
        let ids: Vec<&str> = if self.look.theme == "auto" {
            vec!["jade", "ink"]
        } else {
            vec![self.look.theme.as_str()]
        };
        for id in ids {
            let Some(theme) = theme::find_theme(id) else {
                continue;
            };
            let palette = theme::palette(theme, &self.colors.overrides());
            theme::check_palette(&palette)?;
        }
        Ok(())
    }
}

/// 控制台上的字段名，按配置参考里的先后排。
pub(crate) const LABELS: &[(&str, &str)] = &[
    ("enabled", "启用"),
    ("private", "私聊也处理"),
    ("merge_seconds", "合并等待（秒）"),
    ("merge_max_seconds", "最长等待（秒）"),
    ("merge_max", "一张图最多几条"),
    ("max_chars", "单条字数上限"),
    ("skip_commands", "指令不处理"),
    ("skip_links", "带链接不处理"),
    ("keep_reply", "保留引用关系"),
    ("notify_errors", "失败时私聊告知"),
    ("look", "外观"),
    ("look.style", "气泡样式"),
    ("look.tail", "气泡朝向"),
    ("look.theme", "配色主题"),
    ("look.gradient", "炫彩渐变"),
    ("look.font", "字体"),
    ("look.font_size", "正文字号"),
    ("look.max_width", "卡面最大宽度"),
    ("look.line_height", "行高"),
    ("look.show_time", "显示时间"),
    ("look.time_format", "时间写法"),
    ("look.avatar", "头像"),
    ("look.show_name", "显示名字"),
    ("look.name", "名字"),
    ("image", "出图"),
    ("image.scale", "出图倍率"),
    ("image.format", "图片格式"),
    ("image.jpeg_quality", "JPEG 质量"),
    ("image.max_kb", "单张体积预算（KB）"),
    ("image.max_height", "单张高度上限"),
    ("colors", "自定义配色"),
    ("colors.custom", "启用自定义配色"),
    ("colors.bubble", "气泡底色"),
    ("colors.text", "气泡文字颜色"),
    ("colors.page", "纸面颜色"),
    ("colors.meta", "时间与名字颜色"),
    ("colors.accent", "强调色"),
];

pub(crate) fn option_labels() -> serde_json::Value {
    serde_json::json!({
        "look.style": theme::STYLES.iter().map(|(id, name, _)| (*id, *name)).collect::<std::collections::BTreeMap<_, _>>(),
        "look.theme": {
            "jade": "青玉", "indigo": "靛青", "sky": "天青", "sakura": "樱",
            "sand": "沙", "ink": "墨", "mono": "素", "auto": "自动（白天青玉、夜里墨）"
        },
        "look.tail": theme::TAILS.iter().map(|(id, name, _)| (*id, *name)).collect::<std::collections::BTreeMap<_, _>>(),
        "look.gradient": theme::GRADIENTS.iter().map(|(id, name)| (*id, *name)).collect::<std::collections::BTreeMap<_, _>>(),
        "look.font": theme::FONTS.iter().map(|(id, name)| (*id, *name)).collect::<std::collections::BTreeMap<_, _>>(),
        "look.avatar": { "none": "不显示", "initial": "名字首字", "photo": "登录账号头像" },
        "image.format": { "auto": "自动（先 PNG，太大再换 JPEG）", "png": "PNG（最清晰）", "jpeg": "JPEG（更小）" },
    })
}

pub(crate) fn depends() -> serde_json::Value {
    serde_json::json!({
        "look.name": { "on": "look.show_name", "in": [true] },
        "look.time_format": { "on": "look.show_time", "in": [true] },
        "image.jpeg_quality": { "on": "image.format", "in": ["auto", "jpeg"] },
        "colors.bubble": { "on": "colors.custom", "in": [true] },
        "colors.text": { "on": "colors.custom", "in": [true] },
        "colors.page": { "on": "colors.custom", "in": [true] },
        "colors.meta": { "on": "colors.custom", "in": [true] },
        "colors.accent": { "on": "colors.custom", "in": [true] },
        "look.tail": { "on": "look.style", "in": ["soft", "sharp", "glass"] },
        "look.show_time": { "on": "look.style", "in": ["soft", "sharp", "flat", "outline", "glass"] },
        "look.show_name": { "on": "look.style", "in": ["soft", "sharp", "flat", "outline", "glass"] },
        "look.avatar": { "on": "look.style", "in": ["soft", "sharp", "flat", "outline", "glass"] },
        "look.name": { "on": "look.show_name", "in": [true] },
    })
}

// ==================== 每会话的临时改动 ====================

#[derive(Clone)]
struct Override {
    enabled: Option<bool>,
    style: Option<String>,
    tail: Option<String>,
    theme: Option<String>,
    gradient: Option<String>,
    font: Option<String>,
    at: Instant,
}

impl Default for Override {
    fn default() -> Self {
        Self {
            enabled: None,
            style: None,
            tail: None,
            theme: None,
            gradient: None,
            font: None,
            at: Instant::now(),
        }
    }
}

fn overrides() -> &'static Mutex<HashMap<String, Override>> {
    static MAP: OnceLock<Mutex<HashMap<String, Override>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

fn channel_key(ctx: &Context) -> String {
    let EventType::Satori(event) = &ctx.event else {
        return String::new();
    };
    let channel = event.get_str("channel_id").unwrap_or("");
    if channel.is_empty() {
        return String::new();
    }
    format!(
        "{}:{}:{}:{}",
        ctx.bot.adapter,
        ctx.bot.platform,
        ctx.bot.self_id(),
        channel
    )
}

fn effective_enabled(config: &Config, key: &str) -> bool {
    if !config.enabled {
        return false;
    }
    overrides()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(key)
        .and_then(|entry| entry.enabled)
        .unwrap_or(true)
}

fn apply_overrides(config: &Config, key: &str) -> Config {
    let mut config = config.clone();
    let map = overrides()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(entry) = map.get(key) else {
        return config;
    };
    if let Some(style) = &entry.style {
        config.look.style.clone_from(style);
    }
    if let Some(tail) = &entry.tail {
        config.look.tail.clone_from(tail);
    }
    if let Some(theme) = &entry.theme {
        config.look.theme.clone_from(theme);
    }
    if let Some(gradient) = &entry.gradient {
        config.look.gradient.clone_from(gradient);
    }
    if let Some(font) = &entry.font {
        config.look.font.clone_from(font);
    }
    config
}

fn update_override(key: &str, change: impl FnOnce(&mut Override)) {
    if key.is_empty() {
        return;
    }
    let mut map = overrides()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if map.len() >= 256 && !map.contains_key(key)
        && let Some(oldest) = map
            .iter()
            .min_by_key(|(_, entry)| entry.at)
            .map(|(key, _)| key.clone())
    {
        map.remove(&oldest);
    }
    let entry = map.entry(key.to_string()).or_default();
    change(entry);
    entry.at = Instant::now();
}

// ==================== 攒批 ====================

#[derive(Clone)]
struct Item {
    message_id: String,
    text: String,
    at: i64,
    reply_id: Option<String>,
}

struct Pending {
    ctx: Context,
    writer: LockedWriter,
    key: String,
    channel: String,
    group: Option<String>,
    owner: String,
    items: Vec<Item>,
    first_at: Instant,
    last_at: Instant,
    force: bool,
}

const PENDING_LIMIT: usize = 256;

fn pending() -> &'static Mutex<HashMap<String, Pending>> {
    static MAP: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    MAP.get_or_init(Default::default)
}

/// 进流水线之前：号主亲手发的纯文字消息先记进待出图的那一批。
pub fn on_receive(
    ctx: &mut Context,
    writer: &LockedWriter,
) -> Option<BoxFuture<'static, Result<(), PluginError>>> {
    let EventType::Satori(raw) = &ctx.event else {
        return None;
    };
    if raw.get_str("satori_type") != Some("message-created") {
        return None;
    }
    let config: Config = get_config_or_default(ctx);
    if !config.enabled {
        return None;
    }
    let key = channel_key(ctx);
    if key.is_empty() || !effective_enabled(&config, &key) {
        return None;
    }
    let message = ctx.as_message()?;
    let group = raw.get_str("group_id").filter(|id| !id.is_empty()).map(str::to_owned);
    if group.is_none() && !config.private {
        return None;
    }
    let me = ctx.bot.self_id();
    if me.is_empty() || message.user_id() != me || !message.is_manual_self() {
        return None;
    }
    let (mut text, reply_id) = text_and_reply(raw)?;
    text = text.trim().to_string();
    if text.is_empty() {
        return None;
    }
    if text.chars().count() > config.max_chars {
        debug!(
            target: LOG_TARGET,
            "一条手发消息有 {} 字，超过上限 {}，原样留着",
            text.chars().count(),
            config.max_chars
        );
        return None;
    }
    if config.skip_commands && looks_like_command(ctx, &text) {
        return None;
    }
    if config.skip_links && !find_urls(&text).is_empty() {
        debug!(target: LOG_TARGET, "带链接的手发消息原样留着，换成图就没法点了");
        return None;
    }
    if let Some(group) = &group {
        note_seen(group);
    }
    let channel = raw.get_str("channel_id").unwrap_or("").to_string();
    let at = raw
        .get_i64("time")
        .filter(|at| *at > 0)
        .unwrap_or_else(|| crate::clock::beijing_now().timestamp());
    enqueue(
        ctx,
        writer,
        &config,
        key,
        channel,
        group,
        me,
        Item {
            message_id: message.message_id().to_string(),
            text,
            at,
            reply_id,
        },
    );
    None
}

/// 只收「文字 + 引用」这两种段。图片、@、表情、卡片、语音都算非纯文字：原样不动，
/// 免得把一条有图有字的消息变成一张只剩字的图。
fn text_and_reply(raw: &crate::event::Event) -> Option<(String, Option<String>)> {
    let segments = raw.get("message")?.as_array()?;
    let mut text = String::new();
    let mut reply = None;
    for segment in segments {
        let kind = segment.get_str("type")?;
        let data = segment.get("data")?;
        match kind {
            "text" => text.push_str(data.get_str("text").unwrap_or("")),
            "reply" => {
                if reply.is_none() {
                    reply = data
                        .get_str("id")
                        .map(str::to_string)
                        .or_else(|| data.get_i64("id").map(|id| id.to_string()))
                        .or_else(|| data.get_u64("id").map(|id| id.to_string()));
                }
            }
            _ => return None,
        }
    }
    Some((text, reply))
}

/// 一眼能看出是给机器人下指令的写法：配置的指令前缀，或 `/#`、`~名` 这类符号写法。
fn looks_like_command(ctx: &Context, text: &str) -> bool {
    looks_like_command_with(&get_prefixes(ctx), text)
}

fn looks_like_command_with(prefixes: &[String], text: &str) -> bool {
    let text = text.trim_start();
    if text.starts_with("/#")
        || text.starts_with('~')
        || text.starts_with("##")
        || text.starts_with("-#")
        || text.starts_with("-*")
        || text.starts_with("画·")
        || text == "oai"
        || text.starts_with("oai ")
    {
        return true;
    }
    prefixes
        .iter()
        .filter(|prefix| !prefix.is_empty())
        .any(|prefix| text.starts_with(prefix.as_str()))
}

#[allow(clippy::too_many_arguments)]
fn enqueue(
    ctx: &Context,
    writer: &LockedWriter,
    config: &Config,
    key: String,
    channel: String,
    group: Option<String>,
    owner: String,
    item: Item,
) {
    let now = Instant::now();
    let mut flush: Option<Pending> = None;
    let delay;
    let hold;
    {
        let mut map = pending()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.retain(|_, pending| now.duration_since(pending.last_at) < Duration::from_mins(10));
        if map.len() >= PENDING_LIMIT
            && !map.contains_key(&key)
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, pending)| pending.last_at)
                .map(|(key, _)| key.clone())
        {
            map.remove(&oldest);
        }
        // 这一批装不下这一条：先把旧的送出去，新的另起一批。
        let full = map.get(&key).is_some_and(|pending| {
            let chars: usize = pending.items.iter().map(|item| item.text.chars().count()).sum();
            chars.saturating_add(item.text.chars().count()) > config.max_chars
                || pending.items.len() >= config.merge_max
        });
        if full {
            flush = map.remove(&key);
        }
        let entry = map.entry(key.clone()).or_insert_with(|| Pending {
            ctx: ctx.clone(),
            writer: writer.clone(),
            key: key.clone(),
            channel: channel.clone(),
            group: group.clone(),
            owner: owner.clone(),
            items: Vec::new(),
            first_at: now,
            last_at: now,
            force: false,
        });
        entry.ctx = ctx.clone();
        entry.writer = writer.clone();
        entry.channel = channel;
        entry.group = group;
        entry.owner = owner;
        entry.items.push(item);
        entry.last_at = now;
        if entry.items.len() >= config.merge_max {
            entry.force = true;
        }
        let idle = Duration::from_secs_f64(config.merge_seconds.max(0.0));
        hold = Duration::from_secs_f64(config.merge_max_seconds.max(0.0));
        let remaining = hold.saturating_sub(entry.first_at.elapsed());
        delay = if entry.force {
            Duration::ZERO
        } else {
            idle.min(remaining)
        };
    }
    if let Some(pending) = flush {
        tokio::spawn(process(pending));
    }
    arm_flush(key, delay, hold);
}

/// 这一批现在该不该落地：攒满、停手够久、或者一直在打字已经等到了上限。
fn flush_due(force: bool, idle: Duration, held: Duration, hold: Duration, scheduled: Duration) -> bool {
    force || held >= hold || idle >= scheduled
}

/// 到点之后再看一眼：这期间又来了新消息就再等等，由后一条的计时器负责；
/// 但一直在打字时，到了 `hold` 就不再等，先出一张。
fn arm_flush(key: String, delay: Duration, hold: Duration) {
    tokio::spawn(async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        let pending = {
            let mut map = pending()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(entry) = map.get(&key) else {
                return;
            };
            let idle = entry.last_at.elapsed();
            if !flush_due(entry.force, idle, entry.first_at.elapsed(), hold, delay) {
                return;
            }
            map.remove(&key)
        };
        if let Some(pending) = pending {
            process(pending).await;
        }
    });
}

/// 同一时刻只处理一批：气泡图要按说话顺序落地，两批并行时后一批的撤回可能
/// 抢在前一批的图发送之前完成，顺序就乱了。量本来就不大，串行最稳。
static PROCESS_GATE: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();

async fn process(pending: Pending) {
    let _gate = PROCESS_GATE
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let config: Config = get_config_or_default(&pending.ctx);
    if !effective_enabled(&config, &pending.key) || pending.items.is_empty() {
        return;
    }
    let config = apply_overrides(&config, &pending.key);
    let started = Instant::now();
    let bubbles: Vec<Bubble> = pending
        .items
        .iter()
        .map(|item| Bubble {
            text: item.text.clone(),
            at: item.at,
        })
        .collect();
    // 先出图，成功了才撤回：渲染失败时原文一点都没动，比撤了再补发自然得多。
    let rendered = match card::render(&pending.ctx, &config, &bubbles).await {
        Ok(rendered) => rendered,
        Err(error) => {
            warn!(target: LOG_TARGET, "气泡图没出成，原文留着：{error}");
            stats().render_failed += 1;
            stats().error = Some((now(), error.clone()));
            if config.notify_errors {
                notify_owner(&pending, &format!("气泡图没出成，原文留着：{error}")).await;
            }
            return;
        }
    };
    // 出图这几百毫秒里可能刚好被 `气泡 关` 了；关了就不要再撤回。
    if !effective_enabled(&config, &pending.key) {
        return;
    }
    let mut recalled = Vec::new();
    for item in &pending.items {
        match api::delete_msg_in(
            &pending.ctx,
            pending.writer.clone(),
            &pending.channel,
            &item.message_id,
        )
        .await
        {
            Ok(()) => recalled.push(item.clone()),
            Err(error) => {
                stats().recall_failed += 1;
                warn!(target: LOG_TARGET, "这条手发消息没撤掉：{error}");
            }
        }
    }
    if recalled.is_empty() {
        return;
    }
    // 有几条没撤掉：用真正撤掉的重新出一张，没撤掉的文字留在群里，不重复。
    let rendered = if recalled.len() == pending.items.len() {
        rendered
    } else {
        let bubbles: Vec<Bubble> = recalled
            .iter()
            .map(|item| Bubble {
                text: item.text.clone(),
                at: item.at,
            })
            .collect();
        match card::render(&pending.ctx, &config, &bubbles).await {
            Ok(rendered) => rendered,
            Err(error) => {
                warn!(target: LOG_TARGET, "重出一张失败，原文补发：{error}");
                stats().render_failed += 1;
                resend_text(&pending, &recalled).await;
                return;
            }
        }
    };
    let mut body = Message::new();
    if config.keep_reply
        && let Some(reply) = recalled.iter().find_map(|item| item.reply_id.clone())
    {
        body = body.reply(reply);
    }
    let summary = summary_text(&recalled);
    body = body.image_described(format!("base64://{}", rendered.base64), summary);
    let (group, user) = match pending.group.as_deref() {
        Some(group) => (Some(group), None),
        // 私聊里 `direct_channel` 见到原始事件的作者是自己，就会送回这个会话；
        // 传自己的号比猜对方是谁可靠。
        None => (None, Some(pending.owner.as_str())),
    };
    match send_msg(&pending.ctx, pending.writer.clone(), group, user, body).await {
        Ok(()) => {
            let elapsed = started.elapsed().as_millis();
            let mut stats = stats();
            stats.converted += recalled.len() as u64;
            stats.images += 1;
            stats.bytes += rendered.bytes as u64;
            stats.render_ms += elapsed;
            stats.renders += 1;
            stats.last = Some((
                now(),
                format!(
                    "{} 条 · {}×{} · {} KB · {:.1} 秒",
                    recalled.len(),
                    rendered.width,
                    rendered.height,
                    rendered.bytes / 1024,
                    elapsed as f64 / 1000.0
                ),
            ));
            drop(stats);
            debug!(
                target: LOG_TARGET,
                "{} 条手发消息换成了一张 {} KB 的气泡图",
                recalled.len(),
                rendered.bytes / 1024
            );
        }
        Err(error) => {
            warn!(target: LOG_TARGET, "气泡图没发出去，原文补发：{error}");
            stats().send_failed += 1;
            stats().error = Some((now(), error.to_string()));
            resend_text(&pending, &recalled).await;
            if config.notify_errors {
                notify_owner(&pending, &format!("气泡图没发出去，原文已补发：{error}")).await;
            }
        }
    }
}

fn summary_text(items: &[Item]) -> String {
    let first = items
        .first()
        .map(|item| crate::storage::truncate_chars(item.text.trim(), 40))
        .unwrap_or_default();
    if items.len() <= 1 {
        format!("聊天气泡：{first}")
    } else {
        format!("聊天气泡·{} 条：{first}", items.len())
    }
}

async fn resend_text(pending: &Pending, items: &[Item]) {
    for item in items {
        let mut body = Message::new();
        if let Some(reply) = &item.reply_id {
            body = body.reply(reply);
        }
        body = body.text(item.text.clone());
        let (group, user) = match pending.group.as_deref() {
            Some(group) => (Some(group), None),
            None => (None, Some(pending.owner.as_str())),
        };
        if let Err(error) =
            send_msg(&pending.ctx, pending.writer.clone(), group, user, body).await
        {
            warn!(target: LOG_TARGET, "原文补发也失败了：{error}");
        }
    }
}

async fn notify_owner(pending: &Pending, text: &str) {
    static LAST: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    let last = LAST.get_or_init(Default::default);
    {
        let mut last = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|at| at.elapsed() < Duration::from_mins(10)) {
            return;
        }
        *last = Some(Instant::now());
    }
    let me = pending.ctx.bot.self_id();
    if me.is_empty() {
        return;
    }
    // 私聊事件里直接发「自己」会落回原来那个会话；换成不带事件的上下文，
    // 才会开在自己和自己的会话里。
    let mut ctx = pending.ctx.clone();
    ctx.event = EventType::Init;
    let _ = send_msg(
        &ctx,
        pending.writer.clone(),
        None,
        Some(me.as_str()),
        Message::new().text(format!("🫧 {text}")),
    )
    .await;
}

// ==================== 指令 ====================

pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        let Some(matched) = first_command_match(&ctx, &["气泡", "bubble"]) else {
            return Ok(Some(ctx));
        };
        if !crate::access::is_manager(&ctx) {
            return Ok(Some(ctx));
        }
        let Some(message) = ctx.as_message() else {
            return Ok(Some(ctx));
        };
        let rest = extract_text_arg(&matched.args);
        let mut parts = rest.splitn(2, char::is_whitespace);
        let sub = parts.next().unwrap_or("").trim();
        let arg = parts.next().unwrap_or("").trim();
        let config: Config = get_config_or_default(&ctx);
        let key = channel_key(&ctx);
        let effective = apply_overrides(&config, &key);
        let answer = match sub {
            "" | "状态" | "status" => status_text(&config, &effective, &key),
            "开" | "on" | "启用" => {
                update_override(&key, |entry| entry.enabled = Some(true));
                "好，这个会话里的气泡图开了（本次运行）。配置里的默认开关没动。".to_string()
            }
            "关" | "off" | "停用" => {
                update_override(&key, |entry| entry.enabled = Some(false));
                "好，这个会话里先不换了（本次运行）。已经发出去的消息不动。".to_string()
            }
            "纯净" | "pure" | "极简" => {
                update_override(&key, |entry| entry.style = Some("pure".into()));
                "这个会话切到纯净样式了：只有气泡，没有时间、名字与头像，留白也收得更紧（本次运行）。发「气泡 保存」可长期使用。".to_string()
            }
            "样式" | "style" => set_look(&key, LookKind::Style, arg, &effective),
            "尾巴" | "朝向" | "tail" => set_look(&key, LookKind::Tail, arg, &effective),
            "配色" | "主题" | "theme" => set_look(&key, LookKind::Theme, arg, &effective),
            "渐变" | "gradient" => set_look(&key, LookKind::Gradient, arg, &effective),
            "字体" | "font" => set_look(&key, LookKind::Font, arg, &effective),
            "列表" | "list" => format!(
                "样式：{}\n朝向：{}\n配色：{}\n渐变：{}\n字体：{}",
                style_list(&effective),
                tail_list(&effective),
                theme_list(&effective),
                gradient_list(&effective),
                font_list(&effective)
            ),
            "预览" | "preview" => {
                let text = if arg.is_empty() {
                    card::SAMPLE.join("\n\n")
                } else {
                    arg.to_string()
                };
                if text.chars().count() > effective.max_chars {
                    format!(
                        "预览最多 {} 字，这一段有 {} 字。",
                        effective.max_chars,
                        text.chars().count()
                    )
                } else {
                    let bubbles: Vec<Bubble> = text
                        .split("\n\n")
                        .take(4)
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .map(|part| Bubble {
                            text: part.to_string(),
                            at: crate::clock::beijing_now().timestamp(),
                        })
                        .collect();
                    match card::render(&ctx, &effective, &bubbles).await {
                        Ok(rendered) => {
                            let body = Message::new()
                                .reply(message.message_id())
                                .image_described(
                                    format!("base64://{}", rendered.base64),
                                    "聊天气泡预览",
                                );
                            send_msg(
                                &ctx,
                                writer.clone(),
                                message.group_id(),
                                Some(message.user_id()),
                                body,
                            )
                            .await?;
                            return Ok(None);
                        }
                        Err(error) => format!("预览没出成：{error}"),
                    }
                }
            }
            "重置" | "reset" => {
                let mut map = overrides()
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(entry) = map.get_mut(&key) {
                    *entry = Override {
                        at: Instant::now(),
                        ..Default::default()
                    };
                }
                "这个会话的临时改动都收回了，回到配置里的样式与开关。".to_string()
            }
            "保存" | "save" => {
                let mut next = config.clone();
                next.look.style = effective.look.style.clone();
                next.look.tail = effective.look.tail.clone();
                next.look.theme = effective.look.theme.clone();
                next.look.gradient = effective.look.gradient.clone();
                next.look.font = effective.look.font.clone();
                match update_config::<Config, _>(&ctx, |_| next).await {
                    Ok(()) => "已把当前的样式、朝向、配色与字体写进配置，所有群都按这套来。".to_string(),
                    Err(error) => format!("配置没保存成：{error}"),
                }
            }
            other => format!(
                "「{other}」不认得。\n发「气泡」看状态，或试：气泡 开 / 关、气泡 样式 琉璃、气泡 尾巴 左、气泡 配色 墨、气泡 字体 宋体、气泡 预览、气泡 重置、气泡 保存"
            ),
        };
        let body = Message::new()
            .reply(message.message_id())
            .text(answer);
        send_msg(
            &ctx,
            writer,
            message.group_id(),
            Some(message.user_id()),
            body,
        )
        .await?;
        Ok(None)
    })
}

#[derive(Clone, Copy)]
enum LookKind {
    Style,
    Tail,
    Theme,
    Gradient,
    Font,
}

fn set_look(key: &str, kind: LookKind, arg: &str, config: &Config) -> String {
    if arg.is_empty() {
        return match kind {
            LookKind::Style => style_list(config),
            LookKind::Tail => tail_list(config),
            LookKind::Theme => theme_list(config),
            LookKind::Gradient => gradient_list(config),
            LookKind::Font => font_list(config),
        };
    }
    if matches!(arg, "默认" | "default" | "恢复") {
        update_override(key, |entry| match kind {
            LookKind::Style => entry.style = None,
            LookKind::Tail => entry.tail = None,
            LookKind::Theme => entry.theme = None,
            LookKind::Gradient => entry.gradient = None,
            LookKind::Font => entry.font = None,
        });
        return "这一项回到配置里的值了（本次运行）。".to_string();
    }
    let resolved = match kind {
        LookKind::Style => theme::normalize_style(arg).map(|value| (value, theme::style_name(value))),
        LookKind::Tail => theme::normalize_tail(arg).map(|value| (value, theme::tail_name(value))),
        LookKind::Theme => theme::normalize_theme(arg).map(|value| (value, theme::theme_name(value))),
        LookKind::Gradient => theme::normalize_gradient(arg).map(|value| (value, theme::gradient_name(value))),
        LookKind::Font => theme::normalize_font(arg).map(|value| (value, theme::font_name(value))),
    };
    let Some((value, name)) = resolved else {
        return match kind {
            LookKind::Style => format!("没有这个样式。可选：{}", theme::STYLES.iter().map(|(id, name, _)| format!("{name}（{id}）")).collect::<Vec<_>>().join("、")),
            LookKind::Theme => format!("没有这个配色。可选：{}", theme::THEMES.iter().map(|theme| format!("{}（{}）", theme.name, theme.id)).chain(std::iter::once("自动（auto）".to_string())).collect::<Vec<_>>().join("、")),
            LookKind::Tail => "尾巴只有三个方向：朝右（右 / right）、朝左（左 / left）、不画（无 / none）。".to_string(),
            LookKind::Gradient => format!("没有这个渐变。可选：{}", theme::GRADIENTS.iter().map(|(id, name)| format!("{name}（{id}）")).collect::<Vec<_>>().join("、")),
            LookKind::Font => format!("没有这个字体。可选：{}", theme::FONTS.iter().map(|(id, name)| format!("{name}（{id}）")).collect::<Vec<_>>().join("、")),
        };
    };
    update_override(key, |entry| match kind {
        LookKind::Style => entry.style = Some(value.to_string()),
        LookKind::Tail => entry.tail = Some(value.to_string()),
        LookKind::Theme => entry.theme = Some(value.to_string()),
        LookKind::Gradient => entry.gradient = Some(value.to_string()),
        LookKind::Font => entry.font = Some(value.to_string()),
    });
    format!(
        "这个会话的{}换成「{}」了（本次运行）。发「气泡 预览」看看；想长期用发「气泡 保存」。",
        match kind {
            LookKind::Style => "样式",
            LookKind::Tail => "尾巴方向",
            LookKind::Theme => "配色",
            LookKind::Gradient => "渐变",
            LookKind::Font => "字体",
        },
        name
    )
}

fn gradient_list(config: &Config) -> String {
    let current = config.look.gradient.as_str();
    let mut text = String::from("炫彩渐变：\n");
    for (id, name) in theme::GRADIENTS {
        let about = match *id {
            "off" => "每条都用主题本来的颜色",
            "theme" => "同色系里轻轻挪一点；不同消息、同一张图里的每条都会略有不同",
            _ => "同色系里挪得更明显，仍然保证字与底的对比度",
        };
        text.push_str(&format!(
            "{}· {}（{id}）—— {about}\n",
            if *id == current { "● " } else { "　 " },
            name
        ));
    }
    text.push_str("发「气泡 渐变 <名字>」换。");
    text
}

fn style_list(config: &Config) -> String {
    let current = config.look.style.as_str();
    let mut text = String::from("气泡样式：\n");
    for (id, name, about) in theme::STYLES {
        text.push_str(&format!(
            "{}· {}（{id}）—— {about}\n",
            if *id == current { "● " } else { "　 " },
            name
        ));
    }
    text.push_str("发「气泡 样式 <名字>」换；只在这个会话生效，保存用「气泡 保存」。");
    text
}

fn tail_list(config: &Config) -> String {
    let current = config.look.tail.as_str();
    let mut text = String::from("气泡朝向（尾巴在哪边）：\n");
    for (id, name, about) in theme::TAILS {
        text.push_str(&format!(
            "{}· {}（{id}）—— {about}\n",
            if *id == current { "● " } else { "　 " },
            name
        ));
    }
    text.push_str("一张图只有一个方向，只能对上其中一边；发「气泡 尾巴 <方向>」换，保存用「气泡 保存」。");
    text
}

fn theme_list(config: &Config) -> String {
    let current = config.look.theme.as_str();
    let mut text = String::from("配色主题：\n");
    for theme in theme::THEMES {
        text.push_str(&format!(
            "{}· {}（{}）\n",
            if theme.id == current { "● " } else { "　 " },
            theme.name,
            theme.id
        ));
    }
    text.push_str(&format!(
        "{}· 自动（auto）—— 白天青玉、夜里墨\n发「气泡 配色 <名字>」换。",
        if current == "auto" { "● " } else { "　 " }
    ));
    text
}

fn font_list(config: &Config) -> String {
    let current = config.look.font.as_str();
    let mut text = String::from("字体：\n");
    for (id, name) in theme::FONTS {
        text.push_str(&format!(
            "{}· {}（{id}）\n",
            if *id == current { "● " } else { "　 " },
            name
        ));
    }
    text.push_str("发「气泡 字体 <名字>」换。");
    text
}

fn status_text(config: &Config, effective: &Config, key: &str) -> String {
    let on = effective_enabled(config, key);
    let mut lines = Vec::new();
    if !config.enabled {
        lines.push("聊天气泡：插件总开关关着；到控制台「插件 → 聊天气泡」打开，或 /ctl on bubble。".to_string());
    } else if on {
        lines.push("聊天气泡：这个会话开着。".to_string());
    } else {
        lines.push("聊天气泡：这个会话先关着（本次运行临时关闭）。".to_string());
    }
    let theme_label = if effective.look.theme == "auto" {
        "自动".to_string()
    } else {
        theme::theme_name(&effective.look.theme).to_string()
    };
    lines.push(format!(
        "样式 {}（{}） · 朝向 {}（{}） · 配色 {}（{}） · 渐变 {}（{}） · 字体 {}（{}） · {}px · {:.1}× · 单张 ≤ {} KB",
        theme::style_name(&effective.look.style),
        effective.look.style,
        theme::tail_name(&effective.look.tail),
        effective.look.tail,
        theme_label,
        effective.look.theme,
        theme::gradient_name(&effective.look.gradient),
        effective.look.gradient,
        theme::font_name(&effective.look.font),
        effective.look.font,
        effective.look.font_size,
        effective.image.scale,
        effective.image.max_kb
    ));
    lines.push(format!(
        "合并 {} 秒内连发的消息，最多 {} 条；单条最多 {} 字。",
        effective.merge_seconds, effective.merge_max, effective.max_chars
    ));
    if effective.look.style == "pure" {
        lines.push("纯净样式：不显示时间、名字与头像，留白最紧，字占满整张图。".to_string());
    }
    lines.push("不动：指令、带链接、带图片 / @ / 表情 / 卡片、超过字数的消息。".to_string());
    {
        let stats = stats();
        if stats.converted > 0 {
            let avg = if stats.renders > 0 {
                stats.render_ms as f64 / stats.renders as f64 / 1000.0
            } else {
                0.0
            };
            lines.push(format!(
                "这次运行：{} 条 → {} 张，共 {} KB，平均 {:.2} 秒一张。",
                stats.converted,
                stats.images,
                stats.bytes / 1024,
                avg
            ));
            if let Some((at, line)) = &stats.last {
                lines.push(format!("最近一次 {}：{}", clock(*at), line));
            }
        } else {
            lines.push("这次运行还没有换过。".to_string());
        }
        if stats.recall_failed > 0 || stats.render_failed > 0 || stats.send_failed > 0 {
            lines.push(format!(
                "失败：撤回 {} 次、出图 {} 次、发送 {} 次（原文都留着或补发了）。",
                stats.recall_failed, stats.render_failed, stats.send_failed
            ));
        }
    }
    let overridden = overrides()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(key)
        .is_some_and(|entry| {
            entry.enabled.is_some()
                || entry.style.is_some()
                || entry.theme.is_some()
                || entry.gradient.is_some()
                || entry.font.is_some()
        });
    if overridden {
        lines.push("这里有本次运行的临时改动；发「气泡 重置」回到配置。".to_string());
    }
    lines.join("\n")
}

fn clock(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|at| {
            at.with_timezone(&crate::clock::beijing())
                .format("%H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

// ==================== 控制台 ====================

#[derive(Default)]
struct Stats {
    converted: u64,
    images: u64,
    bytes: u64,
    render_ms: u128,
    renders: u64,
    recall_failed: u64,
    render_failed: u64,
    send_failed: u64,
    last: Option<(i64, String)>,
    error: Option<(i64, String)>,
}

fn stats() -> std::sync::MutexGuard<'static, Stats> {
    static STATS: OnceLock<Mutex<Stats>> = OnceLock::new();
    STATS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now() -> i64 {
    crate::clock::beijing_now().timestamp()
}

fn seen() -> &'static Mutex<HashMap<String, i64>> {
    static SEEN: OnceLock<Mutex<HashMap<String, i64>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

fn note_seen(group: &str) {
    const LIMIT: usize = 512;
    let id = crate::plugins::normalize_id(group);
    if id.is_empty() {
        return;
    }
    let mut all = seen()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if all.len() >= LIMIT && !all.contains_key(&id) {
        all.retain(|_, at| now() - *at < 86_400);
    }
    all.insert(id, now());
}

fn scope_lines(policy: &ChannelConfig, private: bool) -> Vec<String> {
    let mut lines = Vec::new();
    if policy.white.is_empty() {
        if policy.black.is_empty() {
            lines.push("生效的群：全部群（[channels.bubble] 没配白名单）".to_string());
        } else {
            lines.push(format!("生效的群：除了 {}（黑名单）", policy.black.join("、")));
        }
    } else {
        let seen = seen()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let listed = policy
            .white
            .iter()
            .map(|id| match seen.contains_key(&crate::plugins::normalize_id(id)) {
                true => format!("{id} ✓"),
                false => format!("{id}（还没收到过手发消息）"),
            })
            .collect::<Vec<_>>()
            .join("、");
        lines.push(format!("生效的群：{} 个 —— {listed}", policy.white.len()));
        if !policy.black.is_empty() {
            lines.push(format!("不生效的群：{}（黑名单）", policy.black.join("、")));
        }
    }
    lines.push(if private {
        "私聊里的手发消息也处理。".to_string()
    } else {
        "只在群里处理；私聊要打开「私聊也处理」。".to_string()
    });
    lines
}

/// 控制台插件页上的「现在的情况」。
pub(crate) fn live(ctx: &Context) -> serde_json::Value {
    let config: Config = get_config_or_default(ctx);
    let policy = ctx
        .config
        .read()
        .unwrap()
        .channel(Config::NAME)
        .cloned()
        .unwrap_or_default();
    let mut lines = Vec::new();
    lines.push(if config.enabled {
        "插件开着：号主亲手发的纯文字会先撤回，再换成气泡图重发。".to_string()
    } else {
        "插件总开关关着；打开上面的「启用」后才处理。".to_string()
    });
    let theme_label = if config.look.theme == "auto" {
        "自动".to_string()
    } else {
        theme::theme_name(&config.look.theme).to_string()
    };
    lines.push(format!(
        "样式 {} · 配色 {} · 渐变 {} · 字体 {} · {}px · {:.1}× · 单张 ≤ {} KB",
        theme::style_name(&config.look.style),
        theme_label,
        theme::gradient_name(&config.look.gradient),
        theme::font_name(&config.look.font),
        config.look.font_size,
        config.image.scale,
        config.image.max_kb
    ));
    if config.look.style == "pure" {
        lines.push("纯净样式：只有气泡，不显示时间、名字与头像，留白最紧。".to_string());
    }
    lines.push(format!(
        "合并 {} 秒内连发的消息，最多 {} 条；单条最多 {} 字；{}",
        config.merge_seconds,
        config.merge_max,
        config.max_chars,
        match config.image.format.as_str() {
            "png" => "只出 PNG",
            "jpeg" => "只出 JPEG",
            _ => "PNG 太大时自动换 JPEG",
        }
    ));
    lines.extend(scope_lines(&policy, config.private));
    {
        let stats = stats();
        if stats.converted > 0 {
            let last = stats
                .last
                .as_ref()
                .map(|(at, line)| format!("，最近一次 {}：{line}", clock(*at)))
                .unwrap_or_default();
            lines.push(format!(
                "这次运行换了 {} 条、出了 {} 张（共 {} KB）{last}",
                stats.converted,
                stats.images,
                stats.bytes / 1024
            ));
        } else {
            lines.push("这次运行还没有换过。".to_string());
        }
        if stats.recall_failed > 0 || stats.render_failed > 0 || stats.send_failed > 0 {
            lines.push(format!(
                "失败：撤回 {} 次、出图 {} 次、发送 {} 次；原文都留着或补发了。",
                stats.recall_failed, stats.render_failed, stats.send_failed
            ));
        }
        if let Some((at, error)) = &stats.error {
            lines.push(format!("{} 出过一次错：{error}", clock(*at)));
        }
    }
    lines.push("点「预览效果」按当前配置现出一张，不往群里发；「发一条试试」发到号主私聊。".to_string());
    serde_json::json!({ "lines": lines, "test": true, "preview": true })
}

/// 控制台的「发一条试试」：按当前配置出一张，发到号主自己的私聊。
pub(crate) async fn test(ctx: &Context) -> Result<String, String> {
    let config: Config = get_config_or_default(ctx);
    let links = satori::logins();
    let Some((bot, writer)) = links.first().cloned() else {
        return Err("还没连上账号，等机器人连上再试".into());
    };
    let me = bot.self_id();
    if me.is_empty() {
        return Err("还没拿到登录账号".into());
    }
    let mut ctx = ctx.clone();
    ctx.bot = bot;
    let rendered = card::render_preview(&ctx, &config).await?;
    // 换成不带事件的上下文，才会开在自己和自己的会话里。
    ctx.event = EventType::Init;
    send_msg(
        &ctx,
        writer,
        None,
        Some(me.as_str()),
        Message::new().image_described(format!("base64://{}", rendered.base64), "聊天气泡预览"),
    )
    .await
    .map_err(|error| format!("没发到你的私聊：{error}"))?;
    Ok("已把一张气泡预览发到你的私聊（登录账号和自己那个会话）".to_string())
}

/// 控制台里的实时预览：只出图，不发送。
pub(crate) async fn preview(ctx: &Context) -> Result<String, String> {
    let config: Config = get_config_or_default(ctx);
    let mut ctx = ctx.clone();
    if let Some((bot, _)) = satori::logins().first() {
        ctx.bot = bot.clone();
    }
    let rendered = card::render_preview(&ctx, &config).await?;
    Ok(rendered.data_url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use simd_json::OwnedValue;
    use simd_json::owned::Object;

    fn raw(segments: &[(&str, &[(&str, &str)])]) -> crate::event::Event {
        let mut message = Vec::new();
        for (kind, pairs) in segments {
            let mut data = Object::new();
            for (key, value) in *pairs {
                data.insert((*key).into(), OwnedValue::from(*value));
            }
            message.push(serde_json::json!({ "type": kind, "data": data }));
        }
        serde_json::to_value(serde_json::json!({ "message": message }))
            .ok()
            .and_then(|value| simd_json::serde::to_owned_value(value).ok())
            .unwrap()
    }

    #[test]
    fn only_text_and_reply_are_eligible() {
        let text = raw(&[
            ("reply", &[("id", "42")]),
            ("text", &[("text", "你好")]),
            ("text", &[("text", "，世界")]),
        ]);
        assert_eq!(
            text_and_reply(&text),
            Some(("你好，世界".to_string(), Some("42".to_string())))
        );
        let image = raw(&[("text", &[("text", "看图")]), ("image", &[("file", "x")])]);
        assert_eq!(text_and_reply(&image), None);
        let at = raw(&[("at", &[("qq", "7")]), ("text", &[("text", "在吗")])]);
        assert_eq!(text_and_reply(&at), None);
    }

    fn sample_config() -> Config {
        Config {
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn default_config_is_valid_and_conservative() {
        let config = Config::default();
        config.check().unwrap();
        assert!(!config.enabled);
        assert!(config.skip_commands);
        assert!(config.skip_links);
        assert_eq!(config.look.style, "glass");
        assert_eq!(config.look.theme, "mono");
        assert_eq!(config.look.gradient, "vivid", "炫彩渐变默认开着");
    }

    #[test]
    fn bad_values_are_explained() {
        let mut config = sample_config();
        config.look.style = "round".into();
        assert!(config.check().unwrap_err().contains("look.style"));
        config.look.style = "soft".into();
        config.look.tail = "center".into();
        assert!(config.check().unwrap_err().contains("look.tail"));
        config.look.tail = "left".into();
        config.image.scale = 9.0;
        assert!(config.check().unwrap_err().contains("image.scale"));
        config.image.scale = 2.0;
        config.look.gradient = "rainbow".into();
        assert!(config.check().unwrap_err().contains("look.gradient"));
    }

    #[test]
    fn color_overrides_must_stay_readable() {
        let mut config = sample_config();
        config.colors.custom = true;
        config.colors.text = "#eeeeee".into();
        config.colors.bubble = "#f5f5f5".into();
        assert!(config.check().is_err());
    }

    #[test]
    fn a_continuous_typist_still_flushes_at_the_hold_limit() {
        let hold = Duration::from_secs(4);
        let scheduled = Duration::from_secs(3);
        // 一直在打字：离上次开口还不到预定的等待，但已经等满了上限。
        assert!(flush_due(false, Duration::from_millis(300), hold, hold, scheduled));
        // 刚说完一句：既没停够，也没到上限，再等等。
        assert!(!flush_due(false, Duration::from_millis(300), Duration::from_secs(1), hold, scheduled));
        // 停够了。
        assert!(flush_due(false, scheduled, Duration::from_secs(2), hold, scheduled));
        // 攒满了。
        assert!(flush_due(true, Duration::ZERO, Duration::ZERO, hold, scheduled));
    }

    #[test]
    fn command_detection_covers_prefixes_and_symbols() {
        let prefixes = vec!["/".to_string()];
        assert!(looks_like_command_with(&prefixes, "/ctl list"));
        assert!(looks_like_command_with(&prefixes, "/#foo"));
        assert!(looks_like_command_with(&prefixes, "oai deepseek"));
        assert!(!looks_like_command_with(&prefixes, "今天天气不错"));
        let bang = vec!["!".to_string()];
        assert!(!looks_like_command_with(&bang, "今天天气不错"));
        assert!(looks_like_command_with(&bang, "!help"));
        // 没配前缀时，以 / 开头的普通句子不算指令。
        assert!(!looks_like_command_with(&[], "/不是指令"));
    }
}
