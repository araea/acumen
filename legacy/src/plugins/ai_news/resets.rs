//! 额度重置提醒：跟踪 AIHOT 2.0 的五家额度重置（Codex / Claude / Antigravity / Grok Bot / MiniMax）。
//!
//! 官方为每家单独提供 `/api/v1/<provider>-resets/recent`：只含最近 7 天与尚未落地的
//! 事件，响应只有几 KB，支持 ETag 条件请求，建议每 10 分钟轮询。事件会经历
//! 「已预告 / 进行中 → 已确认」；这里只推两个有信息量的转折：
//!   1. 一条新事件首次出现（且尚未确认）时提醒一次预告；
//!   2. 状态变成「已确认」时提醒一次落地。
//! 同一条事件在每一档只提醒一次；第一次启动或首次轮询一家供应商只记基线，
//! 不把此前已经确认过的重置当成刚刚发生。与实时快报共用目标开关、静默时段与
//! 免打扰设置：目标用 `/ai实时关闭` 关掉即时推送时，额度重置提醒也随之停掉。
//!
//! 持久状态在 `data/ai_news/resets.json`：每家的事件账本（状态与已通知阶段）与
//! 每个目标尚未送出的提醒。投递失败时保留队列，下一节拍重试。

use super::api::{self, ApiError, Poll};
use super::pusher::{self, Payload};
use super::{AiNewsConfig, LOG_TARGET, PushTarget, load_config};
use crate::adapters::satori::LockedWriter;
use crate::event::Context;
use crate::storage::JsonState;
use chrono::{DateTime, Utc};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// 五家额度重置的接口 slug 与展示名。顺序就是手动查看与日志里的固定顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderInfo {
    /// 接口 slug：`/api/v1/<slug>-resets/recent`
    pub slug: &'static str,
    /// 展示名：Codex / Claude / Antigravity / Grok Bot / MiniMax
    pub name: &'static str,
    /// 官网说明页
    pub page: &'static str,
    /// 指令里认的别名（小写）
    pub aliases: &'static [&'static str],
}

pub const PROVIDERS: &[ProviderInfo] = &[
    ProviderInfo {
        slug: "codex",
        name: "Codex",
        page: "https://aihot.news/codex-reset",
        aliases: &["codex", "openai", "gpt", "chatgpt"],
    },
    ProviderInfo {
        slug: "claude",
        name: "Claude",
        page: "https://aihot.news/claude-reset",
        aliases: &["claude", "anthropic", "opus", "sonnet"],
    },
    ProviderInfo {
        slug: "antigravity",
        name: "Antigravity",
        page: "https://aihot.news/antigravity-reset",
        aliases: &["antigravity", "ag", "反重力"],
    },
    ProviderInfo {
        slug: "grok-bot",
        name: "Grok Bot",
        page: "https://aihot.news/grok-bot-reset",
        aliases: &["grok", "grokbot", "grok-bot", "xai", "bot"],
    },
    ProviderInfo {
        slug: "minimax",
        name: "MiniMax",
        page: "https://aihot.news/minimax-reset",
        aliases: &["minimax", "mm", "海螺"],
    },
];

pub fn provider_by_slug(slug: &str) -> Option<&'static ProviderInfo> {
    PROVIDERS.iter().find(|provider| provider.slug == slug)
}

/// 把指令里的词认成供应商：`codex` / `Claude` / `grok` / `MiniMax`……
pub fn parse_provider(raw: &str) -> Option<&'static ProviderInfo> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let mut cleaned = raw.trim();
    loop {
        let before = cleaned.len();
        for suffix in ["的", "重置", "额度"] {
            if let Some(head) = cleaned.strip_suffix(suffix) {
                cleaned = head.trim();
            }
        }
        if cleaned.len() == before {
            break;
        }
    }
    let cleaned = cleaned.to_ascii_lowercase();
    if cleaned.is_empty() {
        return None;
    }
    PROVIDERS.iter().find(|provider| {
        provider.slug.eq_ignore_ascii_case(&cleaned)
            || provider.name.eq_ignore_ascii_case(&cleaned)
            || provider.aliases.contains(&cleaned.as_str())
    })
}

/// 每个供应商各自一个 ETag 分区，互不覆盖
pub fn poll_scope(slug: &str) -> &'static str {
    match slug {
        "codex" => "reset:codex",
        "claude" => "reset:claude",
        "antigravity" => "reset:antigravity",
        "grok-bot" => "reset:grok-bot",
        "minimax" => "reset:minimax",
        _ => "reset:unknown",
    }
}

/// 一条重置事件里的源帖（官方帖子与引用上下文）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResetPost {
    pub stage: String,
    pub author: String,
    pub published_at: Option<String>,
    pub text: String,
    pub full_text: Option<String>,
    pub original_text: Option<String>,
    pub url: Option<String>,
}

impl ResetPost {
    /// 展示用的正文：优先完整译文，其次短译文，再退原文
    pub fn body(&self) -> Option<&str> {
        let full = self.full_text.as_deref().map(str::trim).filter(|s| !s.is_empty());
        let short = {
            let text = self.text.trim();
            (!text.is_empty()).then_some(text)
        };
        let original = self
            .original_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        full.or(short).or(original)
    }

    /// 来源账号的展示名：X 上只给 handle，映射成人话
    pub fn author_label(&self) -> Option<String> {
        let author = self.author.trim().trim_start_matches('@');
        if author.is_empty() {
            return None;
        }
        let label = match author.to_ascii_lowercase().as_str() {
            "thsottiaux" => "Tibo（OpenAI）",
            "ajambrosino" => "Andrew（OpenAI）",
            "_mohansolo" => "Varun（Google）",
            "claudedevs" => "ClaudeDevs",
            "lydiahallie" => "Lydia Hallie",
            "bot" => "Grok Bot",
            "ronny_minimax" => "Ronny（MiniMax）",
            "entertheriver" => "葬AI",
            _ => return Some(format!("@{author}")),
        };
        Some(label.to_string())
    }
}

/// 一条额度重置事件
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ResetEvent {
    pub id: String,
    /// direct_reset（直接重置）或 reset_credit（发重置卡）
    pub kind: String,
    /// 旧版兼容标签（全员重置 / 发重置卡）
    pub legacy_label: String,
    /// 来源限定的展示标签（官方 2.0 起优先它）
    pub display_label: String,
    /// 顶层状态（旧版口径）
    pub status: String,
    /// `presentation.status`：更细的展示状态（announced / in_progress / confirmed / …）
    pub presentation_status: String,
    pub title: String,
    pub scope: String,
    pub audience: String,
    pub products: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub confirmed_at: Option<String>,
    pub occurred_on: Option<String>,
    pub schedule_label: Option<String>,
    pub schedule_from: Option<String>,
    pub schedule_through: Option<String>,
    pub estimate_label: Option<String>,
    pub posts: Vec<ResetPost>,
    pub url: Option<String>,
}

impl ResetEvent {
    /// 展示用状态：优先 `presentation.status`，旧响应退回顶层 `status`
    pub fn effective_status(&self) -> &str {
        let presentation = self.presentation_status.trim();
        if presentation.is_empty() {
            self.status.trim()
        } else {
            presentation
        }
    }

    pub fn display_title(&self) -> &str {
        let title = self.title.trim();
        if !title.is_empty() {
            return title;
        }
        let label = self.display_label.trim();
        if !label.is_empty() {
            return label;
        }
        let legacy = self.legacy_label.trim();
        if !legacy.is_empty() {
            return legacy;
        }
        "额度重置"
    }

    /// 最近一条源帖（接口按时间倒序给了 posts，这里再按时间稳一次）
    pub fn latest_post(&self) -> Option<&ResetPost> {
        self.posts.iter().max_by_key(|post| {
            post.published_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp())
                .unwrap_or(i64::MIN)
        })
    }

    /// 预告/确认的时间说明：优先官方排期标签，再退回预计窗口标签
    pub fn timing_label(&self) -> Option<&str> {
        [&self.schedule_label, &self.estimate_label]
            .into_iter()
            .filter_map(|v| v.as_deref())
            .map(str::trim)
            .find(|s| !s.is_empty())
    }

    /// 观众范围/产品名，用于展示限定条件
    pub fn condition_text(&self) -> Option<String> {
        let mut parts: Vec<&str> = Vec::new();
        for value in [&self.audience, &self.products] {
            let value = value.trim();
            if !value.is_empty() && !parts.contains(&value) {
                parts.push(value);
            }
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// 状态的中文说法
pub fn status_label(status: &str) -> &str {
    match status.trim() {
        "announced" => "已预告",
        "in_progress" => "进行中",
        "confirmed" => "已确认",
        "expired_unconfirmed" => "预计已过·待确认",
        "likely_completed" => "预计已落地·待确认",
        "" => "状态未知",
        other => other,
    }
}

pub fn is_confirmed(status: &str) -> bool {
    status.trim() == "confirmed"
}

pub fn is_upcoming(status: &str) -> bool {
    matches!(status.trim(), "announced" | "in_progress")
}

/// 一家的 `recent` 响应
#[derive(Debug, Clone, Default)]
pub struct ResetFeed {
    pub events: Vec<ResetEvent>,
}

fn optional_text(v: &JsonValue, key: &str) -> Option<String> {
    v.get(key)
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn parse_post(v: &JsonValue) -> Option<ResetPost> {
    let text = optional_text(v, "text").unwrap_or_default();
    let full_text = optional_text(v, "fullText");
    let original_text = optional_text(v, "originalText");
    if text.is_empty() && full_text.is_none() && original_text.is_none() {
        return None;
    }
    Some(ResetPost {
        stage: optional_text(v, "stage").unwrap_or_default(),
        author: optional_text(v, "author").unwrap_or_default(),
        published_at: optional_text(v, "publishedAt"),
        text,
        full_text,
        original_text,
        url: optional_text(v, "url"),
    })
}

fn parse_event(v: &JsonValue) -> Option<ResetEvent> {
    let id = optional_text(v, "id")?;
    let title = optional_text(v, "title").unwrap_or_default();
    let presentation = v.get("presentation").unwrap_or(&JsonValue::Null);
    let schedule = v.get("schedule").unwrap_or(&JsonValue::Null);
    let estimate = v.get("estimate").unwrap_or(&JsonValue::Null);
    let mut posts: Vec<ResetPost> = v
        .get("posts")
        .and_then(JsonValue::as_array)
        .map(|posts| posts.iter().filter_map(parse_post).collect())
        .unwrap_or_default();
    posts.sort_by_key(|post| {
        std::cmp::Reverse(
            post.published_at
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.timestamp())
                .unwrap_or(i64::MIN),
        )
    });
    Some(ResetEvent {
        id,
        kind: optional_text(v, "type").unwrap_or_default(),
        legacy_label: optional_text(v, "label").unwrap_or_default(),
        display_label: optional_text(v, "displayLabel").unwrap_or_default(),
        status: optional_text(v, "status").unwrap_or_default(),
        presentation_status: optional_text(presentation, "status").unwrap_or_default(),
        title,
        scope: optional_text(v, "scope").unwrap_or_default(),
        audience: optional_text(presentation, "audienceZh").unwrap_or_default(),
        products: optional_text(presentation, "productsZh").unwrap_or_default(),
        created_at: optional_text(v, "createdAt"),
        updated_at: optional_text(v, "updatedAt"),
        confirmed_at: optional_text(v, "confirmedAt"),
        occurred_on: optional_text(v, "occurredOn"),
        schedule_label: optional_text(schedule, "label"),
        schedule_from: optional_text(schedule, "from"),
        schedule_through: optional_text(schedule, "through"),
        estimate_label: optional_text(estimate, "label"),
        posts,
        url: optional_text(v, "url"),
    })
}

/// 解析一家供应商的 `recent` 响应。事件缺 id 或形状不对就跳过，不拖垮整批。
pub fn parse_feed(value: &JsonValue) -> ResetFeed {
    let feed = value.get("feed").unwrap_or(value);
    let events = feed
        .get("events")
        .and_then(JsonValue::as_array)
        .map(|events| events.iter().filter_map(parse_event).collect())
        .unwrap_or_default();
    ResetFeed { events }
}

/// 抓一家供应商的最近事件；`Poll::Cached` 时带 ETag，未变化返回 `Ok(None)`
pub async fn fetch_feed(
    provider: &ProviderInfo,
    timeout_secs: u64,
    poll: Poll,
) -> Result<Option<ResetFeed>, ApiError> {
    let path = format!("/api/v1/{}-resets/recent", provider.slug);
    let Some(value) = api::get_json(&path, timeout_secs, poll).await? else {
        return Ok(None);
    };
    Ok(Some(parse_feed(&value)))
}

/// 手动查询：拉一家的最近事件，按最近更新倒序
pub async fn fetch_provider_events(
    provider: &ProviderInfo,
    timeout_secs: u64,
) -> Result<Vec<ResetEvent>, ApiError> {
    let feed = fetch_feed(provider, timeout_secs, Poll::Fresh)
        .await?
        .ok_or("AIHOT 额度重置接口无响应体")?;
    let mut events = feed.events;
    sort_events(&mut events);
    Ok(events)
}

fn event_recency(event: &ResetEvent) -> i64 {
    event
        .updated_at
        .as_deref()
        .or(event.confirmed_at.as_deref())
        .or(event.created_at.as_deref())
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp())
        .unwrap_or(i64::MIN)
}

pub fn sort_events(events: &mut [ResetEvent]) {
    events.sort_by_key(|event| std::cmp::Reverse(event_recency(event)));
}

/// 手动查询：并发拉五家，返回按最近更新倒序的全部事件与各家的失败信息
pub async fn fetch_all_events(
    timeout_secs: u64,
) -> (Vec<(&'static ProviderInfo, ResetEvent)>, Vec<String>) {
    let results = join_all(PROVIDERS.iter().map(|provider| async move {
        (provider, fetch_provider_events(provider, timeout_secs).await)
    }))
    .await;
    let mut all = Vec::new();
    let mut errors = Vec::new();
    for (provider, result) in results {
        match result {
            Ok(events) => {
                all.extend(events.into_iter().map(|event| (provider, event)));
            }
            Err(e) => errors.push(format!("{}：{}", provider.name, e)),
        }
    }
    all.sort_by_key(|(_, event)| std::cmp::Reverse(event_recency(event)));
    (all, errors)
}

// ================= 事件账本与提醒队列 =================

/// 提醒的两个阶段
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertStage {
    /// 新出现的预告/进行中事件
    Upcoming,
    /// 已确认落地
    Confirmed,
}

impl AlertStage {
    pub fn key(self) -> &'static str {
        match self {
            Self::Upcoming => "upcoming",
            Self::Confirmed => "confirmed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Upcoming => "重置预告",
            Self::Confirmed => "重置已确认",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct EventRecord {
    status: String,
    updated_at: Option<String>,
    upcoming_notified: bool,
    confirmed_notified: bool,
    last_seen: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingAlert {
    key: String,
    provider: String,
    event: ResetEvent,
    stage: AlertStage,
    queued_ts: i64,
}

impl PendingAlert {
    pub fn provider_info(&self) -> Option<&'static ProviderInfo> {
        provider_by_slug(&self.provider)
    }

    pub fn event(&self) -> &ResetEvent {
        &self.event
    }

    pub fn stage(&self) -> AlertStage {
        self.stage
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct ResetStore {
    /// provider slug → event id → 事件账本
    providers: HashMap<String, HashMap<String, EventRecord>>,
    /// 目标 state_id → 尚未送出的提醒
    pending: HashMap<String, Vec<PendingAlert>>,
}

static STORE: JsonState<ResetStore> =
    JsonState::new(LOG_TARGET, "ai_news", "resets.json", "额度重置状态");

/// 事件账本只留这么久没在 feed 里出现过的记录
const LEDGER_RETAIN_SECONDS: i64 = 14 * 24 * 3600;
/// 待发提醒最多留这么久；断网恢复后不会把很多天前的重置预告当新闻发出去
const ALERT_TTL_SECONDS: i64 = 12 * 3600;

/// 应用一份 feed：更新账本并算出需要提醒的事件。纯函数，便于测试。
fn apply_feed(
    store: &mut ResetStore,
    provider: &ProviderInfo,
    events: &[ResetEvent],
    now: i64,
) -> (Vec<(AlertStage, ResetEvent)>, bool, bool, usize) {
    let baseline = !store.providers.contains_key(provider.slug);
    let ledger = store.providers.entry(provider.slug.to_string()).or_default();
    let mut alerts = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut changed = baseline;

    for event in events {
        let id = event.id.trim();
        if id.is_empty() {
            continue;
        }
        seen.insert(id.to_string());
        let status = event.effective_status().to_string();
        let confirmed = is_confirmed(&status);
        let upcoming = is_upcoming(&status);

        match ledger.get_mut(id) {
            None => {
                changed = true;
                let mut record = EventRecord {
                    status: status.clone(),
                    updated_at: event.updated_at.clone(),
                    upcoming_notified: false,
                    confirmed_notified: false,
                    last_seen: now,
                };
                if baseline {
                    // 已有事件只作基线：预告不再提醒，尚未确认的保留「确认」提醒资格
                    record.upcoming_notified = true;
                    record.confirmed_notified = confirmed;
                } else if confirmed {
                    record.upcoming_notified = true;
                    record.confirmed_notified = true;
                    alerts.push((AlertStage::Confirmed, event.clone()));
                } else if upcoming {
                    record.upcoming_notified = true;
                    alerts.push((AlertStage::Upcoming, event.clone()));
                }
                ledger.insert(id.to_string(), record);
            }
            Some(record) => {
                // last_seen 只需按小时落盘一次，别每 10 分钟重写整份状态文件
                let stale = now - record.last_seen > 3600;
                if record.status != status || record.updated_at != event.updated_at || stale {
                    changed = true;
                }
                record.status = status.clone();
                record.updated_at = event.updated_at.clone();
                record.last_seen = now;
                if confirmed {
                    if !record.confirmed_notified {
                        record.confirmed_notified = true;
                        record.upcoming_notified = true;
                        changed = true;
                        alerts.push((AlertStage::Confirmed, event.clone()));
                    }
                } else if upcoming && !record.upcoming_notified {
                    record.upcoming_notified = true;
                    changed = true;
                    alerts.push((AlertStage::Upcoming, event.clone()));
                }
            }
        }
    }

    let before = ledger.len();
    ledger.retain(|id, record| {
        seen.contains(id) || now - record.last_seen <= LEDGER_RETAIN_SECONDS
    });
    if ledger.len() != before {
        changed = true;
    }
    let baseline_count = if baseline { events.len() } else { 0 };
    (alerts, baseline, changed, baseline_count)
}

/// 把一份 feed 记进账本并把提醒排进各目标的待发队列
async fn record_and_enqueue(
    provider: &'static ProviderInfo,
    events: Vec<ResetEvent>,
    target_ids: Vec<String>,
    now: i64,
) -> (usize, bool, usize) {
    STORE
        .update(move |store| {
            let (alerts, baseline, mut changed, baseline_count) =
                apply_feed(store, provider, &events, now);
            let alert_count = alerts.len();
            for (stage, event) in alerts {
                let key = format!("{}:{}:{}", provider.slug, event.id, stage.key());
                for target_id in &target_ids {
                    let list = store.pending.entry(target_id.clone()).or_default();
                    if !list.iter().any(|alert| alert.key == key) {
                        list.push(PendingAlert {
                            key: key.clone(),
                            provider: provider.slug.to_string(),
                            event: event.clone(),
                            stage,
                            queued_ts: now,
                        });
                        changed = true;
                    }
                }
            }
            let before_pending: usize = store.pending.values().map(Vec::len).sum();
            store.pending.retain(|_, list| {
                list.retain(|alert| now - alert.queued_ts <= ALERT_TTL_SECONDS);
                !list.is_empty()
            });
            if store.pending.values().map(Vec::len).sum::<usize>() != before_pending {
                changed = true;
            }
            ((alert_count, baseline, baseline_count), changed)
        })
        .await
}

// ================= 轮询与投递 =================

const TICK_SECONDS: u64 = 60;
/// 官方建议的轮询下限：10 分钟
pub const MIN_CHECK_MINUTES: u64 = 10;

static LAST_POLL: AtomicI64 = AtomicI64::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
static DELIVERING: AtomicBool = AtomicBool::new(false);

struct RunGuard;

impl Drop for RunGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

struct DeliverGuard;

impl Drop for DeliverGuard {
    fn drop(&mut self) {
        DELIVERING.store(false, Ordering::SeqCst);
    }
}

/// 注册额度重置轮询任务（连接建立后调用一次）
pub fn spawn(ctx: &Context, writer: &LockedWriter) {
    let cfg = load_config(ctx);
    if cfg.resets_enabled {
        info!(
            target: LOG_TARGET,
            "已启用[额度重置提醒]：每 {} 分钟检查 Codex / Claude / Antigravity / Grok Bot / MiniMax 的额度重置，预告与确认各提醒一次。",
            cfg.reset_check_minutes.clamp(MIN_CHECK_MINUTES, 60)
        );
    } else {
        info!(target: LOG_TARGET, "额度重置提醒当前关闭；轮询任务已就位，开启后无需重启即可生效。");
    }
    let ctx = ctx.clone();
    let writer = writer.clone();
    let scheduler = ctx.scheduler.clone();
    scheduler.add_interval(Duration::from_secs(TICK_SECONDS), move || {
            let ctx = ctx.clone();
            let writer = writer.clone();
            async move { tick(ctx, writer).await }
        });
}

async fn tick(ctx: Context, writer: LockedWriter) {
    let cfg = load_config(&ctx);
    if !cfg.enabled || !cfg.resets_enabled {
        return;
    }
    let now = Utc::now().timestamp();
    let interval = cfg.reset_check_minutes.clamp(MIN_CHECK_MINUTES, 60) as i64 * 60;
    let due = now - LAST_POLL.load(Ordering::Relaxed) >= interval;

    if due {
        if RUNNING.swap(true, Ordering::SeqCst) {
            return;
        }
        let _guard = RunGuard;
        LAST_POLL.store(now, Ordering::Relaxed);
        poll_once(&ctx, &writer, &cfg).await;
    }
    deliver_pending(&ctx, &writer, &cfg).await;
}

async fn poll_once(ctx: &Context, writer: &LockedWriter, cfg: &AiNewsConfig) {
    let _ = writer;
    if api::backoff_seconds_left() > 0 {
        info!(target: LOG_TARGET, "额度重置轮询：AIHOT 正在退避，本轮跳过。");
        return;
    }
    let timeout_secs = cfg.request_timeout_seconds;
    let results = join_all(PROVIDERS.iter().map(|provider| async move {
        let poll = Poll::Cached(poll_scope(provider.slug));
        (provider, fetch_feed(provider, timeout_secs, poll).await)
    }))
    .await;

    let targets: Vec<PushTarget> = cfg
        .targets()
        .into_iter()
        .filter(|target| {
            cfg.contains_target(target)
                && !cfg.target_realtime_muted(target)
                && pusher::is_allowed(ctx, target)
        })
        .collect();
    let target_ids: Vec<String> = targets.iter().map(PushTarget::state_id).collect();
    let now = Utc::now().timestamp();
    let mut errors: Vec<String> = Vec::new();
    for (provider, result) in results {
        match result {
            Ok(Some(feed)) => {
                let (alerts, baseline, baseline_count) =
                    record_and_enqueue(provider, feed.events, target_ids.clone(), now).await;
                if baseline {
                    info!(
                        target: LOG_TARGET,
                        "额度重置：{} 已建立基线（{} 条现有事件，不补发）。",
                        provider.name,
                        baseline_count
                    );
                }
                if alerts > 0 {
                    info!(
                        target: LOG_TARGET,
                        "额度重置：{} 有 {} 条新提醒，已排入 {} 个目标。",
                        provider.name,
                        alerts,
                        target_ids.len()
                    );
                }
            }
            Ok(None) => {}
            Err(e) => errors.push(format!("{}：{}", provider.name, e)),
        }
    }
    if !errors.is_empty() {
        warn!(target: LOG_TARGET, "额度重置轮询失败：{}", errors.join("；"));
    }
}

const DELIVERY_BACKOFF_STEPS_SECONDS: [u64; 4] = [60, 120, 240, 480];

struct DeliveryBackoff {
    consecutive_failures: u32,
    retry_after: i64,
}

fn delivery_backoff() -> &'static Mutex<HashMap<String, DeliveryBackoff>> {
    static STATE: OnceLock<Mutex<HashMap<String, DeliveryBackoff>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn delivery_backoff_remaining(target: &PushTarget) -> Option<i64> {
    let guard = delivery_backoff().lock().ok()?;
    let entry = guard.get(&target.state_id())?;
    let remaining = entry.retry_after - Utc::now().timestamp();
    (remaining > 0).then_some(remaining)
}

fn note_delivery_failure(target: &PushTarget) -> u64 {
    let Ok(mut guard) = delivery_backoff().lock() else {
        return 0;
    };
    let entry = guard
        .entry(target.state_id())
        .or_insert(DeliveryBackoff {
            consecutive_failures: 0,
            retry_after: 0,
        });
    entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
    let idx = (entry.consecutive_failures as usize - 1).min(DELIVERY_BACKOFF_STEPS_SECONDS.len() - 1);
    let wait = DELIVERY_BACKOFF_STEPS_SECONDS[idx];
    entry.retry_after = Utc::now().timestamp() + wait as i64;
    wait
}

fn note_delivery_success(target: &PushTarget) {
    if let Ok(mut guard) = delivery_backoff().lock() {
        guard.remove(&target.state_id());
    }
}

async fn peek_pending(
    target_id: String,
    now: i64,
    floor: i64,
    limit: usize,
) -> Vec<PendingAlert> {
    STORE
        .update(move |store| {
            let Some(list) = store.pending.get_mut(&target_id) else {
                return (Vec::new(), false);
            };
            let before = list.len();
            list.retain(|alert| {
                alert.queued_ts >= floor && now - alert.queued_ts <= ALERT_TTL_SECONDS
            });
            list.sort_by_key(|alert| alert.queued_ts);
            let out: Vec<PendingAlert> = list.iter().take(limit.max(1)).cloned().collect();
            (out, before != list.len())
        })
        .await
}

async fn remove_pending(target_id: String, key: String) {
    STORE
        .with(move |store| {
            if let Some(list) = store.pending.get_mut(&target_id) {
                list.retain(|alert| alert.key != key);
            }
        })
        .await;
}

async fn deliver_pending(ctx: &Context, writer: &LockedWriter, cfg: &AiNewsConfig) {
    if DELIVERING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _guard = DeliverGuard;
    let now_bj = Utc::now().with_timezone(&crate::clock::beijing());
    let now = Utc::now().timestamp();
    for target in cfg.targets() {
        if !pusher::is_allowed(ctx, &target) || cfg.target_realtime_muted(&target) {
            continue;
        }
        let (start, end) = cfg.quiet_for_target(&target);
        if super::realtime::in_quiet_hours(now_bj.time(), start, end) {
            continue;
        }
        let floor = super::realtime::quiet_end_floor(now_bj, start, end).unwrap_or(0);
        if let Some(wait) = delivery_backoff_remaining(&target) {
            debug!(target: LOG_TARGET, "{} 额度重置提醒退避中，剩余 {} 秒。", target, wait);
            continue;
        }

        let pending = peek_pending(target.state_id(), now, floor, 2).await;
        for alert in pending {
            let Some(provider) = alert.provider_info() else {
                remove_pending(target.state_id(), alert.key.clone()).await;
                continue;
            };
            let rendered = super::render::render_reset_event(provider, alert.event());
            let html = super::card::reset_event_card(
                provider,
                alert.event(),
                super::card::resolve_theme(&cfg.card_theme),
            );
            let payload = Payload::build(cfg, rendered, Some(html)).await;
            if pusher::deliver(
                ctx,
                writer.clone(),
                &target,
                cfg,
                &payload,
                None,
            )
            .await
            {
                remove_pending(target.state_id(), alert.key.clone()).await;
                note_delivery_success(&target);
                info!(
                    target: LOG_TARGET,
                    "额度重置提醒：{} 收到 {}「{}」（{}）。",
                    target,
                    provider.name,
                    alert.event().display_title(),
                    alert.stage().label()
                );
            } else {
                let wait = note_delivery_failure(&target);
                warn!(
                    target: LOG_TARGET,
                    "额度重置提醒：{} 投递失败，{} 秒后重试；{} 留在队列里。",
                    target,
                    wait,
                    alert.event().display_title()
                );
                break;
            }
        }
    }
}

/// 预加载状态文件（插件初始化时调用）
pub async fn preload() {
    STORE.preload().await;
}

/// 供状态页展示：某目标待发提醒数
pub async fn pending_count(target_id: String) -> usize {
    STORE
        .read(move |store| {
            store
                .pending
                .get(&target_id)
                .map_or(0, |list| list.len())
        })
        .await
}

/// 删除目标或重置目标时清掉还没送出的提醒，避免旧提醒在之后发出
pub async fn clear_pending(target_id: String) {
    STORE
        .with(move |store| {
            store.pending.remove(&target_id);
        })
        .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn provider() -> &'static ProviderInfo {
        provider_by_slug("codex").unwrap()
    }

    fn event(id: &str, status: &str, updated: &str) -> ResetEvent {
        ResetEvent {
            id: id.to_string(),
            status: status.to_string(),
            title: format!("测试事件 {id}"),
            updated_at: Some(updated.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn parses_live_shape_and_presentation_status() {
        let value = json!({
            "schemaVersion": 1,
            "events": [{
                "id": "e1",
                "type": "reset_credit",
                "label": "发重置卡",
                "displayLabel": "重置卡发放",
                "status": "confirmed",
                "presentation": {
                    "status": "likely_completed",
                    "audienceZh": "所有付费用户",
                    "productsZh": "Codex"
                },
                "title": "Codex 重置卡已发放",
                "schedule": {"label": "北京时间约 12月17日 14:00"},
                "posts": [{
                    "stage": "公告",
                    "author": "thsottiaux",
                    "publishedAt": "2026-12-17T10:00:00.000+08:00",
                    "text": "已发放",
                    "fullText": "重置卡已经发放到账。",
                    "url": "https://x.com/example"
                }],
                "url": "https://aihot.news/codex-reset"
            }]
        });
        let feed = parse_feed(&value);
        assert_eq!(feed.events.len(), 1);
        let event = &feed.events[0];
        assert_eq!(event.effective_status(), "likely_completed");
        assert_eq!(status_label(event.effective_status()), "预计已落地·待确认");
        assert_eq!(event.condition_text().as_deref(), Some("所有付费用户 · Codex"));
        assert_eq!(event.latest_post().unwrap().author_label().as_deref(), Some("Tibo（OpenAI）"));
        assert_eq!(event.latest_post().unwrap().body(), Some("重置卡已经发放到账。"));
        assert_eq!(event.timing_label(), Some("北京时间约 12月17日 14:00"));
    }

    #[test]
    fn baseline_does_not_alert_existing_but_alerts_later_confirmation() {
        let mut store = ResetStore::default();
        let (alerts, baseline, changed, count) =
            apply_feed(&mut store, provider(), &[event("a", "announced", "t1")], 100);
        assert!(baseline && changed);
        assert_eq!(count, 1);
        assert!(alerts.is_empty(), "首次只建基线，不补发已有预告");

        let (alerts, baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("a", "confirmed", "t2")], 200);
        assert!(!baseline);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].0, AlertStage::Confirmed);

        let (alerts, _baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("a", "confirmed", "t2")], 300);
        assert!(alerts.is_empty(), "同一事件同一阶段只提醒一次");
    }

    #[test]
    fn new_upcoming_then_confirmed_alert_once_each() {
        let mut store = ResetStore::default();
        // 先建基线（空 feed）
        let (alerts, baseline, _changed, count) = apply_feed(&mut store, provider(), &[], 100);
        assert!(alerts.is_empty());
        assert!(baseline);
        assert_eq!(count, 0);

        let (alerts, _baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("b", "announced", "t1")], 200);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].0, AlertStage::Upcoming);

        let (alerts, _baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("b", "in_progress", "t2")], 300);
        assert!(alerts.is_empty(), "预告阶段只提醒一次");

        let (alerts, _baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("b", "confirmed", "t3")], 400);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].0, AlertStage::Confirmed);

        let (alerts, _baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("b", "confirmed", "t4")], 500);
        assert!(alerts.is_empty());
    }

    #[test]
    fn baseline_existing_confirmed_is_not_replayed() {
        let mut store = ResetStore::default();
        let (alerts, baseline, _changed, count) =
            apply_feed(&mut store, provider(), &[event("c", "confirmed", "t1")], 100);
        assert!(alerts.is_empty());
        assert!(baseline);
        assert_eq!(count, 1);
        let (alerts, _baseline, _changed, _count) =
            apply_feed(&mut store, provider(), &[event("c", "confirmed", "t1")], 200);
        assert!(alerts.is_empty());
    }

    #[test]
    fn provider_aliases_and_scopes() {
        assert_eq!(parse_provider("Codex").unwrap().slug, "codex");
        assert_eq!(parse_provider("claude重置").unwrap().slug, "claude");
        assert_eq!(parse_provider("Grok").unwrap().name, "Grok Bot");
        assert_eq!(parse_provider("海螺").unwrap().slug, "minimax");
        assert!(parse_provider("unknown").is_none());
        assert_eq!(poll_scope("grok-bot"), "reset:grok-bot");
    }

    #[test]
    fn parses_real_codex_recent_snapshot() {
        let value: JsonValue =
            serde_json::from_str(include_str!("fixtures/codex-reset-2026-12-23.json")).unwrap();
        let feed = parse_feed(&value);
        assert_eq!(feed.events.len(), 1);
        let event = &feed.events[0];
        assert_eq!(event.id, "reset-2134162240869916889-1-1");
        assert_eq!(event.effective_status(), "confirmed");
        assert!(event.effective_status() == "confirmed");
        assert_eq!(event.display_title(), "Codex 额度重置已完成");
        assert!(event.timing_label().unwrap().contains("12月20日"));
        assert!(!event.posts.is_empty());
        assert_eq!(event.posts[0].author_label().as_deref(), Some("Tibo（OpenAI）"));
        assert!(event.posts.iter().any(|post| post.body().is_some()));
    }
}
