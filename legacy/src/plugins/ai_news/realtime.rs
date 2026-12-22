//! 实时推送：有效资讯一进 AIHOT 动态池就发到目标会话，而不是等下一个定时档。
//! 默认只轮询精选池以减少信息干扰；需要完整信息流时可显式切换到全量池。
//!
//! ## 为什么是轮询
//!
//! AIHOT 官方明确「没有资讯推送通道」——REST / RSS 不提供 Webhook 或流式订阅，
//! MCP 也只在 Agent 主动调用时读数据。所以「实时」只能由我们这端主动问，
//! 差别在于问得聪明不聪明：
//!
//!   - `/api/v1/items` 的 `Cache-Control` 是 `s-maxage=60`，
//!     比 60 秒更密只会拿到同一份 CDN 缓存副本，纯属浪费；
//!   - 带 `If-None-Match` 时，没有新内容的那些轮次服务端只回一个 304 空响应，
//!     这正是官方推荐频繁轮询的原因——绝大多数轮次几乎不产生流量；
//!   - ETag 分区独立（见 [`api::Poll`]），实时轮询不会把定时档的 304 也一并「吃掉」。
//!   - 首页变化后按 `page.nextCursor` 继续取同一查询的后续页，直到早于所有目标
//!     仍需要的时间点；突发超过 100 条时不再被单页上限截断（见 [`api::follow_items`]）。
//!
//! 官方另有 `/api/v1/selected/snapshot` + `/changes` 增量账本，语义是「在本地维护一份
//! 完整精选副本」：要先分页拉完几千条做基线，之后才按游标消费变更。会话里只需要
//! 「刚出的几条」，为此维护全量镜像是杀鸡用牛刀；OpenAPI 也直接写明这类「只展示今日
//! 精选」的客户端用 `/api/v1/items` 即可，故不采用。
//!
//! ## 怎么保证不吵
//!
//! 实时的代价是节奏不可预期，因此推送前有这些闸：
//!
//!   0. **事件折叠**：接口逐篇返回，同一场发布会官方号、YouTube、HN、几个 X 账号各是
//!      一条；官网把它们折成一张卡片。这里同样折——同一件事只推一次，别家的报道并进
//!      待发事件（卡片上写「另有 N 家信源报道」），或者这件事已经推过了就直接记为
//!      已送达（见 [`super::cluster`]，配置 `fold_same_event`）；
//!   1. **基线**：每个目标第一次被轮询到时只记录时间线（[`state::realtime_status`]），
//!      不推送。否则新装机器或刚开启推送的目标会把时间窗里的存量资讯一次性倒出来；
//!   2. **保鲜期**：只推官网时间轴上落在 `realtime_max_age_minutes` 内的条目
//!      （`timeline_ts`：补录的旧文章按原发布时间算，不冒充新闻）。
//!      Bot 离线一整天再上线时，不会把这一天的旧闻当成「刚刚发生」补发一遍；
//!   3. **单次条数**：一次最多 `realtime_max_items` 条，多出来的留到下一轮；
//!   4. **来源闸门**：默认只读精选池；`/ai实时模式 全部` 才会启用全量池；
//!   5. **容量护栏**：每个目标每小时最多 `realtime_max_per_hour` 次；默认值 60
//!      在正常数据量下等同不限制。静默时段默认关闭，可按目标主动设置；静默期内
//!      既不抓取也不投递，结束后也不补发夜里攒下的资讯（见 `quiet_end_floor`）。
//!   6. **持久待发队列**：超过单次条数、撞上频次上限或发送失败的内容先落盘；
//!      后续即使接口一直返回 304 或进程重启，也会继续按节奏投递，过期内容自动淘汰。
//!   7. **失败退避**：抓取失败按 1/2/4/8 分钟递增跳过（网络恢复后自动继续）；
//!      投递失败的目标按 2/4/8/16 分钟递增跳过，封顶 16 分钟，成功即归零。
//!      断网时投递必然连续失败，没有退避的话每个节拍都要重渲一张卡片图再白发一轮——
//!      2026-09-08 上午就这样空转了 47 分钟。条目留在待发队列里，恢复后照常送达。
//!
//! 实时与定时各自去重：实时线保证每个事件及时送达，定时线仍可把其中的
//! 精选内容整理成回顾；同一条内容、同一件事都不会在同一条推送线上重复出现。
//! 静默时段是一道彻底的静默：消息不发，队列里夜里攒下的条目也会在静默结束
//! 后的第一轮按结束时刻淘汰，不会在早上变成一串迟到的「快报」。真正值得回顾的
//! 内容仍由日报与精选速递覆盖。
//! 分类和静默时段可按目标覆盖，全局配置仍作为没有覆盖时的默认值。

use super::api::{self, Item};
use super::pusher;
use super::state;
use super::{AiNewsConfig, LOG_TARGET, PushTarget, load_config};
use crate::adapters::satori::LockedWriter;
use crate::event::Context;
use chrono::{DateTime, FixedOffset, NaiveTime, TimeZone, Utc};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// 轮询节拍。真正的抓取间隔由配置决定，这里只是最小检查粒度——
/// 用固定节拍 + 时间戳判断，改了间隔配置无需重启即可生效。
const TICK_SECONDS: u64 = 60;

/// 抓取间隔下限：官方给 `/api/v1/items` 的 `s-maxage` 就是 60 秒
pub(super) const MIN_INTERVAL_SECONDS: u64 = 60;

/// 实时轮询的 ETag 分区，与定时档各记各的
const ETAG_SCOPE: &str = "realtime";

/// 上次真正发起抓取的时刻（Unix 秒）
static LAST_POLL: AtomicI64 = AtomicI64::new(0);
/// 抓取失败后的退避截止时刻与连续失败次数
static FETCH_RETRY_AT: AtomicI64 = AtomicI64::new(0);
static FETCH_FAILURES: AtomicU32 = AtomicU32::new(0);
const FETCH_BACKOFF_STEPS_SECONDS: [u64; 4] = [60, 120, 240, 480];
/// 上一轮是否仍在逐目标发送中（目标多时一轮可能跨好几分钟）
static RUNNING: AtomicBool = AtomicBool::new(false);

/// 确保无论从哪条路径返回，重入标记都会被放开
struct RunGuard;

impl Drop for RunGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// 注册实时轮询任务（连接建立后调用一次）
pub fn spawn(ctx: &Context, writer: &LockedWriter) {
    let cfg = load_config(ctx);
    let interval = cfg.realtime_interval_seconds.max(MIN_INTERVAL_SECONDS);

    if cfg.realtime_enabled {
        let quiet = if cfg.realtime_quiet_start.trim().is_empty()
            || cfg.realtime_quiet_end.trim().is_empty()
            || cfg.realtime_quiet_start.trim() == cfg.realtime_quiet_end.trim()
        {
            "不设（全天推送）".to_string()
        } else {
            format!(
                "{}—{}",
                cfg.realtime_quiet_start, cfg.realtime_quiet_end
            )
        };
        info!(
            target: LOG_TARGET,
            "已启用[实时推送]：仅推送{}，每 {} 秒条件轮询一次动态池（保鲜 {} 分钟 · 单次容量 {} 条 · 每目标每小时容量 {} 次 · 静默 {}）",
            cfg.realtime_mode_label(),
            interval,
            cfg.realtime_max_age_minutes.max(1),
            cfg.realtime_max_items.max(1),
            cfg.realtime_max_per_hour.max(1),
            quiet
        );
    } else {
        info!(target: LOG_TARGET, "实时推送当前关闭；轮询任务已就位，开启后无需重启即可生效。");
    }
    if cfg.realtime_interval_seconds < MIN_INTERVAL_SECONDS {
        warn!(
            target: LOG_TARGET,
            "realtime_interval_seconds 低于 {} 秒无意义（AIHOT 的缓存就是 {} 秒），已按下限执行。",
            MIN_INTERVAL_SECONDS, MIN_INTERVAL_SECONDS
        );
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

/// 一次节拍：先判断该不该抓，再决定抓不抓
async fn tick(ctx: Context, writer: LockedWriter) {
    let cfg = load_config(&ctx);
    if !cfg.enabled || !cfg.realtime_enabled {
        return;
    }

    let interval = cfg.realtime_interval_seconds.max(MIN_INTERVAL_SECONDS) as i64;
    let now = Utc::now().timestamp();
    if now - LAST_POLL.load(Ordering::Relaxed) < interval {
        return;
    }

    // 上一轮还在逐目标发送（目标多 + 目标间隔）时不重入
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _guard = RunGuard;
    LAST_POLL.store(now, Ordering::Relaxed);

    poll_once(ctx, writer, cfg).await;
}

/// 抓一次配置的数据源，把够新的条目发给还没看过它们的目标
async fn poll_once(ctx: Context, writer: LockedWriter, cfg: AiNewsConfig) {
    let now_bj = Utc::now().with_timezone(&crate::clock::beijing());
    let clock_now = now_bj.time();
    // 刚结束的那段静默，结束时刻就是本轮的下限：夜里攒下的资讯不补发。
    let mut floors: HashMap<PushTarget, i64> = HashMap::new();
    let mut targets: Vec<PushTarget> = Vec::new();
    for target in cfg.targets() {
        if cfg.target_realtime_muted(&target) {
            continue;
        }
        let (start, end) = cfg.quiet_for_target(&target);
        if in_quiet_hours(clock_now, start, end) {
            continue;
        }
        floors.insert(target.clone(), quiet_end_floor(now_bj, start, end).unwrap_or(0));
        targets.push(target);
    }
    if targets.is_empty() {
        return;
    }

    // 先为每个有效目标建立时间线，再请求接口。这样即便接口本轮返回 304，
    // 新加入或刚重新开启实时推送的目标也已经完成基线对齐；下一条真正的新资讯
    // 会正常送达，不会在“第一次看到内容变化”时才建基线并被吃掉。
    let mut statuses = HashMap::with_capacity(targets.len());
    for target in &targets {
        if !pusher::is_allowed(&ctx, target) {
            continue;
        }
        let status = state::realtime_status(target.state_id()).await;
        if status.just_primed {
            info!(
                target: LOG_TARGET,
                "{} 已建立实时基线，从此刻后的新资讯开始推送。", target
            );
        }
        statuses.insert(target.clone(), status);
    }
    if statuses.is_empty() {
        return;
    }

    let now = Utc::now().timestamp();
    let max_age = cfg.realtime_max_age_minutes.max(1) * 60;
    let freshness_floor = now - max_age;
    // 取所有目标所需历史的并集：最老的那个下限决定游标翻到哪儿。
    // 刚开启的目标基线就是此刻，因此不会为了它翻取窗口里的旧闻。
    let oldest_needed = statuses
        .iter()
        .map(|(target, status)| {
            status
                .since
                .max(floors.get(target).copied().unwrap_or(0))
                .max(freshness_floor)
        })
        .min()
        .unwrap_or(freshness_floor);
    // 退避或 304 只跳过抓取，不跳过队列投递；此前积压的资讯仍可继续发送。
    let retry_left = FETCH_RETRY_AT.load(Ordering::Relaxed) - now;
    let stamped: Vec<Stamped> = if api::backoff_seconds_left() > 0 {
        debug!(target: LOG_TARGET, "实时推送：AIHOT 要求退避，先处理本地待发队列。");
        Vec::new()
    } else if retry_left > 0 {
        debug!(
            target: LOG_TARGET,
            "实时轮询退避中（剩余 {} 秒），先处理本地待发队列。",
            retry_left
        );
        Vec::new()
    } else {
        match pusher::fetch_realtime_for_push(
            &cfg,
            api::Poll::Cached(ETAG_SCOPE),
            oldest_needed,
        )
        .await
        {
            Ok(Some(items)) => {
                FETCH_FAILURES.store(0, Ordering::Relaxed);
                FETCH_RETRY_AT.store(0, Ordering::Relaxed);
                items
                    .into_iter()
                    .filter_map(|item| {
                        Some(Stamped {
                            ts: item.timeline_ts()?,
                            key: item.dedupe_key()?,
                            item,
                        })
                    })
                    .filter(|stamped| now - stamped.ts <= max_age)
                    .collect()
            }
            // 304：没有新快照，但持久队列可能仍有上一轮未发完的内容
            Ok(None) => {
                FETCH_FAILURES.store(0, Ordering::Relaxed);
                FETCH_RETRY_AT.store(0, Ordering::Relaxed);
                Vec::new()
            }
            Err(e) => {
                let failures = FETCH_FAILURES.fetch_add(1, Ordering::Relaxed) + 1;
                let idx = (failures as usize - 1).min(FETCH_BACKOFF_STEPS_SECONDS.len() - 1);
                let wait = FETCH_BACKOFF_STEPS_SECONDS[idx];
                FETCH_RETRY_AT.store(now + wait as i64, Ordering::Relaxed);
                warn!(
                    target: LOG_TARGET,
                    "实时轮询失败（连续第 {} 次），{} 秒后再试；先处理本地待发队列: {}",
                    failures,
                    wait,
                    e
                );
                Vec::new()
            }
        }
    };

    if cfg.fold_same_event && !stamped.is_empty() {
        let feed: Vec<Item> = stamped.iter().map(|s| s.item.clone()).collect();
        for target in statuses.keys() {
            state::backfill_text(target.state_id(), &feed).await;
        }
    }

    let max_items = cfg.realtime_max_items.clamp(1, 30);
    let max_per_hour = cfg.realtime_max_per_hour.max(1);
    let mut pushed_any = false;

    for target in &targets {
        let Some(status) = statuses.get(target).copied() else {
            continue;
        };

        let floor = floors.get(target).copied().unwrap_or(0);
        let since = status.since.max(floor);
        let candidates: Vec<(String, Item, i64)> = stamped
            .iter()
            .filter(|stamped| {
                stamped.ts > since
                    && pusher::item_matches_target(&cfg, target, &stamped.item)
            })
            .map(|stamped| (stamped.key.clone(), stamped.item.clone(), stamped.ts))
            .collect();
        if !candidates.is_empty() {
            let added = state::enqueue_realtime(
                target.state_id(),
                candidates,
                cfg.dedupe_days,
                cfg.fold_same_event,
            )
            .await;
            if added.added + added.folded > 0 {
                info!(
                    target: LOG_TARGET,
                    "实时推送：{} 新增 {} 个待发事件，另有 {} 条是同一件事的别家报道，已并入。",
                    target, added.added, added.folded
                );
            }
        }

        if status.pushes_last_hour >= max_per_hour {
            info!(
                target: LOG_TARGET,
                "{} 本小时已实时推送 {} 次，达到上限，剩余条目留给下一小时或定时档。",
                target, status.pushes_last_hour
            );
            continue;
        }

        if let Some(wait) = delivery_backoff_remaining(target) {
            debug!(
                target: LOG_TARGET,
                "{} 上一轮投递失败，退避中，剩余 {} 秒。", target, wait
            );
            continue;
        }

        // 一次只取一批；发送成功才出队，失败则留到下一轮重试。
        let picked = state::realtime_pending(
            target.state_id(),
            max_items,
            cfg.realtime_max_age_minutes,
            floor,
        )
        .await;
        if picked.is_empty() {
            continue;
        }

        // 目标间隔：和定时档一样错开，不让多个会话在同一秒收到同一张图
        if pushed_any {
            pusher::pace(&cfg).await;
        }
        pushed_any = true;

        let clock = Utc::now()
            .with_timezone(&crate::clock::beijing())
            .format("%H:%M")
            .to_string();
        let sent = pusher::deliver_items(
            &ctx,
            writer.clone(),
            target,
            &cfg,
            pusher::Headline {
                text: &format!("AI 资讯快报 · {clock}"),
                card_title: "AI 资讯快报",
                card_subtitle: &format!("实时推送 · {clock}"),
            },
            &picked,
        )
        .await;

        if sent {
            info!(
                target: LOG_TARGET,
                "实时推送：{} 收到 {} 个事件（{} 条报道）。",
                target,
                picked.len(),
                picked.iter().map(|c| c.also.len() + 1).sum::<usize>()
            );
            state::mark_realtime_sent(target.state_id(), picked).await;
            note_delivery_success(target);
        } else {
            let wait = note_delivery_failure(target);
            warn!(
                target: LOG_TARGET,
                "实时推送：{} 投递失败，{} 分钟内不再重试；{} 个待发事件留在队列里。",
                target,
                wait / 60,
                picked.len()
            );
        }
    }
}

/// 投递失败的退避表：第 n 次连续失败等 2^n 分钟，封顶 16 分钟。
///
/// 断网期间投递必然一直失败，而每次重试都要重新截一张卡片图（Chromium）再白发四次
/// Satori 调用。没有退避时这些代价按节拍重复付出，日志也被刷得看不见别的东西。
const DELIVERY_BACKOFF_STEPS_SECONDS: [u64; 4] = [120, 240, 480, 960];

struct DeliveryBackoff {
    consecutive_failures: u32,
    retry_after: i64,
}

fn delivery_backoff() -> &'static Mutex<HashMap<String, DeliveryBackoff>> {
    static STATE: OnceLock<Mutex<HashMap<String, DeliveryBackoff>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 还需等待的秒数；不在退避中返回 `None`
fn delivery_backoff_remaining(target: &PushTarget) -> Option<i64> {
    let guard = delivery_backoff().lock().ok()?;
    let entry = guard.get(&target.state_id())?;
    let remaining = entry.retry_after - Utc::now().timestamp();
    (remaining > 0).then_some(remaining)
}

/// 记一次投递失败，返回本次要等待的秒数
fn note_delivery_failure(target: &PushTarget) -> u64 {
    let Ok(mut guard) = delivery_backoff().lock() else {
        return 0;
    };
    let entry = guard
        .entry(target.state_id())
        .or_insert(DeliveryBackoff { consecutive_failures: 0, retry_after: 0 });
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

/// 一条待推资讯：带上算好的收录时间与去重键，免得在循环里反复解析
struct Stamped {
    ts: i64,
    key: String,
    item: Item,
}

/// 最近一次静默结束的时刻（Unix 秒）。
///
/// 静默结束后的第一轮用它当下限：夜里没推的资讯在这里直接过期，不再攒到早上
/// 一次性倒出来。没设静默（起止相同或读不懂）时返回 `None`。
pub(super) fn quiet_end_floor(now: DateTime<FixedOffset>, start: &str, end: &str) -> Option<i64> {
    let (start, end) = (crate::clock::parse_clock(start)?, crate::clock::parse_clock(end)?);
    if start == end {
        return None;
    }
    let mut day = now.date_naive();
    if now.time() < end {
        day = day.pred_opt()?;
    }
    now.timezone()
        .from_local_datetime(&day.and_time(end))
        .single()
        .map(|at| at.timestamp())
}

/// 当前是否处于静默时段。
///
/// 起止相同视为「不设静默」；`23:30`—`07:30` 这种跨午夜的区间按跨天处理。
pub(super) fn in_quiet_hours(now: NaiveTime, start: &str, end: &str) -> bool {
    let (Some(start), Some(end)) = (crate::clock::parse_clock(start), crate::clock::parse_clock(end)) else {
        return false;
    };
    if start == end {
        return false;
    }
    if start < end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}
