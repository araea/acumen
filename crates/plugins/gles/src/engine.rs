use crate::config::{Config, Shift, Subscription};
use crate::paper::*;
use crate::site::Event;
use crate::state::*;
use crate::util::*;
use crate::wechat::{Route, Sent};
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static DRAINING: AtomicBool = AtomicBool::new(false);
static TICK_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static LAST_TICK_FAILURE: tokio::sync::Mutex<Option<(String, i64)>> =
    tokio::sync::Mutex::const_new(None);

pub struct TickReport {
    pub events: usize,
    pub handoffs: usize,
    pub targets: usize,
    pub errors: Vec<String>,
    pub not_modified: bool,
}

impl TickReport {
    pub fn to_value(&self) -> Value {
        json!({
            "ok": self.errors.is_empty(),
            "events": self.events,
            "handoffs": self.handoffs,
            "sent_events": self.events,
            "sent_handoffs": self.handoffs,
            "targets": self.targets,
            "errors": self.errors,
            "not_modified": self.not_modified,
        })
    }
}

async fn remember_error(ctx: &PluginContext, message: &str) {
    ctx.log("warn", message);
    eprintln!("[gles] warn: {message}");
}

/// 轮询级失败按「相同原因 5 分钟内只记一次」写入插件日志，避免 10 秒一条刷屏，
/// 同时保证令牌失效、站点不可达这类「插件看起来还活着但完全没有效果」的问题
/// 一定能在日志与面板里看见。
pub async fn note_tick_failure(ctx: &PluginContext, message: &str) {
    let t = now();
    let mut last = LAST_TICK_FAILURE.lock().await;
    if let Some((previous, at)) = last.as_ref()
        && previous == message
        && t.saturating_sub(*at) < 300
    {
        return;
    }
    *last = Some((message.to_string(), t));
    drop(last);
    remember_error(ctx, message).await;
}

async fn note_tick_recovered(ctx: &PluginContext) {
    let previous = LAST_TICK_FAILURE.lock().await.take();
    if let Some((message, at)) = previous {
        let text = format!(
            "站点轮询已恢复（此前失败：{message}；持续 {} 秒）",
            t_after(at, now())
        );
        ctx.log("info", &text);
        eprintln!("[gles] info: {text}");
    }
}

fn t_after(from: i64, to: i64) -> i64 {
    to.saturating_sub(from).max(0)
}

pub async fn poll_inbox(ctx: &PluginContext, cfg: &Config, force: bool) -> Result<Value, String> {
    let report = tick(ctx, cfg, force).await?;
    Ok(report.to_value())
}

pub async fn tick(ctx: &PluginContext, c: &Config, force: bool) -> Result<TickReport, String> {
    let _guard = TICK_LOCK.lock().await;
    let result = tick_locked(ctx, c, force).await;
    match &result {
        Ok(_) => note_tick_recovered(ctx).await,
        Err(error) => note_tick_failure(ctx, error).await,
    }
    result
}

async fn tick_locked(ctx: &PluginContext, c: &Config, force: bool) -> Result<TickReport, String> {
    if !c.enabled {
        return Ok(TickReport {
            events: 0,
            handoffs: 0,
            targets: 0,
            errors: Vec::new(),
            not_modified: false,
        });
    }
    let data_dir = ctx.data_dir();
    let all_routes = c.all_routes();
    ensure_state(&data_dir, c, &all_routes)
        .await
        .map_err(|e| e.to_string())?;
    for route in all_routes
        .iter()
        .filter(|route| !route.enabled || !route.print_pack)
    {
        let key = route.key();
        if let Ok(()) = update_if(&data_dir, &key, |s| {
            let changed = s.pending_pack.clear();
            ((), changed)
        })
        .await
        {}
    }
    let routes: Vec<Subscription> = all_routes
        .into_iter()
        .filter(|route| route.enabled)
        .collect();
    if routes.is_empty() {
        return Ok(TickReport {
            events: 0,
            handoffs: 0,
            targets: 0,
            errors: Vec::new(),
            not_modified: false,
        });
    }
    let report = tick_inner(ctx, c, &routes, force)
        .await
        .map_err(|e| e.to_string())?;
    if (c.pdf_attachments || c.print_pack)
        && crate::pack::has_due_work(c, &routes).await
        && Config::from_value(&ctx.config()) == *c
    {
        kick_drain(ctx).await;
    }
    Ok(report)
}

pub async fn kick_drain(ctx: &PluginContext) {
    let opts = json!({"op_key": "drain", "deadline_ms": 900_000, "max_attempts": 1});
    if let Err(error) = ctx.submit_job("drain", json!({}), opts).await {
        eprintln!("[gles] warn: 提交纸单补发任务失败：{error}");
    }
}

fn route_pack_enabled(c: &Config, route: &Subscription) -> bool {
    c.print_pack && route.print_pack
}

async fn tick_inner(
    ctx: &PluginContext,
    c: &Config,
    routes: &[Subscription],
    force_requested: bool,
) -> anyhow::Result<TickReport> {
    let data_dir = ctx.data_dir();
    maybe_cleanup(c).await;
    let keys: Vec<String> = routes.iter().map(Subscription::key).collect();
    let mut force = force_requested;
    for key in &keys {
        force |= peek(key, |s| s.retry).await.unwrap_or(false);
    }
    let inbox = crate::site::read_inbox(ctx, c, routes, force).await?;
    if Config::from_value(&ctx.config()) != *c {
        return Ok(TickReport {
            events: 0,
            handoffs: 0,
            targets: routes.len(),
            errors: Vec::new(),
            not_modified: inbox.not_modified,
        });
    }
    if force && !inbox.not_modified {
        for key in &keys {
            if let Ok(()) = update_if(&data_dir, key, |s| ((), std::mem::take(&mut s.retry))).await
            {
            }
        }
    }
    let t_start = now();
    let mut fresh: Vec<String> = Vec::new();
    let mut notified: HashSet<String> = HashSet::new();
    let mut awaiting: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut image_cache: Option<BatchImage> = None;
    let mut handoff_cache: Option<crate::report::Prepared> = None;
    let mut period_cache: Option<crate::report::Prepared> = None;
    let mut events_sent = 0usize;
    let mut handoffs_sent = 0usize;

    for (route, key) in routes.iter().zip(&keys) {
        // —— 交班摘要 ——
        if c.shift_report_enabled
            && route.shift_report
            && let Some(h) = &inbox.handoff
            && h.has_orders != Some(false)
            && route.shift.active(h.boundary.saturating_sub(1))
            && h.boundary > peek(key, |s| s.since).await?
            && peek(key, |s| s.handoff).await? != h.boundary
            && (0..1800).contains(&(t_start - h.boundary))
        {
            let gap = c.report_gap_minutes.max(0) * 60;
            let last = peek(key, |s| s.last_report_at).await?;
            if last > 0 && t_start - last < gap {
                update_if(&data_dir, key, |s| {
                    let changed = !s.retry;
                    s.retry = true;
                    ((), changed)
                })
                .await?;
            } else {
                let (view, previous) = h.request();
                let fallback = (h.has_orders == Some(true)).then_some(h.text.as_str());
                let op_seed = format!("shift:{}:{}", h.boundary, route.target);
                let outcome = crate::report::deliver(
                    ctx,
                    c,
                    route,
                    view,
                    previous,
                    fallback,
                    &mut handoff_cache,
                    &op_seed,
                )
                .await;
                match &outcome {
                    crate::report::Outcome::Empty => {
                        update(&data_dir, key, |s| s.handoff = h.boundary).await?;
                    }
                    crate::report::Outcome::Accepted | crate::report::Outcome::Uncertain(_) => {
                        update(&data_dir, key, |s| {
                            s.handoff = h.boundary;
                            s.last_report_at = t_start;
                        })
                        .await?;
                        handoffs_sent += 1;
                        if let crate::report::Outcome::Uncertain(message) = &outcome {
                            errors.push(message.clone());
                        }
                    }
                    crate::report::Outcome::Retry(message) => {
                        update(&data_dir, key, |s| s.retry = true).await?;
                        errors.push(message.clone());
                    }
                }
            }
        }
        // —— 周期报告 ——
        if c.period_report_enabled && route.period_report && route.shift == Shift::All {
            let gap = c.report_gap_minutes.max(0) * 60;
            for (slot_key, _) in crate::report::due_period_slots(&c.period_times, t_start) {
                let mark = peek(key, |s| s.reports.get(&slot_key).cloned()).await?;
                if mark
                    .as_ref()
                    .is_some_and(|mark| mark.completed_at() > 0 || mark.next > t_start)
                {
                    continue;
                }
                let last = peek(key, |s| s.last_report_at).await?;
                if last > 0 && t_start - last < gap {
                    continue;
                }
                let op_seed = format!("{slot_key}:{}", route.target);
                let outcome = crate::report::deliver(
                    ctx,
                    c,
                    route,
                    "周期",
                    true,
                    None,
                    &mut period_cache,
                    &op_seed,
                )
                .await;
                match &outcome {
                    crate::report::Outcome::Empty
                    | crate::report::Outcome::Accepted
                    | crate::report::Outcome::Uncertain(_) => {
                        let skipped = outcome == crate::report::Outcome::Empty;
                        update(&data_dir, key, |s| {
                            s.finish_period(slot_key.clone(), t_start, skipped)
                        })
                        .await?;
                        if !skipped {
                            handoffs_sent += 1;
                        }
                        if let crate::report::Outcome::Uncertain(message) = &outcome {
                            errors.push(message.clone());
                        }
                    }
                    crate::report::Outcome::Retry(message) => {
                        update(&data_dir, key, |s| {
                            let tries = mark.as_ref().map_or(0, |mark| mark.tries) + 1;
                            s.reports.insert(
                                slot_key.clone(),
                                ReportMark {
                                    next: t_start + 60,
                                    tries,
                                    ..Default::default()
                                },
                            );
                        })
                        .await?;
                        errors.push(message.clone());
                    }
                }
                break;
            }
        }
        let t = now();
        if !c.reminders_enabled || !route.reminders || !route.shift.active(t) || inbox.not_modified
        {
            continue;
        }
        if c.pdf_attachments && !peek(key, |s| s.seeded).await? {
            update(&data_dir, key, |s| s.seeded = true).await?;
        }
        let has_new_pending = !inbox.pending.is_empty()
            && peek(key, |s| {
                inbox.pending.iter().any(|p| {
                    p.created >= s.since
                        && route.shift.accepts(p.created, t)
                        && !s.waiting.contains_key(&p.key)
                        && route.matches(&p.kind, &p.meta)
                })
            })
            .await?;
        if has_new_pending {
            let labels = update(&data_dir, key, |s| {
                let mut labels = Vec::new();
                for p in &inbox.pending {
                    if p.created < s.since
                        || !route.shift.accepts(p.created, t)
                        || !route.matches(&p.kind, &p.meta)
                    {
                        continue;
                    }
                    s.waiting.entry(p.key.clone()).or_insert_with(|| {
                        labels.push(p.label.clone());
                        t
                    });
                }
                labels
            })
            .await?;
            awaiting.extend(labels);
        }
        let (parts, batch, oldest, events) = update_if(&data_dir, key, |s| {
            let seen_before = s.seen.len();
            let waiting_before = s.waiting.len();
            let mut observed = false;
            for e in &inbox.events {
                observed |=
                    remember_meta(&mut s.observed_suppliers, &mut s.observed_parts, &e.meta);
            }
            for p in &inbox.pending {
                observed |=
                    remember_meta(&mut s.observed_suppliers, &mut s.observed_parts, &p.meta);
            }
            s.seen.retain(|_, seen| seen.created >= t - 86400);
            s.waiting.retain(|_, at| *at >= t - 86400);
            let mut parts = Vec::new();
            let mut before = Vec::new();
            let mut events = Vec::new();
            let mut oldest = t;
            let mut touched = false;
            for e in &inbox.events {
                if e.created < s.since.max(t - 86400)
                    || !e.ready
                    || !route.shift.accepts(e.created, t)
                {
                    continue;
                }
                if !route.matches(&e.kind, &e.meta) {
                    continue;
                }
                if e.sequences.iter().all(|seq| seq.trim().is_empty()) {
                    continue;
                }
                let prev = s.seen.get(&e.key).cloned();
                if prev.as_ref().is_some_and(|seen| seen.rev != e.rev) {
                    s.seen.insert(
                        e.key.clone(),
                        Seen {
                            created: e.created,
                            digest: e.digest.clone(),
                            rev: e.rev,
                        },
                    );
                    touched = true;
                    continue;
                }
                // 配送单是「这张单到了」的一次提醒：同一张单的正文/状态后续
                // 补全不再重推，避免过几分钟又收到一遍相同的看板件配送单。
                if e.kind.eq_ignore_ascii_case("delivery") && prev.is_some() {
                    continue;
                }
                if !should_push(prev.as_ref(), &e.digest, e.rev) {
                    continue;
                }
                if prev.is_none() {
                    oldest = oldest.min(e.created);
                }
                parts.extend(e.sequences.iter().cloned());
                before.push((e.key.clone(), prev, e.created));
                events.push(e.clone());
                s.seen.insert(
                    e.key.clone(),
                    Seen {
                        created: e.created,
                        digest: e.digest.clone(),
                        rev: e.rev,
                    },
                );
                if c.pdf_attachments {
                    s.want.insert(e.key.clone(), e.created);
                }
                if before.len() >= 8 {
                    s.retry = true;
                    break;
                }
            }
            let changed = !parts.is_empty()
                || touched
                || observed
                || s.seen.len() != seen_before
                || s.waiting.len() != waiting_before;
            ((parts, before, oldest, events), changed)
        })
        .await?;
        if c.pdf_attachments {
            update_if(&data_dir, key, |s| ((), watch_pdfs(s, &inbox.events, t))).await?;
        }
        if parts.is_empty() {
            continue;
        }
        let sender = match Route::resolve(ctx, &route.target).await {
            Ok(sender) => sender,
            Err(error) => {
                update(&data_dir, key, |s| {
                    s.retry = true;
                    for (k, prev, _) in &batch {
                        if let Some(seen) = prev {
                            s.seen.insert(k.clone(), seen.clone());
                        } else {
                            s.seen.remove(k);
                            s.want.remove(k);
                        }
                    }
                })
                .await?;
                errors.push(format!("{} {error}", route.label()));
                continue;
            }
        };
        let outcome =
            send_order_batch(ctx, c, route, &sender, &events, &parts, &mut image_cache).await;
        match outcome {
            Sent::Accepted => {
                events_sent += events.len();
                if batch.iter().any(|(_, p, _)| p.is_none()) {
                    update(&data_dir, key, |s| {
                        s.sent_at = Some(now());
                        s.latency = Some((now() - oldest).max(0));
                    })
                    .await?;
                    if c.phone_notifications {
                        for event in &events {
                            if notified.insert(event.key.clone()) {
                                fresh.extend(event.sequences.iter().cloned());
                            }
                        }
                    }
                }
            }
            Sent::Uncertain => {
                events_sent += events.len();
                errors.push(format!("{} 本批回执不明确，不再重发", route.label()));
            }
            Sent::Retry => {
                update(&data_dir, key, |s| {
                    s.retry = true;
                    for (k, prev, _) in &batch {
                        if let Some(seen) = prev {
                            s.seen.insert(k.clone(), seen.clone());
                        } else {
                            s.seen.remove(k);
                            s.want.remove(k);
                        }
                    }
                })
                .await?;
                errors.push(format!("{} 微信未接受消息，稍后重试", route.label()));
            }
        }
        if c.pdf_attachments
            && route_pack_enabled(c, route)
            && matches!(outcome, Sent::Accepted | Sent::Uncertain)
        {
            update_if(&data_dir, key, |s| {
                let changed = s.pending_pack.schedule(t, c.print_pack_delay);
                ((), changed)
            })
            .await?;
        }
    }

    if c.phone_notifications && !fresh.is_empty() {
        let text = new_order_summary(&fresh);
        if let Err(error) = ctx
            .notify("acumen-gles-orders", "知微 · 有单子了", &text)
            .await
        {
            eprintln!("[gles] warn: 新单手机通知失败：{error}");
        }
    }
    if c.phone_notifications && !awaiting.is_empty() {
        let unique: Vec<String> = awaiting
            .into_iter()
            .filter(|label| !label.trim().is_empty())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let text = awaiting_summary(&unique);
        if !text.is_empty()
            && let Err(error) = ctx
                .notify("acumen-gles-orders", "知微 · 有单子了", &text)
                .await
        {
            eprintln!("[gles] warn: 新单手机通知失败：{error}");
        }
    }
    if !errors.is_empty() {
        let message = errors.join("；");
        remember_error(ctx, &message).await;
    }
    Ok(TickReport {
        events: events_sent,
        handoffs: handoffs_sent,
        targets: routes.len(),
        errors,
        not_modified: inbox.not_modified,
    })
}

struct BatchImage {
    events: Vec<(String, String)>,
    theme: crate::card::Theme,
    bytes: Vec<u8>,
}

fn order_view(e: &Event) -> crate::card::OrderView {
    let supplier = if e.meta.suppliers.is_empty() {
        e.meta.supplier.clone()
    } else {
        e.meta.suppliers.join("、")
    };
    crate::card::OrderView {
        kind: e.kind.clone(),
        seq: e.meta.seq,
        supplier,
        part: e.meta.part.clone(),
        board: e.meta.board.clone(),
        outbound: e.meta.outbound.clone(),
        direction: e.meta.direction.clone(),
        vin_start: e.meta.vin_start.clone(),
        vin_end: e.meta.vin_end.clone(),
        vin_missing: e.meta.vin_missing,
        vin_segments: e.meta.vin_segments.clone(),
        created: e.created,
        sequences: e.sequences.clone(),
        pdf_count: e.pdfs.len(),
        guides: Vec::new(),
    }
}

pub fn push_op_id(target: &str, events: &[Event]) -> String {
    let mut seed = target.to_string();
    for event in events {
        seed.push('|');
        seed.push_str(&event.key);
        seed.push('|');
        seed.push_str(&event.digest);
    }
    format!("gles:new:{}", md5_hex(seed.as_bytes()))
}

async fn send_order_batch(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    sender: &Route,
    events: &[Event],
    parts: &[String],
    cache: &mut Option<BatchImage>,
) -> Sent {
    let format = route.format_for(&c.push_format);
    let base_op = push_op_id(&route.target, events);
    let mut image_result: Option<Sent> = None;
    if format.image() && !events.is_empty() {
        let theme = crate::card::resolve_theme(if route.theme.is_empty() {
            &c.summary_theme
        } else {
            &route.theme
        });
        let keys: Vec<(String, String)> = events
            .iter()
            .map(|e| (e.key.clone(), e.digest.clone()))
            .collect();
        let capture = async {
            if let Some(image) = cache.as_ref()
                && image.theme == theme
                && image.events == keys
            {
                return Ok(image.bytes.clone());
            }
            // 架位速查是彩色图里的只读参考；站点暂时取不到时照常发新单卡。
            let mut ids: Vec<String> = Vec::new();
            for event in events {
                if event.kind.eq_ignore_ascii_case("delivery") {
                    continue;
                }
                for pdf in &event.pdfs {
                    if !pdf.id.is_empty() && !ids.contains(&pdf.id) {
                        ids.push(pdf.id.clone());
                    }
                }
            }
            let mut guide_map: std::collections::HashMap<String, crate::card::GuideEntry> =
                std::collections::HashMap::new();
            if !ids.is_empty() {
                let path = format!("api/sort-guide/{}", ids.join(","));
                match tokio::time::timeout(
                    Duration::from_secs(10),
                    crate::site::read_json(ctx, c, &path, &[("format", "json".to_string())]),
                )
                .await
                {
                    Ok(Ok(value)) => match serde_json::from_value::<crate::card::GuideBatch>(value)
                    {
                        Ok(batch) => {
                            for entry in batch.entries {
                                if !entry.id.is_empty() {
                                    guide_map.insert(entry.id.clone(), entry);
                                }
                            }
                        }
                        Err(error) => eprintln!("[gles] warn: 架位速查格式不可用：{error}"),
                    },
                    Ok(Err(error)) => eprintln!("[gles] warn: 架位速查暂时不可用：{error}"),
                    Err(_) => eprintln!("[gles] warn: 架位速查超时"),
                }
            }
            let orders: Vec<_> = events
                .iter()
                .map(|event| {
                    let mut view = order_view(event);
                    for pdf in &event.pdfs {
                        if let Some(entry) = guide_map.get(&pdf.id)
                            && !view.guides.iter().any(|seen| seen.group == entry.group)
                        {
                            view.guides.push(entry.clone());
                        }
                    }
                    view
                })
                .collect();
            let page = crate::card::new_orders_html(&orders, theme);
            let bytes = crate::card::capture(ctx, &page, c.summary_scale).await?;
            *cache = Some(BatchImage {
                events: keys,
                theme,
                bytes: bytes.clone(),
            });
            Ok::<_, anyhow::Error>(bytes)
        };
        let stamp = events
            .first()
            .and_then(|e| chrono::DateTime::from_timestamp(e.created, 0))
            .map(|at| at.with_timezone(&beijing()).format("%m%d-%H%M").to_string())
            .unwrap_or_else(|| beijing_now().format("%m%d-%H%M").to_string());
        match tokio::time::timeout(Duration::from_secs(35), capture).await {
            Ok(Ok(image)) => {
                if !route.shift.active(now()) {
                    return Sent::Retry;
                }
                let sent = sender
                    .send_image(
                        &image,
                        &format!("新单-{stamp}.jpg"),
                        &format!("{base_op}:img"),
                    )
                    .await;
                match sent {
                    Sent::Accepted => {
                        if !format.text() {
                            return Sent::Accepted;
                        }
                        image_result = Some(Sent::Accepted);
                    }
                    Sent::Uncertain => return Sent::Uncertain,
                    Sent::Retry => {
                        eprintln!("[gles] warn: {} 新单图未被接受，改发文字", route.label());
                        image_result = Some(Sent::Retry);
                    }
                }
            }
            Ok(Err(error)) => eprintln!(
                "[gles] warn: {} 新单出图失败，改发文字：{error}",
                route.label()
            ),
            Err(_) => eprintln!("[gles] warn: {} 新单出图超时，改发文字", route.label()),
        }
    }
    let image_accepted = image_result == Some(Sent::Accepted);
    if !route.shift.active(now()) {
        return if image_accepted {
            Sent::Accepted
        } else {
            Sent::Retry
        };
    }
    let mut messages = Vec::new();
    for chunk in sequence_chunks(parts, 2800) {
        if chunk.len() > 2800 {
            messages.extend(readable_chunks(&chunk, 2800));
        } else {
            messages.push(chunk);
        }
    }
    match sender.send(&messages, &format!("{base_op}:txt")).await {
        Sent::Accepted => Sent::Accepted,
        Sent::Uncertain if image_accepted => {
            eprintln!(
                "[gles] warn: {} 新单文字回执不明确，但图片已送达",
                route.label()
            );
            Sent::Accepted
        }
        Sent::Retry if image_accepted => {
            eprintln!(
                "[gles] warn: {} 新单文字未被接受，但图片已送达",
                route.label()
            );
            Sent::Accepted
        }
        other => other,
    }
}

/// 纸单补发任务：多轮处理直到没有到期工作或取消。
pub async fn run_drain_job(ctx: &PluginContext) -> Value {
    if DRAINING.swap(true, Ordering::SeqCst) {
        return json!({"ok": true, "processed": 0, "skipped": true});
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            DRAINING.store(false, Ordering::SeqCst);
        }
    }
    let _reset = Reset;
    let cfg = Config::from_value(&ctx.config());
    let routes: Vec<Subscription> = cfg.all_routes().into_iter().filter(|r| r.enabled).collect();
    let data_dir = ctx.data_dir();
    if let Err(error) = ensure_state(&data_dir, &cfg, &cfg.all_routes()).await {
        eprintln!("[gles] warn: 纸单补发状态初始化失败：{error}");
        return json!({"ok": false, "error": error.to_string()});
    }
    let mut total = 0usize;
    for _ in 0..6 {
        if ctx.is_cancelled() {
            break;
        }
        match crate::pack::drain_all(ctx, &cfg, &routes).await {
            Ok(done) => {
                total += done;
                if done == 0 || !crate::pack::has_due_work(&cfg, &routes).await {
                    break;
                }
            }
            Err(error) => {
                eprintln!("[gles] warn: 纸单补发任务中断：{error}");
                break;
            }
        }
    }
    json!({"ok": true, "processed": total})
}
