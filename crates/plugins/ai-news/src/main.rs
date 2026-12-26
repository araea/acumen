mod aihot;
mod card;
mod cfg;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{
    EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext, Target,
};
use aihot::*;
use chrono::{Datelike, Timelike};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use cfg::*;

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_op_id(prefix: &str) -> String {
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = RUN_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("ai:{prefix}:{ns:x}:{seq:x}")
}

fn fnv_u64(input: &str) -> u64 {
    let mut h: u64 = 1469598103934665603;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

fn target_slot(key: &str) -> String {
    format!("{:x}", fnv_u64(key) & 0xffffffff)
}

fn batch_op_id(prefix: &str, target: &Target, items: &[Item]) -> String {
    let mut seed = format!("{prefix}|{}", target.key());
    for item in items {
        seed.push('|');
        seed.push_str(&seen_key(item, true));
    }
    format!("ai:{prefix}:{:016x}", fnv_u64(&seed))
}

fn is_target_error(error: &ProtoError) -> bool {
    matches!(
        error.code.as_str(),
        "not_connected"
            | "ambiguous_target"
            | "target_platform_required"
            | "permission_denied"
            | "cross_channel_denied"
            | "cross_scope_denied"
            | "scope_denied"
            | "bad_params"
            | "bad_token"
            | "stale_token"
            | "platform_mismatch"
    )
}

fn target_base_key(target: &Target) -> String {
    format!("{}:{}:{}", target.platform, target.kind, target.channel_id)
}

fn target_disabled(disabled: &[String], target: &Target) -> bool {
    let key = target.key();
    let base = target_base_key(target);
    let legacy = target.legacy_key();
    disabled
        .iter()
        .any(|t| t == &key || t == &base || t == &legacy)
}

async fn load_disabled(ctx: &PluginContext) -> Vec<String> {
    ctx.kv_get("disabled_targets")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

async fn load_prefs(ctx: &PluginContext) -> Map<String, Value> {
    ctx.kv_get("prefs")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

fn lookup_target_entry<'a>(map: &'a Map<String, Value>, target: &Target) -> Option<&'a Value> {
    map.get(&target_base_key(target))
        .or_else(|| map.get(&target.key()))
        .or_else(|| map.get(&target.legacy_key()))
        .or_else(|| map.get(&format!("{}:{}", target.kind, target.channel_id)))
        .or_else(|| map.get(&target.channel_id))
}

fn merged_pref(cfg: &Value, kv_prefs: &Map<String, Value>, target: &Target) -> Value {
    let mut out = Map::new();
    if let Some(gp) = cfg.get("group_preferences").and_then(Value::as_object) {
        if let Some(Value::Object(obj)) = lookup_target_entry(gp, target) {
            for (k, v) in obj {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(Value::Object(obj)) = lookup_target_entry(kv_prefs, target) {
        for (k, v) in obj {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn eff_mode(pref: &Value, cfg: &Value) -> String {
    if let Some(m) = pref
        .get("mode")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        return match m.trim().to_ascii_lowercase().as_str() {
            "all" | "全部" => "all".into(),
            _ => "selected".into(),
        };
    }
    mode_str(cfg)
}

fn eff_category(pref: &Value, cfg: &Value) -> String {
    let raw = pref
        .get("category")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| cfg_str(cfg, "category", ""));
    normalize_category(&raw)
}

fn eff_quiet(pref: &Value, cfg: &Value) -> (String, String) {
    let qs = pref
        .get("quiet_start")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| quiet_start(cfg));
    let qe = pref
        .get("quiet_end")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| quiet_end(cfg));
    (qs, qe)
}

fn list_matches_target(list: &[String], target: &Target) -> bool {
    list.iter().any(|entry| {
        let e = entry.trim();
        e == target.key()
            || e == target.legacy_key()
            || e == target.channel_id
            || strip_peer(e) == target.channel_id
    })
}

fn effective_targets(cfg: &Value) -> Vec<Target> {
    let plat = default_platform(cfg);
    let mut out: Vec<Target> = Vec::new();
    if let Some(list) = cfg.get("targets").and_then(Value::as_array) {
        for v in list {
            if let Ok(t) = parse_smart_value(v, &plat, "group") {
                out.push(t);
            }
        }
    }
    for g in cfg_list(cfg, "groups") {
        if let Ok(t) = parse_smart_target(&g, &plat, "group") {
            out.push(t);
        }
    }
    for u in cfg_list(cfg, "private_users") {
        if let Ok(t) = parse_smart_target(&u, &plat, "private") {
            out.push(t);
        }
    }
    out.sort_by(|a, b| a.key().cmp(&b.key()));
    out.dedup_by(|a, b| a.key() == b.key());
    out
}

fn event_current_target(cfg: &Value, event: &EventEnvelope) -> Target {
    let mut plat = if event.platform.trim().is_empty() {
        default_platform(cfg)
    } else {
        event.platform.trim().to_ascii_lowercase()
    };
    let group = event
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let channel_raw = if !event.channel_id.trim().is_empty() {
        event.channel_id.trim()
    } else {
        event.user_id.trim()
    };
    let is_group = group.is_some() || channel_raw.ends_with("@chatroom");
    let bare = if let Some(g) = group {
        strip_peer(g)
    } else {
        strip_peer(channel_raw)
    };
    if is_wechat_id(&bare) {
        plat = "wechat".into();
    }
    let kind = if is_group { "group" } else { "private" };
    let mut t = Target::private(&plat, &bare).unwrap_or_else(|_| Target {
        platform: plat.clone(),
        kind: kind.into(),
        channel_id: bare.clone(),
        login_id: String::new(),
    });
    if is_group {
        t.kind = "group".into();
    }
    if !event.login_id.trim().is_empty() {
        t = t.with_login(event.login_id.trim());
    }
    t
}

fn seen_key(item: &Item, aihot_mode: bool) -> String {
    if aihot_mode {
        return item_key(item);
    }
    if !item.link.is_empty() {
        return item.link.clone();
    }
    format!("title:{}", item.title)
}

fn seen_prefix(target: &Target) -> String {
    format!("t{}:", target_slot(&target_base_key(target)))
}

fn seen_has(seen: &Map<String, Value>, prefix: &str, k: &str) -> bool {
    seen.contains_key(&format!("{prefix}{k}"))
}

fn seen_put(seen: &mut Map<String, Value>, prefix: &str, k: &str, at: i64) {
    seen.insert(format!("{prefix}{k}"), json!(at));
}

async fn load_seen(ctx: &PluginContext, dedupe_days: i64) -> Map<String, Value> {
    let mut seen = ctx
        .kv_get("seen")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let cutoff = now_secs() - dedupe_days.clamp(1, 90) * 86400;
    seen.retain(|k, v| k.starts_with("t") && v.as_i64().unwrap_or(0) >= cutoff);
    seen
}

async fn store_seen(ctx: &PluginContext, seen: &mut Map<String, Value>) {
    if seen.len() > 3000 {
        let mut keyed: Vec<(i64, String)> = seen
            .iter()
            .map(|(k, v)| (v.as_i64().unwrap_or(0), k.clone()))
            .collect();
        keyed.sort_by_key(|(ts, _)| *ts);
        let drop_n = seen.len() - 3000;
        for (_, k) in keyed.into_iter().take(drop_n) {
            seen.remove(&k);
        }
    }
    let _ = ctx
        .kv_set("seen", Value::Object(std::mem::take(seen)))
        .await;
}

fn dedupe_days_val(cfg: &Value) -> i64 {
    cfg.get("dedupe_days").and_then(Value::as_i64).unwrap_or(14)
}

fn pace_interval_ms(cfg: &Value) -> u64 {
    let a = cfg_u64(cfg, "send_interval_seconds", 8);
    let b = cfg_u64(cfg, "send_interval_max_seconds", 35);
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let lo_ms = lo.saturating_mul(1000);
    let hi_ms = hi.saturating_mul(1000);
    if hi_ms <= lo_ms {
        return lo_ms;
    }
    let seed = format!(
        "{}-{}",
        cfg::now_secs(),
        RUN_SEQ.fetch_add(1, Ordering::Relaxed)
    );
    let span = hi_ms - lo_ms;
    lo_ms + fnv_u64(&seed) % (span + 1)
}

async fn pace_between_targets(cfg: &Value, idx: usize, total: usize, budget_ms: &mut u64) {
    if idx + 1 >= total || *budget_ms == 0 {
        return;
    }
    let ms = pace_interval_ms(cfg).min(*budget_ms);
    if ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        *budget_ms = budget_ms.saturating_sub(ms);
    }
}

// ===================== 定时任务登记 =====================

async fn ensure_schedules(ctx: &PluginContext, cfg: &Value) {
    let enabled = cfg_bool(cfg, "enabled", true);
    let aihot = aihot_enabled(cfg);
    let schedule_on = cfg_bool(cfg, "schedule_enabled", true);
    let feeds = cfg_list(cfg, "feeds");
    let targets = effective_targets(cfg);
    let current_keys: Vec<String> = targets.iter().map(Target::key).collect();
    let mut old_keys: Vec<String> = ctx
        .kv_get("scheduled_targets")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();

    let mut all_keys = current_keys.clone();
    for k in &old_keys {
        if !all_keys.contains(k) {
            all_keys.push(k.clone());
        }
    }
    let interval = cfg_u64(cfg, "interval_seconds", 3600).max(30);
    let poll = poll_seconds(cfg);

    for key in &all_keys {
        let in_current = current_keys.contains(key);
        let target = targets.iter().find(|t| &t.key() == key).cloned();
        let slot = target_slot(key);

        let want_digest = in_current && enabled && !feeds.is_empty();
        if want_digest {
            if let Some(t) = &target {
                let payload = json!({"phase": "digest", "target": key});
                if let Err(e) = ctx
                    .schedule_set_target(&format!("digest-{slot}"), interval, t, payload)
                    .await
                {
                    ctx.log(
                        "warn",
                        &format!(
                            "register RSS digest schedule failed for {}: {}",
                            t.masked(),
                            e.code
                        ),
                    );
                }
            }
        } else {
            let _ = ctx.schedule_cancel(&format!("digest-{slot}")).await;
        }

        let want_watch = in_current && enabled && aihot;
        if want_watch {
            if let Some(t) = &target {
                let payload = json!({"phase": "watch", "target": key});
                if let Err(e) = ctx
                    .schedule_set_target(&format!("watch-{slot}"), poll, t, payload)
                    .await
                {
                    ctx.log(
                        "warn",
                        &format!(
                            "register watch schedule failed for {}: {}",
                            t.masked(),
                            e.code
                        ),
                    );
                }
            }
        } else {
            let _ = ctx.schedule_cancel(&format!("watch-{slot}")).await;
        }

        let want_slots = in_current && enabled && schedule_on && aihot;
        if want_slots {
            if let Some(t) = &target {
                let payload = json!({"phase": "slots", "target": key});
                if let Err(e) = ctx
                    .schedule_set_target(&format!("slots-{slot}"), 60, t, payload)
                    .await
                {
                    ctx.log(
                        "warn",
                        &format!("register slots-cron failed for {}: {}", t.masked(), e.code),
                    );
                }
            }
        } else {
            let _ = ctx.schedule_cancel(&format!("slots-{slot}")).await;
        }
    }
    old_keys.clear();

    let want_resets =
        enabled && aihot && cfg_bool(cfg, "resets_enabled", true) && !targets.is_empty();
    if want_resets {
        let mins = cfg_u64(cfg, "reset_check_minutes", 10).clamp(5, 360);
        let disabled_now = load_disabled(ctx).await;
        let anchor = targets
            .iter()
            .find(|t| !target_disabled(&disabled_now, t))
            .unwrap_or(&targets[0]);
        if let Err(e) = ctx
            .schedule_set_target("resets-tick", mins * 60, anchor, json!({"phase": "resets"}))
            .await
        {
            ctx.log("warn", &format!("register resets-tick failed: {}", e.code));
        }
    } else {
        let _ = ctx.schedule_cancel("resets-tick").await;
    }

    let _ = ctx.kv_set("scheduled_targets", json!(current_keys)).await;
}

async fn migrate_custom_targets_job(ctx: &PluginContext) -> Result<Value, ProtoError> {
    let custom: Vec<String> = ctx
        .kv_get("custom_targets")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .collect();
    if custom.is_empty() {
        return Ok(json!({"ok": true, "migrated": 0}));
    }
    let cfg = ctx.config();
    let plat = default_platform(&cfg);
    let mut merged: Vec<Value> = cfg
        .get("targets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut keys: Vec<String> = merged
        .iter()
        .filter_map(|v| parse_smart_value(v, &plat, "group").ok().map(|t| t.key()))
        .collect();
    let before_len = keys.len();
    for raw in custom {
        if let Ok(t) = parse_smart_target(&raw, &plat, "group") {
            let k = t.key();
            if !keys.contains(&k) {
                keys.push(k.clone());
                merged.push(Value::String(k));
            }
        }
    }
    let added = keys.len().saturating_sub(before_len);
    let res = ctx
        .call_timeout(
            "self_config_update",
            json!({"config": {"targets": merged}}),
            30_000,
        )
        .await?;
    if res.get("ok").and_then(Value::as_bool).unwrap_or(true) {
        ctx.kv_del("custom_targets").await?;
        ctx.log(
            "info",
            &format!("migrated legacy custom_targets KV into config targets ({added} new)"),
        );
        let fresh = ctx.config();
        ensure_schedules(ctx, &fresh).await;
        Ok(json!({"ok": true, "migrated": added}))
    } else {
        Err(ProtoError::new(
            "config_failed",
            "custom_targets migration rejected by validation",
        ))
    }
}

// ===================== AIHOT 抓取与投递 =====================

async fn fetch_items(
    ctx: &PluginContext,
    cfg: &Value,
    mode: &str,
    window: &str,
    category: &str,
    query: &str,
    limit: u64,
    conditional: bool,
) -> Result<Option<Vec<Item>>, String> {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let limit = limit.clamp(1, 50);
    let cat = normalize_category(category);
    let mut path = format!(
        "/api/v1/items?mode={}&window={}&by=timeline&limit={}",
        uri_encode(mode),
        uri_encode(window),
        limit
    );
    if !cat.is_empty() {
        path.push_str(&format!("&category={}", uri_encode(&cat)));
    }
    if !query.is_empty() {
        path.push_str(&format!("&q={}", uri_encode(query)));
    }
    let cache = if conditional { Some("items") } else { None };
    match get_json(ctx, cfg, &base, &path, cache, conditional).await? {
        None => Ok(None),
        Some(value) => {
            let items = parse_items_value(&value);
            let items = if cfg_bool(cfg, "fold_same_event", true) {
                fold_items(items)
            } else {
                items
            };
            Ok(Some(items))
        }
    }
}

async fn deliver_items_payload(
    ctx: &PluginContext,
    cfg: &Value,
    kicker: &str,
    kicker_en: &str,
    title: &str,
    items: &[Item],
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
    src_label: &str,
) -> Result<usize, ProtoError> {
    if items.is_empty() {
        return Ok(0);
    }
    if card_enabled(cfg) {
        match card::send_items_card_pages(
            ctx, cfg, kicker, kicker_en, title, items, target, reply_to, op_id, src_label,
        )
        .await
        {
            Ok(out) if out.sent() => {
                ctx.log(
                    "info",
                    &format!("news card sent {} ({})", target.masked(), out.pages_sent),
                );
                return Ok(items.len());
            }
            Ok(_) => ctx.log("warn", "news card produced no message id, falling back"),
            Err(e) => {
                if is_target_error(&e) {
                    ctx.log(
                        "warn",
                        &format!("news target unresolved for {}: {}", target.masked(), e.code),
                    );
                    return Err(e);
                }
                ctx.log(
                    "warn",
                    &format!("news card failed ({}), using fallback", e.code),
                );
            }
        }
    }
    let blocks = card::items_fallback_blocks(items, cfg);
    card::send_fallback(ctx, cfg, target, title, &blocks, reply_to, op_id).await?;
    Ok(items.len())
}

fn hour_bucket_key(target: &Target) -> String {
    format!("rt_hour:{}", target_slot(&target_base_key(target)))
}

fn realtime_muted(cfg: &Value, target: &Target) -> bool {
    if target.kind == "group" {
        list_matches_target(&cfg_list(cfg, "realtime_muted_groups"), target)
    } else {
        list_matches_target(&cfg_list(cfg, "realtime_muted_private_users"), target)
    }
}

async fn poll_aihot(ctx: &PluginContext, cfg: &Value, target: &Target) -> Result<usize, String> {
    if !aihot_enabled(cfg) {
        return Ok(0);
    }
    if backoff_left(ctx).await > 0 {
        return Err("AIHOT backoff active".into());
    }
    let prefs = load_prefs(ctx).await;
    let pref = merged_pref(cfg, &prefs, target);
    if pref.get("realtime").and_then(Value::as_bool) == Some(false) {
        return Ok(0);
    }
    if realtime_muted(cfg, target) {
        return Ok(0);
    }

    let (qs, qe) = eff_quiet(&pref, cfg);
    if in_quiet_range(&qs, &qe) {
        return Ok(0);
    }

    let mode = eff_mode(&pref, cfg);
    let category = eff_category(&pref, cfg);
    let rt_max_items = cfg_u64(cfg, "realtime_max_items", 30).clamp(1, 200);
    let fetch_limit = cfg_u64(cfg, "limit", 10)
        .max(rt_max_items.min(50))
        .clamp(1, 50);
    let Some(items) = fetch_items(ctx, cfg, &mode, "24h", &category, "", fetch_limit, true).await?
    else {
        let _ = ctx.kv_set("last_poll", json!(now_secs())).await;
        return Ok(0);
    };
    let latest: Vec<Value> = items.iter().take(12).map(|it| json!({"title": it.title, "link": it.link, "source": it.source, "published_at": it.published_at})).collect();
    let _ = ctx.kv_set("latest_items", Value::Array(latest)).await;
    let _ = ctx.kv_set("last_poll", json!(now_secs())).await;

    let mut seen = load_seen(ctx, dedupe_days_val(cfg)).await;
    let prefix = seen_prefix(target);
    let now = now_secs();
    let max_age_min = cfg_u64(cfg, "realtime_max_age_minutes", 1440);
    let mut stale_seen_changed = false;
    let mut fresh: Vec<Item> = Vec::new();
    for it in items {
        if seen_has(&seen, &prefix, &seen_key(&it, true)) {
            continue;
        }
        if it.published_at > 0 && now - it.published_at > (max_age_min * 60) as i64 {
            seen_put(&mut seen, &prefix, &seen_key(&it, true), now);
            stale_seen_changed = true;
            continue;
        }
        fresh.push(it);
    }

    let hour_now = now / 3600;
    let hk = hour_bucket_key(target);
    let hrec = ctx.kv_get(&hk).await.ok().flatten().unwrap_or(json!({}));
    let used = if hrec.get("bucket").and_then(Value::as_i64) == Some(hour_now) {
        hrec.get("count").and_then(Value::as_u64).unwrap_or(0)
    } else {
        0
    };
    let cap = cfg_u64(cfg, "realtime_max_per_hour", 60);
    if used >= cap {
        if stale_seen_changed {
            store_seen(ctx, &mut seen).await;
        }
        return Ok(0);
    }
    fresh.truncate((cap - used) as usize);
    fresh.truncate(rt_max_items as usize);

    let min_items = cfg_u64(cfg, "min_items", 1).clamp(1, 100) as usize;
    if fresh.len() < min_items || fresh.is_empty() {
        if stale_seen_changed {
            store_seen(ctx, &mut seen).await;
        }
        return Ok(0);
    }

    let title = format!("{}速报", cfg_str(cfg, "title", "AI 资讯"));
    let op_id = batch_op_id("brief", target, &fresh);
    deliver_items_payload(
        ctx,
        cfg,
        "实时速报",
        "LIVE BRIEF",
        &title,
        &fresh,
        target,
        None,
        &op_id,
        "AIHOT · aihot.news",
    )
    .await
    .map_err(|e| format!("target {} send failed: {}", target.masked(), e.code))?;

    for item in &fresh {
        seen_put(&mut seen, &prefix, &seen_key(item, true), now);
    }
    store_seen(ctx, &mut seen).await;
    let _ = ctx
        .kv_set(
            &hk,
            json!({"bucket": hour_now, "count": used + fresh.len() as u64}),
        )
        .await;
    let _ = ctx.kv_set("last_error", json!("")).await;
    let _ = ctx
        .kv_set(
            "recent_sent",
            json!(
                fresh
                    .iter()
                    .take(20)
                    .map(|it| json!({"title": it.title, "at": now}))
                    .collect::<Vec<_>>()
            ),
        )
        .await;
    Ok(fresh.len())
}

async fn fetch_rss_text(ctx: &PluginContext, cfg: &Value, feed: &str) -> Result<Value, ProtoError> {
    let timeout_ms = request_timeout_ms(cfg);
    ctx.call_timeout(
        "http_request",
        json!({
            "method": "GET", "url": feed, "headers": {"Accept-Encoding": "gzip"},
            "max_bytes": 1024 * 1024, "timeout_ms": timeout_ms,
        }),
        timeout_ms + 5000,
    )
    .await
}

async fn digest_rss(ctx: &PluginContext, cfg: &Value, target: &Target) -> Result<usize, String> {
    let feeds = cfg_list(cfg, "feeds");
    if feeds.is_empty() {
        return Ok(0);
    }
    let mut items: Vec<Item> = Vec::new();
    for feed in &feeds {
        match fetch_rss_text(ctx, cfg, feed).await {
            Ok(value) => {
                let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
                let body = value.get("body").and_then(Value::as_str).unwrap_or("");
                if status == 200 {
                    items.extend(parse_rss(body, feed));
                } else {
                    ctx.log("warn", &format!("RSS feed HTTP {status}"));
                }
            }
            Err(e) => ctx.log("warn", &format!("RSS feed fetch failed: {}", e.code)),
        }
    }
    if items.is_empty() {
        return Ok(0);
    }
    let mut seen = load_seen(ctx, dedupe_days_val(cfg)).await;
    let prefix = seen_prefix(target);
    let fresh: Vec<Item> = items
        .into_iter()
        .filter(|it| !seen_has(&seen, &prefix, &seen_key(it, false)))
        .collect();
    let max_items = cfg_u64(cfg, "max_items", 5).clamp(1, 50) as usize;
    let chosen: Vec<Item> = fresh.into_iter().take(max_items).collect();
    if chosen.is_empty() {
        return Ok(0);
    }
    let title = cfg_str(cfg, "title", "AI 资讯");
    let op_id = batch_op_id("digest", target, &chosen);
    deliver_items_payload(
        ctx,
        cfg,
        "RSS 订阅",
        "RSS DIGEST",
        &title,
        &chosen,
        target,
        None,
        &op_id,
        "RSS · 订阅源",
    )
    .await
    .map_err(|e| format!("{} ({})", target.masked(), e.code))?;
    let now = now_secs();
    for item in &chosen {
        seen_put(&mut seen, &prefix, &seen_key(item, false), now);
    }
    store_seen(ctx, &mut seen).await;
    Ok(chosen.len())
}

// ===================== 定时档（日报/周报/月报/速递/热点） =====================

#[derive(Debug)]
enum SlotExec {
    Sent(usize),
    MarkDone,
    RetryLater,
}

#[derive(Clone, Debug)]
struct SlotSpec {
    name: String,
    kind: String,
    hms: (u32, u32, u32),
}

async fn slot_done(ctx: &PluginContext, key: &str, legacy: &str) -> bool {
    if ctx.kv_get(key).await.ok().flatten().is_some() {
        return true;
    }
    legacy != key && ctx.kv_get(legacy).await.ok().flatten().is_some()
}

async fn mark_slot_done(ctx: &PluginContext, key: &str) {
    let _ = ctx.kv_set(key, json!(now_secs())).await;
}

fn report_done_kv_key(target: &Target, kind: &str) -> String {
    format!(
        "report_done:{}:{}",
        target_slot(&target_base_key(target)),
        kind
    )
}

async fn deliver_report_payload(
    ctx: &PluginContext,
    cfg: &Value,
    report: &aihot::Report,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<usize, ProtoError> {
    let budget = if report.kind == "daily" {
        cfg_u64(cfg, "daily_max_blocks", 12).clamp(1, 60)
    } else {
        cfg_u64(cfg, "period_max_items", 18).clamp(1, 80)
    };
    let (groups, _) = report_selection(report, budget as usize);
    let mut shown_items: Vec<(usize, Item, String)> = Vec::new();
    for (label, _, rows) in &groups {
        for (no, it, _) in rows {
            shown_items.push((*no, it.clone(), label.clone()));
        }
    }
    if shown_items.is_empty() {
        return Ok(0);
    }
    if card_enabled(cfg) {
        match card::send_report_cards(ctx, cfg, report, target, reply_to, op_id).await {
            Ok(out) if out.sent() => {
                ctx.log(
                    "info",
                    &format!(
                        "report card sent to {} ({} pages)",
                        target.masked(),
                        out.pages_sent
                    ),
                );
                return Ok(shown_items.len());
            }
            Ok(_) => {}
            Err(e) => {
                if is_target_error(&e) {
                    return Err(e);
                }
                ctx.log(
                    "warn",
                    &format!("report card failed ({}), falling back", e.code),
                );
            }
        }
    }
    let mut blocks: Vec<String> = Vec::new();
    let mut cur_label = String::new();
    for (no, it, label) in &shown_items {
        let mut b = aihot::item_block(*no, it, cfg, true);
        if label != &cur_label {
            b = format!("【{label}】\n{b}");
            cur_label = label.clone();
        }
        blocks.push(b);
    }
    let head_title = if !report.headline.is_empty() {
        format!(
            "{} {} · {}",
            report.label,
            report.key,
            clip_clean(&report.headline, 60)
        )
    } else {
        format!("{} {}", report.label, report.key)
    };
    if !report.lead.is_empty() {
        blocks.insert(0, format!("导语：{}", clip_clean(&report.lead, 280)));
    }
    card::send_fallback(ctx, cfg, target, &head_title, &blocks, reply_to, op_id).await?;
    Ok(shown_items.len())
}

async fn deliver_hot_payload(
    ctx: &PluginContext,
    cfg: &Value,
    topics: &[aihot::HotTopicView],
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<usize, ProtoError> {
    if topics.is_empty() {
        return Ok(0);
    }
    if card_enabled(cfg) {
        match card::send_hot_cards(ctx, cfg, topics, target, reply_to, op_id).await {
            Ok(out) if out.sent() => return Ok(topics.len().min(20)),
            Ok(_) => {}
            Err(e) => {
                if is_target_error(&e) {
                    return Err(e);
                }
                ctx.log(
                    "warn",
                    &format!("hot card failed ({}), falling back", e.code),
                );
            }
        }
    }
    let blocks = card::hot_blocks(topics);
    card::send_fallback(ctx, cfg, target, "AIHOT 热点榜", &blocks, reply_to, op_id).await?;
    Ok(topics.len().min(20))
}

async fn execute_slot(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    kind: &str,
    _slot_name: &str,
    force: bool,
) -> SlotExec {
    if !aihot_enabled(cfg) {
        return SlotExec::RetryLater;
    }
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let now_ts = now_secs();
    let bj = beijing_now();
    let today = bj.format("%Y-%m-%d").to_string();

    match kind {
        "daily" | "weekly" | "monthly" => {
            let (collection, report_label) = match kind {
                "daily" => ("dailies", "日报"),
                "weekly" => ("weeklies", "周报"),
                _ => ("monthlies", "月报"),
            };
            match get_json(
                ctx,
                cfg,
                &base,
                &format!("/api/v1/{collection}/latest"),
                None,
                false,
            )
            .await
            {
                Ok(Some(v)) => {
                    let report = parse_report(&v, kind);
                    if report_is_empty(&report) {
                        return SlotExec::MarkDone;
                    }
                    if kind != "daily" && !force {
                        let covers = period_covers_date(&v, &today);
                        let age_ok = if report.generated_at > 0 {
                            let age = now_ts - report.generated_at;
                            age >= -3600 && age <= 3 * 86400
                        } else {
                            false
                        };
                        let cycle_fallback = if report.generated_at == 0 {
                            if kind == "weekly" {
                                bj.weekday() == chrono::Weekday::Mon
                                    || report.key == iso_week_key(&bj)
                            } else {
                                bj.day() <= 3 || report.key == bj.format("%Y-%m").to_string()
                            }
                        } else {
                            false
                        };
                        if !(covers || age_ok || cycle_fallback) {
                            return SlotExec::MarkDone;
                        }
                    }
                    let done_key = report_done_kv_key(target, kind);
                    let prev_key = ctx
                        .kv_get(&done_key)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|r| r.get("key").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_default();
                    if !force && !report.key.is_empty() && prev_key == report.key {
                        return SlotExec::MarkDone;
                    }
                    let op_id = if force {
                        unique_op_id(&format!("slot_{kind}"))
                    } else {
                        format!(
                            "ai:slot:{kind}:{:016x}",
                            fnv_u64(&format!("{}|{}", target.key(), report.key))
                        )
                    };
                    match deliver_report_payload(ctx, cfg, &report, target, None, &op_id).await {
                        Ok(n) if n > 0 => {
                            let _ = ctx
                                .kv_set(&done_key, json!({"key": report.key, "at": now_ts}))
                                .await;
                            let _ = report_label;
                            SlotExec::Sent(n)
                        }
                        Ok(_) => SlotExec::MarkDone,
                        Err(e) => {
                            ctx.log(
                                "warn",
                                &format!(
                                    "slot {kind} deliver failed for {}: {}",
                                    target.masked(),
                                    e.code
                                ),
                            );
                            SlotExec::RetryLater
                        }
                    }
                }
                Ok(None) => SlotExec::MarkDone,
                Err(e) => {
                    ctx.log(
                        "warn",
                        &format!(
                            "slot {kind} fetch failed: {}",
                            e.chars().take(120).collect::<String>()
                        ),
                    );
                    SlotExec::RetryLater
                }
            }
        }
        "hot" => match get_json(ctx, cfg, &base, "/api/v1/hot-topics", Some("hot"), true).await {
            Ok(Some(v)) => {
                let topics = parse_hot_topics(&v);
                if topics.is_empty() {
                    return SlotExec::MarkDone;
                }
                let op_id = if force {
                    unique_op_id("slot_hot")
                } else {
                    format!("ai:slot:hot:{}:{:016x}", today, fnv_u64(&target.key()))
                };
                match deliver_hot_payload(ctx, cfg, &topics, target, None, &op_id).await {
                    Ok(n) => SlotExec::Sent(n.max(1)),
                    Err(e) => {
                        ctx.log(
                            "warn",
                            &format!(
                                "slot hot deliver failed for {}: {}",
                                target.masked(),
                                e.code
                            ),
                        );
                        SlotExec::RetryLater
                    }
                }
            }
            Ok(None) => SlotExec::MarkDone,
            Err(_) => SlotExec::RetryLater,
        },
        "brief" => {
            let window = cfg_str(cfg, "window", "24h");
            let prefs = load_prefs(ctx).await;
            let cat = eff_category(&merged_pref(cfg, &prefs, &target), cfg);
            let limit = cfg_u64(cfg, "limit", 10).clamp(1, 50);
            match fetch_items(ctx, cfg, "selected", &window, &cat, "", limit, false).await {
                Ok(Some(items)) => {
                    let mut seen = load_seen(ctx, dedupe_days_val(cfg)).await;
                    let prefix = seen_prefix(target);
                    let max_items = cfg_u64(cfg, "max_items", 5).clamp(1, 50) as usize;
                    let chosen: Vec<Item> = items
                        .into_iter()
                        .filter(|it| !seen_has(&seen, &prefix, &seen_key(it, true)))
                        .take(max_items)
                        .collect();
                    if chosen.is_empty() {
                        return SlotExec::MarkDone;
                    }
                    let title = format!("精选速递 {}", bj.format("%H:%M"));
                    let op_id = if force {
                        unique_op_id("slot_brief")
                    } else {
                        batch_op_id("brief_slot", target, &chosen)
                    };
                    match deliver_items_payload(
                        ctx,
                        cfg,
                        "精选速递",
                        "SELECTED",
                        &title,
                        &chosen,
                        target,
                        None,
                        &op_id,
                        "AIHOT · aihot.news",
                    )
                    .await
                    {
                        Ok(n) => {
                            let now = now_secs();
                            for item in &chosen {
                                seen_put(&mut seen, &prefix, &seen_key(item, true), now);
                            }
                            store_seen(ctx, &mut seen).await;
                            SlotExec::Sent(n)
                        }
                        Err(e) => {
                            ctx.log(
                                "warn",
                                &format!(
                                    "brief slot send failed for {}: {}",
                                    target.masked(),
                                    e.code
                                ),
                            );
                            SlotExec::RetryLater
                        }
                    }
                }
                Ok(None) => SlotExec::MarkDone,
                Err(_) => SlotExec::RetryLater,
            }
        }
        _ => SlotExec::MarkDone,
    }
}

fn slot_specs_for(cfg: &Value, include_disabled: bool) -> Vec<SlotSpec> {
    let mut specs = Vec::new();
    if include_disabled || cfg_bool(cfg, "daily_enabled", true) {
        if let Some(hms) = parse_hms(&cfg_str(cfg, "daily_time", "08:20:00")) {
            specs.push(SlotSpec {
                name: "daily".into(),
                kind: "daily".into(),
                hms,
            });
        }
    }
    if include_disabled || cfg_bool(cfg, "weekly_enabled", true) {
        if let Some(hms) = parse_hms(&cfg_str(cfg, "weekly_time", "10:40:00")) {
            specs.push(SlotSpec {
                name: "weekly".into(),
                kind: "weekly".into(),
                hms,
            });
        }
    }
    if include_disabled || cfg_bool(cfg, "monthly_enabled", true) {
        if let Some(hms) = parse_hms(&cfg_str(cfg, "monthly_time", "10:50:00")) {
            specs.push(SlotSpec {
                name: "monthly".into(),
                kind: "monthly".into(),
                hms,
            });
        }
    }
    if include_disabled || cfg_bool(cfg, "hot_topics_enabled", true) {
        if let Some(hms) = parse_hms(&cfg_str(cfg, "hot_topics_time", "21:40:00")) {
            specs.push(SlotSpec {
                name: "hot".into(),
                kind: "hot".into(),
                hms,
            });
        }
    }
    if include_disabled || cfg_bool(cfg, "brief_enabled", true) {
        for t in cfg_list(cfg, "brief_times") {
            if let Some(hms) = parse_hms(&t) {
                specs.push(SlotSpec {
                    name: brief_slot_name(hms),
                    kind: "brief".into(),
                    hms,
                });
            }
        }
    }
    specs
}

async fn run_slots(ctx: &PluginContext, cfg: &Value, target: &Target) {
    if !cfg_bool(cfg, "schedule_enabled", true) || !aihot_enabled(cfg) {
        return;
    }
    let prefs = load_prefs(ctx).await;
    let (qs, qe) = eff_quiet(&merged_pref(cfg, &prefs, target), cfg);
    if in_quiet_range(&qs, &qe) {
        return;
    }

    let now = beijing_now();
    let now_sec = (now.hour() as u64) * 3600 + (now.minute() as u64) * 60 + (now.second() as u64);
    let date = now.format("%Y-%m-%d").to_string();
    let specs = slot_specs_for(cfg, false);
    let mut pace_budget = 20_000u64;
    let mut delivered_any = false;
    for spec in specs {
        let t_sec = hms_secs(spec.hms);
        if !(now_sec >= t_sec && now_sec < t_sec + 120) {
            continue;
        }
        let key = format!("slot:{}:{}:{}", target_base_key(target), spec.name, date);
        let legacy = format!("slot:{}:{}:{}", target.legacy_key(), spec.name, date);
        if slot_done(ctx, &key, &legacy).await {
            continue;
        }
        if delivered_any {
            let ms = pace_interval_ms(cfg).min(pace_budget);
            if ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                pace_budget = pace_budget.saturating_sub(ms);
            }
        }
        match execute_slot(ctx, cfg, target, &spec.kind, &spec.name, false).await {
            SlotExec::Sent(n) => {
                let _ = n;
                mark_slot_done(ctx, &key).await;
                delivered_any = true;
            }
            SlotExec::MarkDone => {
                mark_slot_done(ctx, &key).await;
            }
            SlotExec::RetryLater => {}
        }
    }
}

// ===================== 额度重置自动跟踪 =====================

fn reset_providers(args: &str) -> Vec<(&'static str, &'static str)> {
    let all = [
        ("codex", "Codex"),
        ("claude", "Claude"),
        ("antigravity", "Antigravity"),
        ("grok-bot", "Grok Bot"),
        ("minimax", "MiniMax"),
    ];
    let word = args.trim().to_lowercase();
    if word.is_empty() || word == "全部" || word == "all" {
        return all.to_vec();
    }
    all.iter()
        .filter(|(slug, name)| {
            slug.contains(&word)
                || name.to_lowercase().contains(&word)
                || (word == "grok" && slug.starts_with("grok"))
        })
        .copied()
        .collect()
}

fn reset_ev_to_json(
    ev: &ResetEventView,
    provider: &str,
    stage_label: &str,
    dedupe: &str,
    queued_at: i64,
) -> Value {
    json!({
        "dedupe": dedupe, "queued_at": queued_at, "provider": provider, "stage_label": stage_label,
        "id": ev.id, "title": ev.title, "status": ev.status, "status_zh": ev.status_zh, "status_class": ev.status_class,
        "schedule_label": ev.schedule_label, "condition": ev.condition, "post_text": ev.post_text,
        "post_url": ev.post_url, "link": ev.link,
    })
}

fn reset_ev_from_json(v: &Value) -> ResetEventView {
    ResetEventView {
        id: v
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        title: v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        status: v
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        status_zh: v
            .get("status_zh")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        status_class: v
            .get("status_class")
            .and_then(Value::as_str)
            .unwrap_or("st-wait")
            .to_string(),
        schedule_label: v
            .get("schedule_label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        condition: v
            .get("condition")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        post_text: v
            .get("post_text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        post_url: v
            .get("post_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        link: v
            .get("link")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        recency: 0,
    }
}

fn apply_reset_feed(
    store: &mut Map<String, Value>,
    events: &[ResetEventView],
    now: i64,
) -> Vec<(bool, ResetEventView)> {
    let initialized = store
        .get("initialized")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut ev_map = store
        .get("events")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut alerts: Vec<(bool, ResetEventView)> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    for ev in events {
        let id = ev.id.trim();
        if id.is_empty() {
            continue;
        }
        seen_ids.insert(id.to_string());
        let confirmed = is_reset_confirmed(&ev.status);
        let upcoming = is_reset_upcoming(&ev.status);
        if let Some(mut rec) = ev_map.get(id).and_then(Value::as_object).cloned() {
            let mut c_notified = rec
                .get("confirmed_notified")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut u_notified = rec
                .get("upcoming_notified")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if confirmed && !c_notified {
                c_notified = true;
                u_notified = true;
                alerts.push((true, ev.clone()));
            } else if upcoming && !u_notified {
                u_notified = true;
                alerts.push((false, ev.clone()));
            }
            rec.insert("status".into(), json!(ev.status));
            rec.insert("confirmed_notified".into(), json!(c_notified));
            rec.insert("upcoming_notified".into(), json!(u_notified));
            rec.insert("last_seen".into(), json!(now));
            ev_map.insert(id.to_string(), Value::Object(rec));
        } else {
            let (c_notified, u_notified) = if !initialized {
                (confirmed, true)
            } else if confirmed {
                (true, true)
            } else if upcoming {
                (false, true)
            } else {
                (false, true)
            };
            if initialized {
                if confirmed {
                    alerts.push((true, ev.clone()));
                } else if upcoming {
                    alerts.push((false, ev.clone()));
                }
            }
            ev_map.insert(id.to_string(), json!({
                "status": ev.status, "confirmed_notified": c_notified, "upcoming_notified": u_notified, "last_seen": now,
            }));
        }
    }
    ev_map.retain(|k, v| {
        seen_ids.contains(k)
            || now - v.get("last_seen").and_then(Value::as_i64).unwrap_or(0) <= 14 * 86400
    });
    store.insert("initialized".into(), json!(true));
    store.insert("events".into(), Value::Object(ev_map));
    alerts
}

async fn check_resets(ctx: &PluginContext, cfg: &Value) -> Value {
    if !aihot_enabled(cfg) || !cfg_bool(cfg, "resets_enabled", true) {
        return json!({"ok": true, "sent": 0, "skipped": "disabled"});
    }
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let now = now_secs();
    let mut new_alerts: Vec<Value> = Vec::new();

    for (slug, label) in reset_providers("") {
        let key = format!("reset_ledger:{slug}");
        let mut store: Map<String, Value> = ctx
            .kv_get(&key)
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        match get_json(
            ctx,
            cfg,
            &base,
            &format!("/api/v1/{slug}-resets/recent"),
            Some(&format!("reset:{slug}")),
            true,
        )
        .await
        {
            Ok(Some(v)) => {
                let events = parse_reset_events(&v);
                let alerts = apply_reset_feed(&mut store, &events, now);
                let _ = ctx.kv_set(&key, Value::Object(store)).await;
                for (confirmed, ev) in alerts {
                    let stage_label = if confirmed {
                        "额度重置已确认"
                    } else {
                        "额度重置预告"
                    };
                    let dedupe = format!(
                        "{slug}:{}:{}",
                        ev.id,
                        if confirmed { "confirmed" } else { "upcoming" }
                    );
                    new_alerts.push(reset_ev_to_json(&ev, label, stage_label, &dedupe, now));
                }
            }
            Ok(None) => {
                if !store.is_empty() {
                    let _ = ctx.kv_set(&key, Value::Object(store)).await;
                }
            }
            Err(e) => ctx.log("warn", &format!("reset feed {slug} fetch failed: {e}")),
        }
    }

    let mut pending: Map<String, Value> = ctx
        .kv_get("reset_pending")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for list in pending.values_mut() {
        if let Some(arr) = list.as_array_mut() {
            arr.retain(|v| {
                now - v.get("queued_at").and_then(Value::as_i64).unwrap_or(0) <= 12 * 3600
            });
        }
    }
    let prefs = load_prefs(ctx).await;
    let all_targets: Vec<Target> = effective_targets(cfg);
    for target in &all_targets {
        if new_alerts.is_empty() && !pending.contains_key(&target.key()) {
            continue;
        }
        let entry = pending.entry(target.key()).or_insert_with(|| json!([]));
        if let Some(arr) = entry.as_array_mut() {
            for a in &new_alerts {
                let d = a.get("dedupe").and_then(Value::as_str).unwrap_or("");
                if !arr
                    .iter()
                    .any(|x| x.get("dedupe").and_then(Value::as_str) == Some(d))
                {
                    arr.push(a.clone());
                }
            }
        }
    }
    // 去掉已不存在于配置目标的队列
    let valid_keys: BTreeSet<String> = all_targets.iter().map(Target::key).collect();
    pending.retain(|k, v| {
        valid_keys.contains(k) && v.as_array().map(|a| !a.is_empty()).unwrap_or(false)
    });

    let disabled = load_disabled(ctx).await;
    let deliver_list: Vec<Target> = all_targets
        .into_iter()
        .filter(|t| !target_disabled(&disabled, t))
        .collect();
    let mut total_sent = 0usize;
    let mut ok_targets = 0usize;
    let mut errors: Vec<String> = Vec::new();
    let mut pace_budget = 60_000u64;
    let mut attempted = 0usize;

    for target in &deliver_list {
        let arr: Vec<Value> = match pending.get(&target.key()).and_then(Value::as_array) {
            Some(a) if !a.is_empty() => a.clone(),
            _ => continue,
        };
        let (qs, qe) = eff_quiet(&merged_pref(cfg, &prefs, target), cfg);
        if in_quiet_range(&qs, &qe) {
            continue;
        }
        if attempted > 0 {
            pace_between_targets(cfg, attempted - 1, attempted + 1, &mut pace_budget).await;
        }
        attempted += 1;

        let mut provider_order: Vec<String> = Vec::new();
        let mut grouped: std::collections::HashMap<
            String,
            (Vec<ResetEventView>, String, Vec<String>),
        > = std::collections::HashMap::new();
        for item in &arr {
            let provider = item
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("额度重置")
                .to_string();
            if !grouped.contains_key(&provider) {
                provider_order.push(provider.clone());
                let slug = match provider.as_str() {
                    "Codex" => "codex",
                    "Claude" => "claude",
                    "Antigravity" => "antigravity",
                    "Grok Bot" => "grok-bot",
                    _ => "minimax",
                };
                grouped.insert(
                    provider.clone(),
                    (Vec::new(), format!("{base}/{slug}-reset"), Vec::new()),
                );
            }
            if let Some((evs, _, dlist)) = grouped.get_mut(&provider) {
                evs.push(reset_ev_from_json(item));
                if let Some(d) = item.get("dedupe").and_then(Value::as_str) {
                    dlist.push(d.to_string());
                }
            }
        }
        let mut sections: Vec<(String, Vec<ResetEventView>, String)> = Vec::new();
        let mut blocks: Vec<String> = Vec::new();
        let mut all_dedupes: Vec<String> = Vec::new();
        for p in &provider_order {
            if let Some((evs, home, dlist)) = grouped.remove(p) {
                all_dedupes.extend(dlist);
                for ev in &evs {
                    let mut b = format!("{} [{}] {}", ev.title, ev.status_zh, ev.schedule_label);
                    if !ev.condition.is_empty() {
                        b.push_str(&format!("\n范围：{}", ev.condition));
                    }
                    let link = if ev.link.is_empty() {
                        home.clone()
                    } else {
                        ev.link.clone()
                    };
                    if !link.is_empty() {
                        b.push_str(&format!("\n{link}"));
                    }
                    blocks.push(b);
                }
                sections.push((p.clone(), evs, home));
            }
        }
        all_dedupes.sort();
        let op_id = format!(
            "ai:resetpush:{:016x}:{}",
            fnv_u64(&all_dedupes.join("|")),
            target_slot(&target.key())
        );
        let mut delivered = false;
        if card_enabled(cfg) {
            match card::send_reset_cards(ctx, cfg, &sections, "额度重置提醒", target, None, &op_id)
                .await
            {
                Ok(out) if out.sent() => delivered = true,
                Ok(_) => {}
                Err(e) => {
                    if e.code == "send_unknown" {
                        errors.push(format!("{}: send_unknown", target.masked()));
                        continue;
                    }
                    if is_target_error(&e) {
                        errors.push(format!("{}: {}", target.masked(), e.code));
                        continue;
                    }
                    ctx.log(
                        "warn",
                        &format!("reset reminder card failed ({}), fallback", e.code),
                    );
                }
            }
        }
        if !delivered {
            match card::send_fallback(ctx, cfg, target, "额度重置提醒", &blocks, None, &op_id).await
            {
                Ok(()) => delivered = true,
                Err(e) => {
                    errors.push(format!("{}: {}", target.masked(), e.code));
                    ctx.log(
                        "warn",
                        &format!("reset reminder failed for {}: {}", target.masked(), e.code),
                    );
                    continue;
                }
            }
        }
        if delivered {
            pending.remove(&target.key());
            total_sent += arr.len();
            ok_targets += 1;
        }
    }
    let _ = ctx.kv_set("reset_pending", Value::Object(pending)).await;
    json!({"ok": errors.is_empty(), "sent": total_sent, "ok_targets": ok_targets, "failed_targets": errors.len(), "errors": errors})
}

// ===================== 手动查询指令 =====================

fn board_slug(word: &str) -> (&'static str, &'static str) {
    match word.trim().to_ascii_lowercase().as_str() {
        "编程" | "代码" | "coding" | "code" => ("coding", "编程"),
        "科研" | "推理" | "reasoning" => ("reasoning", "科研"),
        "专业办公" | "专业" | "办公" | "professional" => ("professional", "专业办公"),
        "知识问答" | "知识" | "问答" | "knowledge" => ("knowledge", "知识问答"),
        _ => ("", "综合"),
    }
}

async fn handle_manual_command(
    ctx: &PluginContext,
    cfg: &Value,
    cmd: &str,
    args: &str,
    target: &Target,
    reply_to: Option<&str>,
) -> Result<(), String> {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    match cmd {
        "ai资讯" | "ai新闻" => {
            let mut window = cfg_str(cfg, "window", "24h");
            let mut category = eff_category(&json!({}), cfg);
            for raw in args.split_whitespace() {
                let word = raw.trim();
                if word == "24h" || word == "24小时" {
                    window = "24h".into();
                } else if word == "7d" || word == "7天" {
                    window = "7d".into();
                } else if category.is_empty() && parse_category_slug(word).is_some() {
                    category = parse_category_slug(word).unwrap_or("").to_string();
                }
            }
            let limit = cfg_u64(cfg, "limit", 10).clamp(1, 50);
            let mode = mode_str(cfg);
            match fetch_items(ctx, cfg, &mode, &window, &category, "", limit, false).await {
                Ok(Some(items)) if !items.is_empty() => {
                    let title = if category.is_empty() {
                        cfg_str(cfg, "title", "AI 资讯")
                    } else {
                        format!("AI 资讯 · {}", category_label(&category))
                    };
                    let op_id = unique_op_id("cmd_items");
                    deliver_items_payload(
                        ctx,
                        cfg,
                        "AI 资讯",
                        "AI NEWS",
                        &title,
                        &items,
                        target,
                        reply_to,
                        &op_id,
                        "AIHOT · aihot.news",
                    )
                    .await
                    .map_err(|e| format!("资讯卡片与文本发送失败（{}）。", e.code))?;
                    Ok(())
                }
                Ok(_) => {
                    card::send_text_target(
                        ctx,
                        target,
                        "AIHOT 暂无该条件下的资讯内容。",
                        reply_to,
                        &unique_op_id("empty_items"),
                    )
                    .await
                    .map_err(|e| e.code.to_string())?;
                    Ok(())
                }
                Err(e) => Err(format!("AIHOT 资讯读取失败：{e}")),
            }
        }
        "ai搜索" => {
            let q = args.trim();
            if q.is_empty() {
                card::send_text_target(
                    ctx,
                    target,
                    "用法：ai搜索 <关键词>，例如：!ai搜索 推理模型",
                    reply_to,
                    &unique_op_id("usage_search"),
                )
                .await
                .map_err(|e| e.code.to_string())?;
                return Ok(());
            }
            let window = cfg_str(cfg, "window", "24h");
            let limit = cfg_u64(cfg, "limit", 10).clamp(1, 50);
            match fetch_items(ctx, cfg, "all", &window, "", q, limit, false).await {
                Ok(Some(items)) if !items.is_empty() => {
                    let title = format!("AI 搜索 · {}", clip_clean(q, 24));
                    let op_id = unique_op_id("cmd_search");
                    deliver_items_payload(
                        ctx,
                        cfg,
                        "AI 搜索",
                        "SEARCH",
                        &title,
                        &items,
                        target,
                        reply_to,
                        &op_id,
                        "AIHOT · aihot.news",
                    )
                    .await
                    .map_err(|e| format!("搜索卡片与文本发送失败（{}）。", e.code))?;
                    Ok(())
                }
                Ok(_) => {
                    card::send_text_target(
                        ctx,
                        target,
                        &format!("没有找到「{q}」相关的资讯，换个关键词试试。"),
                        reply_to,
                        &unique_op_id("empty_search"),
                    )
                    .await
                    .map_err(|e| e.code.to_string())?;
                    Ok(())
                }
                Err(e) => Err(format!("AIHOT 搜索失败：{e}")),
            }
        }
        "ai日报" | "ai周报" | "ai月报" => {
            let (kind, collection, label) = match cmd {
                "ai日报" => ("daily", "dailies", "日报"),
                "ai周报" => ("weekly", "weeklies", "周报"),
                _ => ("monthly", "monthlies", "月报"),
            };
            let key = args.trim();
            let path = if key.is_empty() {
                format!("/api/v1/{collection}/latest")
            } else {
                format!("/api/v1/{collection}/{}", uri_encode(key))
            };
            match get_json(ctx, cfg, &base, &path, None, false).await {
                Ok(Some(v)) => {
                    let report = parse_report(&v, kind);
                    if report_is_empty(&report) {
                        card::send_text_target(
                            ctx,
                            target,
                            &format!("AIHOT {label}暂无内容。"),
                            reply_to,
                            &unique_op_id("empty_report"),
                        )
                        .await
                        .map_err(|e| e.code.to_string())?;
                        return Ok(());
                    }
                    let op_id = unique_op_id(&format!("cmd_{kind}"));
                    deliver_report_payload(ctx, cfg, &report, target, reply_to, &op_id)
                        .await
                        .map_err(|e| format!("{label}发送失败（{}）。", e.code))?;
                    Ok(())
                }
                Ok(None) => {
                    card::send_text_target(
                        ctx,
                        target,
                        &format!("AIHOT {label}暂无内容。"),
                        reply_to,
                        &unique_op_id("none_report"),
                    )
                    .await
                    .map_err(|e| e.code.to_string())?;
                    Ok(())
                }
                Err(e) => Err(format!("AIHOT {label}读取失败：{e}")),
            }
        }
        "ai热点" => {
            match get_json(ctx, cfg, &base, "/api/v1/hot-topics", Some("hot"), true).await {
                Ok(Some(v)) => {
                    let topics = parse_hot_topics(&v);
                    if topics.is_empty() {
                        card::send_text_target(
                            ctx,
                            target,
                            "AIHOT 热点榜暂无内容。",
                            reply_to,
                            &unique_op_id("empty_hot"),
                        )
                        .await
                        .map_err(|e| e.code.to_string())?;
                        return Ok(());
                    }
                    if let Some(rank) = args
                        .trim()
                        .split_whitespace()
                        .next()
                        .and_then(|w| w.parse::<usize>().ok())
                        .filter(|n| *n >= 1)
                    {
                        let topic = topics
                            .iter()
                            .find(|t| t.rank == rank as u64)
                            .or_else(|| topics.get(rank - 1))
                            .cloned();
                        let Some(topic) = topic else {
                            card::send_text_target(
                                ctx,
                                target,
                                &format!("当前热点榜只有 {} 条，没有第 {rank} 名。", topics.len()),
                                reply_to,
                                &unique_op_id("hot_oob"),
                            )
                            .await
                            .map_err(|e| e.code.to_string())?;
                            return Ok(());
                        };
                        let mut story_val: Option<Value> = None;
                        if !topic.story_public_id.is_empty() {
                            if let Ok(Some(sv)) = get_json(
                                ctx,
                                cfg,
                                &base,
                                &format!("/api/v1/stories/{}", uri_encode(&topic.story_public_id)),
                                None,
                                false,
                            )
                            .await
                            {
                                story_val = Some(sv);
                            }
                        }
                        if card_enabled(cfg) {
                            let op_id = unique_op_id("cmd_story");
                            match card::send_story_card(
                                ctx,
                                cfg,
                                topic.rank,
                                &topic,
                                story_val.as_ref(),
                                target,
                                reply_to,
                                &op_id,
                            )
                            .await
                            {
                                Ok(out) if out.sent() => return Ok(()),
                                Err(e) => {
                                    if is_target_error(&e) {
                                        return Err(format!("热点详情发送失败（{}）。", e.code));
                                    }
                                }
                                _ => {}
                            }
                        }
                        let story = story_val.as_ref().map(|v| v.get("story").unwrap_or(v));
                        let digest = story
                            .map(|s| aihot::pick_str(s, &["digest"]))
                            .unwrap_or_default();
                        let latest = story
                            .map(|s| aihot::pick_str(s, &["latest"]))
                            .unwrap_or_default();
                        let mut blocks = Vec::new();
                        if !topic.summary.is_empty() {
                            blocks.push(clip_clean(&topic.summary, 300));
                        }
                        for p in digest
                            .split("\n\n")
                            .map(str::trim)
                            .filter(|p| !p.is_empty())
                            .take(4)
                        {
                            blocks.push(clip_clean(p, 400));
                        }
                        if !latest.is_empty() {
                            blocks.push(format!("最新进展：{}", clip_clean(&latest, 200)));
                        }
                        if !topic.link.is_empty() {
                            blocks.push(format!("事件链接：{}", topic.link));
                        }
                        if blocks.is_empty() {
                            blocks.push(topic.title.clone());
                        }
                        let head = format!("#{} {}", topic.rank, topic.title);
                        card::send_fallback(
                            ctx,
                            cfg,
                            target,
                            &head,
                            &blocks,
                            reply_to,
                            &unique_op_id("cmd_story_fb"),
                        )
                        .await
                        .map_err(|e| e.code.to_string())?;
                        return Ok(());
                    }
                    let op_id = unique_op_id("cmd_hot");
                    deliver_hot_payload(ctx, cfg, &topics, target, reply_to, &op_id)
                        .await
                        .map_err(|e| format!("热点榜发送失败（{}）。", e.code))?;
                    Ok(())
                }
                Ok(None) => {
                    card::send_text_target(
                        ctx,
                        target,
                        "AIHOT 热点榜暂无内容。",
                        reply_to,
                        &unique_op_id("none_hot"),
                    )
                    .await
                    .map_err(|e| e.code.to_string())?;
                    Ok(())
                }
                Err(e) => Err(format!("AIHOT 热点榜读取失败：{e}")),
            }
        }
        "ai模型榜" | "ai价格榜" => {
            let prices = cmd == "ai价格榜";
            let (slug, cat_label) = board_slug(args.split_whitespace().next().unwrap_or(""));
            let path = match (prices, slug.is_empty()) {
                (true, true) => "/leaderboard/prices.md".to_string(),
                (true, false) => format!("/leaderboard/category/{slug}/prices.md"),
                (false, true) => "/leaderboard.md".to_string(),
                (false, false) => format!("/leaderboard/category/{slug}.md"),
            };
            let max_rows = cfg_u64(cfg, "leaderboard_max_items", 12).clamp(1, 30) as usize;
            let cache_min = cfg_u64(cfg, "leaderboard_cache_minutes", 30).clamp(0, 1440);
            match get_board_markdown(ctx, cfg, &base, &path, cache_min).await {
                Ok(md) => match parse_markdown_board(&md, prices, max_rows) {
                    Some(table) => {
                        let title = if cat_label == "综合" {
                            if prices {
                                "AIHOT API 价格榜".to_string()
                            } else {
                                "AIHOT 模型榜".to_string()
                            }
                        } else if prices {
                            format!("AIHOT {cat_label}价格榜")
                        } else {
                            format!("AIHOT {cat_label}模型榜")
                        };
                        let kicker = if prices { "价格榜" } else { "模型榜" };
                        let seed = if prices { "seed-price" } else { "seed-models" };
                        let src_label = if prices {
                            "AIHOT · API 价格"
                        } else {
                            "AIHOT · 模型评测"
                        };
                        let page_rel = if prices {
                            if slug.is_empty() {
                                "/leaderboard/prices".to_string()
                            } else {
                                format!("/leaderboard/category/{slug}/prices")
                            }
                        } else if slug.is_empty() {
                            "/leaderboard".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}")
                        };
                        let fallback_link = format!("{}{}", base.trim_end_matches('/'), page_rel);
                        if card_enabled(cfg) {
                            let op_id = unique_op_id("cmd_board");
                            match card::send_board_card(
                                ctx,
                                cfg,
                                &table,
                                &title,
                                kicker,
                                seed,
                                src_label,
                                &fallback_link,
                                target,
                                reply_to,
                                &op_id,
                            )
                            .await
                            {
                                Ok(out) if out.sent() => return Ok(()),
                                Err(e) => {
                                    if is_target_error(&e) {
                                        return Err(format!("榜单发送失败（{}）。", e.code));
                                    }
                                    ctx.log(
                                        "warn",
                                        &format!("board card failed ({}), fallback", e.code),
                                    );
                                }
                                _ => {}
                            }
                        }
                        let mut blocks = Vec::new();
                        for r in &table.rows {
                            let cells: Vec<String> = table
                                .cols
                                .iter()
                                .zip(r.cells.iter())
                                .filter(|(_, v)| !v.is_empty())
                                .map(|(c, v)| format!("{} {}", c.label, v))
                                .collect();
                            let mut s = format!(
                                "{}. {} {}",
                                r.rank,
                                r.name,
                                if r.provider.is_empty() {
                                    String::new()
                                } else {
                                    format!("（{}）", r.provider)
                                }
                            );
                            if !cells.is_empty() {
                                s.push_str(&format!("\n{}", cells.join(" · ")));
                            }
                            if !r.link.is_empty() {
                                s.push_str(&format!("\n{}", r.link));
                            }
                            blocks.push(s);
                        }
                        card::send_fallback(
                            ctx,
                            cfg,
                            target,
                            &title,
                            &blocks,
                            reply_to,
                            &unique_op_id("cmd_board_fb"),
                        )
                        .await
                        .map_err(|e| e.code.to_string())?;
                        Ok(())
                    }
                    None => {
                        card::send_text_target(
                            ctx,
                            target,
                            "AIHOT 榜单暂时无可用条目（结构可能调整），请稍后再试。",
                            reply_to,
                            &unique_op_id("board_empty"),
                        )
                        .await
                        .map_err(|e| e.code.to_string())?;
                        Ok(())
                    }
                },
                Err(e) => Err(format!("AIHOT 榜单读取失败：{e}")),
            }
        }
        "ai重置" => {
            let providers = reset_providers(args);
            if providers.is_empty() {
                card::send_text_target(
                    ctx,
                    target,
                    "用法：ai重置 [Codex|Claude|Antigravity|Grok Bot|MiniMax]，留空查看全部。",
                    reply_to,
                    &unique_op_id("usage_reset"),
                )
                .await
                .map_err(|e| e.code.to_string())?;
                return Ok(());
            }
            let mut sections: Vec<(String, Vec<ResetEventView>, String)> = Vec::new();
            let mut first_err = String::new();
            for (slug, label) in providers {
                match get_json(
                    ctx,
                    cfg,
                    &base,
                    &format!("/api/v1/{slug}-resets/recent"),
                    None,
                    false,
                )
                .await
                {
                    Ok(Some(v)) => {
                        let mut evs = parse_reset_events(&v);
                        evs.truncate(4);
                        if !evs.is_empty() {
                            sections.push((
                                label.to_string(),
                                evs,
                                format!("{}/{}-reset", base.trim_end_matches('/'), slug),
                            ));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        if first_err.is_empty() {
                            first_err = e;
                        }
                    }
                }
            }
            if sections.is_empty() {
                if !first_err.is_empty() {
                    return Err(format!("额度重置信息读取失败：{first_err}"));
                }
                card::send_text_target(
                    ctx,
                    target,
                    "最近 7 天暂无额度重置事件。",
                    reply_to,
                    &unique_op_id("empty_reset"),
                )
                .await
                .map_err(|e| e.code.to_string())?;
                return Ok(());
            }
            let title = if args.trim().is_empty()
                || args.trim() == "全部"
                || args.trim().eq_ignore_ascii_case("all")
            {
                "额度重置速览".to_string()
            } else {
                format!("{} 额度重置", sections[0].0)
            };
            if card_enabled(cfg) {
                let op_id = unique_op_id("cmd_reset");
                match card::send_reset_cards(ctx, cfg, &sections, &title, target, reply_to, &op_id)
                    .await
                {
                    Ok(out) if out.sent() => return Ok(()),
                    Err(e) => {
                        if is_target_error(&e) {
                            return Err(format!("额度重置卡片发送失败（{}）。", e.code));
                        }
                        ctx.log("warn", &format!("reset card failed ({}), fallback", e.code));
                    }
                    _ => {}
                }
            }
            let mut blocks = Vec::new();
            for (provider, evs, home) in &sections {
                for ev in evs {
                    let mut b = format!("【{provider}】{} [{}]", ev.title, ev.status_zh);
                    if !ev.schedule_label.is_empty() {
                        b.push_str(&format!("\n窗口：{}", ev.schedule_label));
                    }
                    if !ev.post_text.is_empty() {
                        b.push_str(&format!("\n{}", clip_clean(&ev.post_text, 160)));
                    }
                    let link = if ev.link.is_empty() {
                        home.as_str()
                    } else {
                        ev.link.as_str()
                    };
                    if !link.is_empty() {
                        b.push_str(&format!("\n{link}"));
                    }
                    blocks.push(b);
                }
            }
            card::send_fallback(
                ctx,
                cfg,
                target,
                &title,
                &blocks,
                reply_to,
                &unique_op_id("cmd_reset_fb"),
            )
            .await
            .map_err(|e| e.code.to_string())?;
            Ok(())
        }
        _ => {
            card::send_text_target(
                ctx,
                target,
                &format!("未知资讯指令：{cmd}"),
                reply_to,
                &unique_op_id("unknown_cmd"),
            )
            .await
            .map_err(|e| e.code.to_string())?;
            Ok(())
        }
    }
}

// ===================== 目标与偏好管理指令（纯文本回执） =====================

fn parse_push_target_with_kind(
    cfg: &Value,
    kind: Option<&str>,
    value: &str,
) -> Result<Target, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("目标为空".into());
    }
    let def_kind = match kind {
        Some(k) if matches!(k, "私聊" | "user" | "private") => "private",
        _ => "group",
    };
    parse_smart_target(value, &default_platform(cfg), def_kind)
}

async fn self_config_patch(ctx: &PluginContext, patch: Value) -> Result<(), String> {
    match ctx
        .call_timeout("self_config_update", json!({"config": patch}), 30_000)
        .await
    {
        Ok(v) if v.get("ok").and_then(Value::as_bool).unwrap_or(true) => Ok(()),
        Ok(v) => {
            let errs: Vec<String> = v
                .get("errors")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Err(if errs.is_empty() {
                "配置校验未通过".into()
            } else {
                errs.join("；")
            })
        }
        Err(e) => Err(format!("配置保存失败（{}）", e.code)),
    }
}

async fn set_pref(ctx: &PluginContext, target: &Target, key: &str, value: Option<Value>) {
    let mut prefs = load_prefs(ctx).await;
    let base_key = target_base_key(target);
    for k in [target.key(), target.legacy_key(), target.channel_id.clone()] {
        if k != base_key {
            prefs.remove(&k);
        }
    }
    let entry = prefs.entry(base_key).or_insert_with(|| json!({}));
    if let Some(obj) = entry.as_object_mut() {
        match value {
            Some(v) => {
                obj.insert(key.to_string(), v);
            }
            None => {
                obj.remove(key);
            }
        }
    }
    let _ = ctx.kv_set("prefs", Value::Object(prefs)).await;
}

fn resolve_push_target(
    cfg: &Value,
    parts: &mut std::str::SplitWhitespace<'_>,
    current: &Target,
) -> Target {
    let Some(first) = parts.next() else {
        return current.clone();
    };
    if matches!(first, "群" | "私聊" | "user" | "private") {
        return parse_push_target_with_kind(cfg, Some(first), parts.next().unwrap_or(""))
            .unwrap_or_else(|_| current.clone());
    }
    parse_push_target_with_kind(cfg, None, first).unwrap_or_else(|_| current.clone())
}

async fn cmd_push(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let sub = parts.next().unwrap_or("状态");
    let active = effective_targets(cfg);
    let mut disabled = load_disabled(ctx).await;
    match sub {
        "添加" | "add" => {
            let first = parts.next().unwrap_or("");
            let (kind, value) = if matches!(first, "群" | "私聊" | "user" | "private") {
                (Some(first), parts.next().unwrap_or(""))
            } else {
                (None, first)
            };
            let target = match parse_push_target_with_kind(cfg, kind, value) {
                Ok(t) => t,
                Err(_) => return "用法：ai推送 添加 [群|私聊] <ID>，或直接写 red:group:群号 / wechat:private:ID".into(),
            };
            let plat = default_platform(cfg);
            let mut list: Vec<Value> = cfg
                .get("targets")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut keys: Vec<String> = list
                .iter()
                .filter_map(|v| parse_smart_value(v, &plat, "group").ok().map(|t| t.key()))
                .collect();
            if !keys.contains(&target.key()) {
                list.push(Value::String(target.key()));
                keys.push(target.key());
            }
            if let Err(e) = self_config_patch(ctx, json!({"targets": list})).await {
                return format!("添加目标失败：{e}");
            }
            let new_cfg = ctx.config();
            ensure_schedules(ctx, &new_cfg).await;
            return format!(
                "已添加推送目标 {}，当前共 {} 个目标（已写入配置 targets）。",
                target.key(),
                effective_targets(&new_cfg).len()
            );
        }
        "删除" | "del" | "remove" => {
            let first = parts.next().unwrap_or("");
            let (kind, value) = if matches!(first, "群" | "私聊" | "user" | "private") {
                (Some(first), parts.next().unwrap_or(""))
            } else {
                (None, first)
            };
            let target = match parse_push_target_with_kind(cfg, kind, value) {
                Ok(t) => t,
                Err(_) => return "用法：ai推送 删除 <目标>".into(),
            };
            let plat = default_platform(cfg);
            let orig_t = cfg
                .get("targets")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let new_t: Vec<Value> = orig_t
                .iter()
                .filter(|v| {
                    parse_smart_value(v, &plat, "group")
                        .map(|t| t.key() != target.key() && t.channel_id != target.channel_id)
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            let orig_g = cfg_list(cfg, "groups");
            let new_g: Vec<String> = orig_g
                .iter()
                .filter(|s| {
                    parse_smart_target(s, &plat, "group")
                        .map(|t| {
                            !(target.kind == "group" && t.key() == target.key())
                                && s.as_str() != target.channel_id
                        })
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            let orig_u = cfg_list(cfg, "private_users");
            let new_u: Vec<String> = orig_u
                .iter()
                .filter(|s| {
                    parse_smart_target(s, &plat, "private")
                        .map(|t| {
                            !(target.kind == "private" && t.key() == target.key())
                                && s.as_str() != target.channel_id
                        })
                        .unwrap_or(true)
                })
                .cloned()
                .collect();
            let changed = new_t.len() != orig_t.len()
                || new_g.len() != orig_g.len()
                || new_u.len() != orig_u.len();
            if changed {
                if let Err(e) = self_config_patch(
                    ctx,
                    json!({"targets": new_t, "groups": new_g, "private_users": new_u}),
                )
                .await
                {
                    return format!("删除目标失败：{e}");
                }
            }
            let new_cfg = ctx.config();
            ensure_schedules(ctx, &new_cfg).await;
            if changed {
                return format!(
                    "已删除推送目标 {}（剩余 {} 个目标）。",
                    target.key(),
                    effective_targets(&new_cfg).len()
                );
            }
            return format!("配置中未找到目标 {}，当前目标列表未变化。", target.key());
        }
        "开启" | "on" => {
            let target = resolve_push_target(cfg, &mut parts, current);
            let key = target_base_key(&target);
            let legacy = target.legacy_key();
            disabled.retain(|t| t != &key && t != &legacy && t != &target.key());
            let _ = ctx.kv_set("disabled_targets", json!(disabled)).await;
            return format!("已开启 {} 的推送。", key);
        }
        "关闭" | "off" => {
            let target = resolve_push_target(cfg, &mut parts, current);
            let key = target_base_key(&target);
            let legacy = target.legacy_key();
            disabled.retain(|t| t != &key && t != &legacy && t != &target.key());
            disabled.push(key.clone());
            let _ = ctx.kv_set("disabled_targets", json!(disabled)).await;
            return format!("已关闭 {key} 的推送（配置与去重记忆保留）。");
        }
        "重置" | "reset" => {
            let _ = ctx.kv_del("prefs").await;
            let _ = ctx.kv_del("disabled_targets").await;
            return "已重置各目标的实时、分类、静默与启停设置。".into();
        }
        _ => {}
    }
    let prefs = load_prefs(ctx).await;
    let seen_count = ctx
        .kv_get("seen")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_object().map(|o| o.len()))
        .unwrap_or(0);
    let mut out = format!(
        "AI 资讯推送 · AIHOT {}\n目标 {} 个",
        if aihot_enabled(cfg) {
            "已开启"
        } else {
            "未启用"
        },
        active.len()
    );
    if !disabled.is_empty() {
        out.push_str(&format!("（停推 {} 个）", disabled.len()));
    }
    out.push_str(&format!(
        "\n去重记忆 {} 条 · 轮询间隔 {}s",
        seen_count,
        poll_seconds(cfg)
    ));
    for target in active.iter().take(30) {
        let is_disabled = target_disabled(&disabled, target);
        let state = if is_disabled { "关" } else { "开" };
        let p = merged_pref(cfg, &prefs, target);
        let mode = eff_mode(&p, cfg);
        let cat = eff_category(&p, cfg);
        let cat_label = if cat.is_empty() {
            "全部".to_string()
        } else {
            category_label(&cat).to_string()
        };
        let rt_on = p.get("realtime").and_then(Value::as_bool).unwrap_or(true);
        let mark = if target_base_key(target) == target_base_key(&current) {
            " ← 当前"
        } else {
            ""
        };
        out.push_str(&format!(
            "\n· {} [总:{} 实时:{} 池:{} 类:{}]",
            target.key(),
            state,
            if rt_on { "开" } else { "关" },
            mode,
            cat_label
        ));
        out.push_str(mark);
    }
    out.chars().take(3000).collect()
}

async fn cmd_realtime(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let sub = parts.next().unwrap_or("状态");
    if matches!(sub, "模式" | "mode") {
        let mw = parts.next().unwrap_or("");
        let mode = match mw {
            "全部" | "all" => "all",
            "精选" | "selected" => "selected",
            _ => return "用法：ai实时 模式 精选|全部 [目标]".into(),
        };
        let target = resolve_push_target(cfg, &mut parts, current);
        set_pref(ctx, &target, "mode", Some(json!(mode))).await;
        return format!(
            "{} 实时池已切换为 {}。",
            target.key(),
            if mode == "all" { "全部" } else { "精选" }
        );
    }
    let target = resolve_push_target(cfg, &mut parts, current);
    match sub {
        "开启" | "on" => {
            set_pref(ctx, &target, "realtime", Some(json!(true))).await;
            format!("{} 已开启实时快报。", target.key())
        }
        "关闭" | "off" => {
            set_pref(ctx, &target, "realtime", Some(json!(false))).await;
            format!("{} 已关闭实时快报。", target.key())
        }
        "状态" | "status" => {
            let prefs = load_prefs(ctx).await;
            let p = merged_pref(cfg, &prefs, &target);
            let rt = p.get("realtime").and_then(Value::as_bool).unwrap_or(true);
            let (qs, qe) = eff_quiet(&p, cfg);
            format!(
                "{} 实时快报：{}{}\n池：{} · 分类：{}\n静默：{}",
                target.key(),
                if rt { "开启" } else { "关闭" },
                if in_quiet_range(&qs, &qe) {
                    "（静默中）"
                } else {
                    ""
                },
                eff_mode(&p, cfg),
                if eff_category(&p, cfg).is_empty() {
                    "全部".into()
                } else {
                    category_label(&eff_category(&p, cfg)).to_string()
                },
                if qs.is_empty() || qe.is_empty() {
                    "无".into()
                } else {
                    format!("{qs}-{qe}")
                }
            )
        }
        _ => "用法：ai实时 开启|关闭 [目标] · ai实时 模式 精选|全部 · ai实时 状态 [目标]".into(),
    }
}

async fn cmd_category(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let word = parts.next().unwrap_or("");
    let target = resolve_push_target(cfg, &mut parts, current);
    if word.is_empty() {
        let prefs = load_prefs(ctx).await;
        let cat = eff_category(&merged_pref(cfg, &prefs, &target), cfg);
        return format!(
            "{} 当前分类：{}",
            target.key(),
            if cat.is_empty() {
                "全部".into()
            } else {
                category_label(&cat).to_string()
            }
        );
    }
    if word == "默认" {
        set_pref(ctx, &target, "category", None).await;
        return format!("{} 分类恢复默认。", target.key());
    }
    if word == "全部" || word == "all" {
        set_pref(ctx, &target, "category", Some(json!("all"))).await;
        return format!("{} 分类不限。", target.key());
    }
    match parse_category_slug(word) {
        Some(slug) => {
            set_pref(ctx, &target, "category", Some(json!(slug))).await;
            format!("{} 分类设为 {}。", target.key(), category_label(slug))
        }
        None => format!("未知分类「{word}」，可用模型、产品、行业、论文、教程、观点、全部、默认。"),
    }
}

async fn cmd_quiet(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let word = parts.next().unwrap_or("");
    let target = resolve_push_target(cfg, &mut parts, current);
    if word == "关闭" || word == "默认" || word.is_empty() {
        set_pref(ctx, &target, "quiet_start", None).await;
        set_pref(ctx, &target, "quiet_end", None).await;
        return format!("{} 静默时段已清除。", target.key());
    }
    if let Some((a, b)) = word.split_once('-') {
        if let (Some((ah, am, _)), Some((bh, bm, _))) = (parse_hms(a), parse_hms(b)) {
            let sa = format!("{ah:02}:{am:02}");
            let sb = format!("{bh:02}:{bm:02}");
            set_pref(ctx, &target, "quiet_start", Some(json!(sa))).await;
            set_pref(ctx, &target, "quiet_end", Some(json!(sb))).await;
            return format!("{} 静默时段 {sa}-{sb}。", target.key());
        }
    }
    "用法：ai静默 HH:MM-HH:MM | 关闭 | 默认".into()
}

// ===================== 插件入口 =====================

struct AiNews;

async fn dispatch_schedule_job(ctx: &PluginContext, cfg: &Value, job: &JobEnvelope) -> Value {
    let phase = job
        .payload
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or("");
    match phase {
        "digest" | "watch" | "slots" => {
            let target_raw = job
                .payload
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("");
            let targets = effective_targets(cfg);
            let Some(target) = targets
                .iter()
                .find(|t| t.key() == target_raw || t.legacy_key() == target_raw)
                .cloned()
            else {
                return json!({"ok": true, "skipped": "target_unconfigured"});
            };
            let disabled = load_disabled(ctx).await;
            if target_disabled(&disabled, &target) {
                return json!({"ok": true, "skipped": "target_disabled"});
            }
            if phase == "digest" {
                match digest_rss(ctx, cfg, &target).await {
                    Ok(n) => json!({"ok": true, "sent": n}),
                    Err(e) => {
                        ctx.log(
                            "warn",
                            &format!(
                                "RSS digest failed: {}",
                                e.chars().take(120).collect::<String>()
                            ),
                        );
                        json!({"ok": false})
                    }
                }
            } else if phase == "watch" {
                if cfg_bool(cfg, "realtime_enabled", true) {
                    match poll_aihot(ctx, cfg, &target).await {
                        Ok(n) => json!({"ok": true, "sent": n}),
                        Err(e) => {
                            let safe = e.chars().take(120).collect::<String>();
                            let _ = ctx.kv_set("last_error", json!(safe.clone())).await;
                            ctx.log(
                                "warn",
                                &format!("poll failed for {}: {}", target.masked(), safe),
                            );
                            json!({"ok": false})
                        }
                    }
                } else {
                    json!({"ok": true, "skipped": "realtime_disabled"})
                }
            } else {
                run_slots(ctx, cfg, &target).await;
                json!({"ok": true})
            }
        }
        "resets" => check_resets(ctx, cfg).await,
        _ => json!({"ok": true}),
    }
}

#[async_trait::async_trait]
impl Plugin for AiNews {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("ai_news manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        // 注意：on_init 内不可同步调 self_config_update（宿主 update_plugin_config 会等 worker config_update，
        // 而 worker 仍在等 on_init 返回，形成自锁超时）；改交后台 job 在 init 完成后迁移，失败保留 KV 下次重试。
        let has_custom = ctx
            .kv_get("custom_targets")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_array().map(|a| !a.is_empty()))
            .unwrap_or(false);
        if has_custom {
            let opts = json!({"max_attempts": 3, "deadline_ms": 60_000, "op_key": "migrate-custom-targets", "priority": 20});
            if let Err(e) = ctx.submit_job("migrate_cfg", json!({}), opts).await {
                ctx.log(
                    "warn",
                    &format!("submit custom_targets migration job failed: {}", e.code),
                );
            }
        }
        let cfg = ctx.config();
        ensure_schedules(ctx, &cfg).await;
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            let phase = event
                .payload
                .get("phase")
                .and_then(Value::as_str)
                .unwrap_or("digest");
            let tpart = event
                .payload
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("global");
            let opts = json!({
                "max_attempts": 1, "deadline_ms": 180_000, "priority": 5,
                "op_key": format!("tick:{phase}:{tpart}"),
            });
            if let Err(e) = ctx
                .submit_job("schedule", event.payload.clone(), opts)
                .await
            {
                ctx.log("warn", &format!("submit schedule job failed: {}", e.code));
            }
            return EventResult::default();
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }

        if let Some(chunks) = card::extract_reply(ctx, &cfg, &event, &event.text).await {
            for chunk in &chunks {
                if let Err(e) = ctx.send_text(chunk).await {
                    ctx.log("warn", &format!("card extract reply failed: {}", e.code));
                }
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let Some(cmd) = event.command.as_ref() else {
            return EventResult::default();
        };
        let name = cmd.name.as_str();
        if !name.starts_with("ai") {
            return EventResult::default();
        }
        let args = cmd.args.trim();
        let needs_aihot = matches!(
            name,
            "ai资讯"
                | "ai新闻"
                | "ai搜索"
                | "ai热点"
                | "ai日报"
                | "ai周报"
                | "ai月报"
                | "ai模型榜"
                | "ai价格榜"
                | "ai重置"
        );

        if needs_aihot && !aihot_enabled(&cfg) {
            let _ = ctx.send_text("AIHOT 未启用：请在「AI 资讯」配置中开启「启用 AIHOT 资讯源」（aihot_enabled）后再使用。").await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if name == "ai搜索" && args.is_empty() {
            let _ = ctx
                .send_text("用法：ai搜索 <关键词>，例如：!ai搜索 推理模型")
                .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if name == "ai重置" && reset_providers(args).is_empty() {
            let _ = ctx
                .send_text(
                    "用法：ai重置 [Codex|Claude|Antigravity|Grok Bot|MiniMax]，留空查看全部。",
                )
                .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }

        if needs_aihot {
            let target = event_current_target(&cfg, &event);
            let payload = json!({
                "cmd": name, "args": args, "target": target_to_json(&target),
                "reply_to": if event.message_id.is_empty() { Value::Null } else { json!(event.message_id) },
            });
            let msg_key = if event.message_id.is_empty() {
                unique_op_id("m")
            } else {
                event.message_id.clone()
            };
            let opts = json!({"max_attempts": 1, "deadline_ms": 180_000, "priority": 10, "op_key": format!("manual:{msg_key}")});
            if let Err(e) = ctx.submit_job("manual", payload, opts).await {
                ctx.log("error", &format!("submit manual job failed: {}", e.code));
                let _ = ctx.send_text("资讯任务提交失败，请稍后重试。").await;
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }

        let current = event_current_target(&cfg, &event);
        let reply = match name {
            "ai推送" => cmd_push(ctx, &cfg, args, &current).await,
            "ai实时" => cmd_realtime(ctx, &cfg, args, &current).await,
            "ai分类" => cmd_category(ctx, &cfg, args, &current).await,
            "ai静默" => cmd_quiet(ctx, &cfg, args, &current).await,
            _ => return EventResult::default(),
        };
        if let Err(e) = ctx.send_text(&reply).await {
            ctx.log("warn", &format!("command status reply failed: {}", e.code));
        }
        EventResult {
            action: EventAction::Consume,
            rewrite_text: None,
        }
    }

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {
        let cfg = ctx.config();
        match job.kind.as_str() {
            "manual" => {
                let cmd = job.payload.get("cmd").and_then(Value::as_str).unwrap_or("");
                let args = job
                    .payload
                    .get("args")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let target: Target =
                    serde_json::from_value(job.payload.get("target").cloned().unwrap_or(json!({})))
                        .map_err(|e| ProtoError::new("bad_params", e.to_string()))?;
                let reply_to = job
                    .payload
                    .get("reply_to")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                match handle_manual_command(ctx, &cfg, cmd, args, &target, reply_to).await {
                    Ok(()) => Ok(json!({"ok": true})),
                    Err(msg) => {
                        ctx.log(
                            "warn",
                            &format!(
                                "manual command failed for {}: {}",
                                target.masked(),
                                msg.chars().take(100).collect::<String>()
                            ),
                        );
                        let short: String = msg.chars().take(400).collect();
                        let _ = card::send_text_target(
                            ctx,
                            &target,
                            &short,
                            reply_to,
                            &unique_op_id("cmd_err"),
                        )
                        .await;
                        Ok(json!({"ok": false, "error": short}))
                    }
                }
            }
            "schedule" => {
                if !cfg_bool(&cfg, "enabled", true) {
                    return Ok(json!({"ok": true, "skipped": "disabled"}));
                }
                Ok(dispatch_schedule_job(ctx, &cfg, &job).await)
            }
            "migrate_cfg" => migrate_custom_targets_job(ctx).await,
            other => Err(ProtoError::new(
                "unsupported",
                format!("unknown job kind {other}"),
            )),
        }
    }

    async fn on_config_changed(&self, ctx: &PluginContext, config: Value) {
        ensure_schedules(ctx, &config).await;
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "news_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let targets: Vec<String> = effective_targets(&cfg).iter().map(Target::key).collect();
        let disabled = load_disabled(ctx).await;
        let prefs = ctx
            .kv_get("prefs")
            .await
            .ok()
            .flatten()
            .unwrap_or(json!({}));
        let seen = ctx
            .kv_get("seen")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_object().map(|o| o.len()))
            .unwrap_or(0);
        let recent = ctx
            .kv_get("recent_sent")
            .await
            .ok()
            .flatten()
            .unwrap_or(json!([]));
        Ok(json!({
            "targets": targets, "disabled": disabled, "disabled_targets": disabled, "prefs": prefs,
            "group_preferences": cfg.get("group_preferences").cloned().unwrap_or(json!({})),
            "feeds": cfg_list(&cfg, "feeds"), "platform": default_platform(&cfg),
            "aihot_base": cfg_str(&cfg, "aihot_base", "https://aihot.news"),
            "aihot_enabled": aihot_enabled(&cfg),
            "seen_count": seen, "poll_seconds": poll_seconds(&cfg),
            "last_poll": ctx.kv_get("last_poll").await.ok().flatten().unwrap_or(json!(0)),
            "last_error": ctx.kv_get("last_error").await.ok().flatten().unwrap_or(json!("")),
            "backoff_left": backoff_left(ctx).await, "recent_items": recent
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "news_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        let cfg = ctx.config();
        let targets = effective_targets(&cfg);
        let disabled = load_disabled(ctx).await;
        match action {
            "reset_seen" => {
                let _ = ctx.kv_del("seen").await;
                Ok(json!({"ok": true, "cleared": "seen"}))
            }
            "poll_now" => {
                if !aihot_enabled(&cfg) {
                    return Ok(
                        json!({"ok": false, "new_items": 0, "sent": 0, "errors": ["AIHOT 未启用"], "skipped": "aihot_disabled"}),
                    );
                }
                let list: Vec<Target> = targets
                    .into_iter()
                    .filter(|t| !target_disabled(&disabled, t))
                    .collect();
                let mut total = 0usize;
                let mut ok_targets = 0usize;
                let mut errors = Vec::new();
                let mut pace_budget = 6_000u64;
                for (i, target) in list.iter().enumerate() {
                    pace_between_targets(&cfg, i, list.len(), &mut pace_budget).await;
                    match poll_aihot(ctx, &cfg, target).await {
                        Ok(n) => {
                            total += n;
                            ok_targets += 1;
                        }
                        Err(e) => {
                            ctx.log(
                                "warn",
                                &format!(
                                    "poll skipped for {}: {}",
                                    target.masked(),
                                    e.chars().take(80).collect::<String>()
                                ),
                            );
                            let msg = if e.contains("target ") {
                                e
                            } else {
                                format!(
                                    "{}: {}",
                                    target.masked(),
                                    e.chars().take(80).collect::<String>()
                                )
                            };
                            errors.push(msg);
                        }
                    }
                }
                Ok(
                    json!({"ok": errors.is_empty(), "new_items": total, "sent": total, "ok_targets": ok_targets, "failed_targets": errors.len(), "errors": errors}),
                )
            }
            "digest" | "digest_now" => {
                let list: Vec<Target> = targets
                    .into_iter()
                    .filter(|t| !target_disabled(&disabled, t))
                    .collect();
                let mut sent = 0usize;
                let mut ok_targets = 0usize;
                let mut errors = Vec::new();
                let mut pace_budget = 6_000u64;
                let has_feeds = !cfg_list(&cfg, "feeds").is_empty();
                let title = cfg_str(&cfg, "title", "AI 资讯");
                for (i, target) in list.iter().enumerate() {
                    pace_between_targets(&cfg, i, list.len(), &mut pace_budget).await;
                    if has_feeds {
                        match digest_rss(ctx, &cfg, target).await {
                            Ok(n) => {
                                sent += n;
                                ok_targets += 1;
                            }
                            Err(e) => {
                                errors.push(format!("{}: {e}", target.masked()));
                            }
                        }
                    } else {
                        let window = cfg_str(&cfg, "window", "24h");
                        let cat = normalize_category(&cfg_str(&cfg, "category", ""));
                        let max_items = cfg_u64(&cfg, "max_items", 5).clamp(1, 50) as usize;
                        let fetch_n = (max_items as u64)
                            .max(cfg_u64(&cfg, "limit", 10))
                            .clamp(1, 50);
                        match fetch_items(ctx, &cfg, "selected", &window, &cat, "", fetch_n, false)
                            .await
                        {
                            Ok(Some(items)) => {
                                let chosen: Vec<Item> = items.into_iter().take(max_items).collect();
                                if chosen.is_empty() {
                                    ok_targets += 1;
                                    continue;
                                }
                                let op_id = batch_op_id("manual", target, &chosen);
                                match deliver_items_payload(
                                    ctx,
                                    &cfg,
                                    "AI 资讯",
                                    "AI NEWS",
                                    &title,
                                    &chosen,
                                    target,
                                    None,
                                    &op_id,
                                    "AIHOT · aihot.news",
                                )
                                .await
                                {
                                    Ok(_) => {
                                        sent += chosen.len();
                                        ok_targets += 1;
                                    }
                                    Err(e) => {
                                        ctx.log(
                                            "warn",
                                            &format!(
                                                "digest skipped for {}: {}",
                                                target.masked(),
                                                e.code
                                            ),
                                        );
                                        errors.push(format!("{}: {}", target.masked(), e.code));
                                    }
                                }
                            }
                            Ok(None) => {
                                ok_targets += 1;
                            }
                            Err(_) => errors.push(format!("{}: fetch_failed", target.masked())),
                        }
                    }
                }
                Ok(
                    json!({"ok": errors.is_empty(), "sent": sent, "ok_targets": ok_targets, "failed_targets": errors.len(), "errors": errors}),
                )
            }
            "run_slot_now" => {
                if !aihot_enabled(&cfg) {
                    return Ok(
                        json!({"ok": false, "sent": 0, "errors": ["AIHOT 未启用"], "skipped": "aihot_disabled"}),
                    );
                }
                let slot_raw = params
                    .get("slot")
                    .and_then(Value::as_str)
                    .unwrap_or("daily")
                    .trim();
                let (kind, slot_name): (&str, String) = match slot_raw {
                    "daily" => ("daily", "daily".into()),
                    "weekly" => ("weekly", "weekly".into()),
                    "monthly" => ("monthly", "monthly".into()),
                    "hot" | "hot_topics" => ("hot", "hot".into()),
                    "brief" => (
                        "brief",
                        format!("brief-now-{}", RUN_SEQ.fetch_add(1, Ordering::Relaxed)),
                    ),
                    s if s.starts_with("brief-") => {
                        let rest = &s[6..];
                        match parse_hms(rest) {
                            Some(hms) => ("brief", brief_slot_name(hms)),
                            None => ("brief", format!("brief-{rest}")),
                        }
                    }
                    other => {
                        return Ok(
                            json!({"ok": false, "sent": 0, "errors": [format!("未知定时档：{other}（可选 daily/weekly/monthly/hot/brief）")]}),
                        );
                    }
                };
                let explicit_target: Option<Target> = if let Some(t) =
                    params.get("target").filter(|v| !v.is_null())
                {
                    if let Some(s) = t.as_str().filter(|s| !s.trim().is_empty()) {
                        match parse_smart_target(s, &default_platform(&cfg), "group") {
                            Ok(t) => Some(t),
                            Err(e) => return Ok(json!({"ok": false, "sent": 0, "errors": [e]})),
                        }
                    } else {
                        match parse_smart_value(t, &default_platform(&cfg), "group") {
                            Ok(t) => Some(t),
                            Err(e) => return Ok(json!({"ok": false, "sent": 0, "errors": [e]})),
                        }
                    }
                } else {
                    None
                };
                let list: Vec<Target> = match explicit_target {
                    Some(t) => vec![t],
                    None => targets
                        .into_iter()
                        .filter(|t| !target_disabled(&disabled, t))
                        .collect(),
                };
                if list.is_empty() {
                    return Ok(
                        json!({"ok": false, "sent": 0, "errors": ["没有可用推送目标，请先在配置 targets 中添加目标，或在 params.target 指定目标"]}),
                    );
                }
                let mut sent = 0usize;
                let mut ok_targets = 0usize;
                let mut errors = Vec::new();
                let mut notes = Vec::new();
                let mut pace_budget = 8_000u64;
                for (i, target) in list.iter().enumerate() {
                    pace_between_targets(&cfg, i, list.len(), &mut pace_budget).await;
                    match execute_slot(ctx, &cfg, target, kind, &slot_name, true).await {
                        SlotExec::Sent(n) => {
                            sent += n;
                            ok_targets += 1;
                        }
                        SlotExec::MarkDone => {
                            ok_targets += 1;
                            notes.push(format!("{}: 当前无可推新内容", target.masked()));
                        }
                        SlotExec::RetryLater => {
                            errors.push(format!("{}: 生成或发送失败", target.masked()));
                        }
                    }
                }
                Ok(
                    json!({"ok": errors.is_empty(), "sent": sent, "ok_targets": ok_targets, "failed_targets": errors.len(), "errors": errors, "notes": notes}),
                )
            }
            other => Err(ProtoError::new(
                "unknown_action",
                format!("unknown action {other}"),
            )),
        }
    }

    async fn on_service(
        &self,
        ctx: &PluginContext,
        service: &str,
        method: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if service != "news.items" {
            return Err(ProtoError::new("unsupported", "unknown service"));
        }
        match method {
            "latest" => {
                let items = ctx
                    .kv_get("latest_items")
                    .await
                    .ok()
                    .flatten()
                    .unwrap_or(json!([]));
                Ok(json!({"items": items}))
            }
            "refresh" => {
                let cfg = ctx.config();
                let window = cfg_str(&cfg, "window", "24h");
                let cat = normalize_category(&cfg_str(&cfg, "category", ""));
                let limit = cfg_u64(&cfg, "limit", 10).clamp(1, 50);
                match fetch_items(ctx, &cfg, "selected", &window, &cat, "", limit, false).await {
                    Ok(Some(items)) => {
                        let latest: Vec<Value> = items.iter().take(12).map(|it| json!({"title": it.title, "link": it.link, "source": it.source, "published_at": it.published_at})).collect();
                        let _ = ctx
                            .kv_set("latest_items", Value::Array(latest.clone()))
                            .await;
                        Ok(json!({"items": latest}))
                    }
                    Ok(None) => Ok(json!({"items": []})),
                    Err(e) => Err(ProtoError::new("http", e)),
                }
            }
            other => Err(ProtoError::new(
                "unsupported",
                format!("unknown method {other}"),
            )),
        }
    }
}

fn main() {
    acumen_sdk::run(AiNews);
}
