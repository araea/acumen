#![allow(clippy::too_many_arguments)]
mod aihot;
mod board;
mod card;
mod cfg;
mod freetokens;
mod research;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{
    EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext, Target,
    configured_prefixes,
};
use aihot::*;
use chrono::{Datelike, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use board::BoardTable;
use cfg::*;

static RUN_SEQ: AtomicU64 = AtomicU64::new(1);

const PROVIDERS: [(&str, &str); 5] = [
    ("codex", "Codex"),
    ("claude", "Claude"),
    ("antigravity", "Antigravity"),
    ("grok-bot", "Grok Bot"),
    ("minimax", "MiniMax"),
];

/// 返回当前宿主的主指令前缀，所有运行时用法提示都从这里取值。
///
/// 插件事件已经由宿主解析成不带前缀的命令名，但错误提示和空参数提示
/// 仍然会回到用户界面。把前缀集中在这里，避免设置页改完后提示还留着旧的 `!`。
fn command_prefix(ctx: &PluginContext) -> String {
    configured_prefixes(ctx)
        .into_iter()
        .next()
        .unwrap_or_else(|| "/".to_string())
}

fn command_ref(ctx: &PluginContext, name: &str) -> String {
    format!("{}{name}", command_prefix(ctx))
}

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
    if let Some(gp) = cfg.get("group_preferences").and_then(Value::as_object)
        && let Some(Value::Object(obj)) = lookup_target_entry(gp, target)
    {
        for (k, v) in obj {
            out.insert(k.clone(), v.clone());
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
    out.sort_by_key(|a| a.key());
    out.dedup_by(|a, b| a.key() == b.key());
    out
}

fn event_current_target(event: &EventEnvelope) -> Target {
    let platform = if event.platform.trim().is_empty() {
        event
            .login_id
            .split_once(':')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default()
    } else {
        event.platform.trim().to_ascii_lowercase()
    };
    let is_group = event
        .group_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let peer = if let Some(group) = event
        .group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        group.to_string()
    } else if !event.channel_id.trim().is_empty() {
        event.channel_id.trim().to_string()
    } else {
        event.user_id.trim().to_string()
    };
    let kind = if is_group { "group" } else { "private" };
    let mut target = Target::new(&platform, kind, &peer).unwrap_or(Target {
        platform: platform.clone(),
        login_id: String::new(),
        kind: kind.into(),
        channel_id: strip_peer(&peer),
    });
    if !event.login_id.trim().is_empty() {
        target = target.with_login(event.login_id.trim());
    }
    target
}

// ===================== 去重记忆 =====================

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
    if seen.len() > 6000 {
        let mut keyed: Vec<(i64, String)> = seen
            .iter()
            .map(|(k, v)| (v.as_i64().unwrap_or(0), k.clone()))
            .collect();
        keyed.sort_by_key(|(ts, _)| *ts);
        let drop_n = seen.len() - 6000;
        for (_, k) in keyed.into_iter().take(drop_n) {
            seen.remove(&k);
        }
    }
    let _ = ctx
        .kv_set("seen", Value::Object(std::mem::take(seen)))
        .await;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SeenTitle {
    k: String,
    at: i64,
}

async fn load_seen_titles(
    ctx: &PluginContext,
    dedupe_days: i64,
) -> HashMap<String, Vec<SeenTitle>> {
    let mut map: HashMap<String, Vec<SeenTitle>> = ctx
        .kv_get("seen_titles")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let cutoff = now_secs() - dedupe_days.clamp(1, 90) * 86400;
    for list in map.values_mut() {
        list.retain(|t| t.at >= cutoff);
        if list.len() > 400 {
            let drop_n = list.len() - 400;
            list.drain(0..drop_n);
        }
    }
    map.retain(|_, v| !v.is_empty());
    map
}

async fn store_seen_titles(ctx: &PluginContext, map: &mut HashMap<String, Vec<SeenTitle>>) {
    for list in map.values_mut() {
        if list.len() > 400 {
            let drop_n = list.len() - 400;
            list.drain(0..drop_n);
        }
    }
    let _ = ctx.kv_set("seen_titles", json!(map)).await;
}

fn fold_enabled(cfg: &Value) -> bool {
    cfg_bool(cfg, "fold_same_event", true)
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

/// 多目标发送间隔：消耗 `budget_ms`，返回是否仍有预算。
async fn pace_step(cfg: &Value, budget_ms: &mut u64) -> bool {
    if *budget_ms == 0 {
        return false;
    }
    let ms = pace_interval_ms(cfg).min(*budget_ms);
    if ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        *budget_ms = budget_ms.saturating_sub(ms);
    }
    true
}

// ===================== 定时任务登记（全局单 tick） =====================

fn anchor_slot(target: &Target) -> String {
    let key = format!("{}|{}", target.platform, target.login_id);
    target_slot(&key)
}

async fn ensure_schedules(ctx: &PluginContext, cfg: &Value) {
    let enabled = cfg_bool(cfg, "enabled", true);
    let aihot = aihot_enabled(cfg);
    let schedule_on = cfg_bool(cfg, "schedule_enabled", true);
    let realtime_on = cfg_bool(cfg, "realtime_enabled", true);
    let resets_on = cfg_bool(cfg, "resets_enabled", true);
    let feeds = cfg_list(cfg, "feeds");
    let all_targets = effective_targets(cfg);
    let disabled_now = load_disabled(ctx).await;
    let active_targets: Vec<Target> = all_targets
        .iter()
        .filter(|t| !target_disabled(&disabled_now, t))
        .cloned()
        .collect();

    // 兼容 1.3.x：取消旧的逐目标任务（watch-* / slots-* / digest-* / resets-tick）
    let mut legacy_keys: Vec<String> = ctx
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
    for t in &all_targets {
        let k = t.key();
        if !legacy_keys.contains(&k) {
            legacy_keys.push(k);
        }
    }
    for key in &legacy_keys {
        let slot = target_slot(key);
        let _ = ctx.schedule_cancel(&format!("watch-{slot}")).await;
        let _ = ctx.schedule_cancel(&format!("slots-{slot}")).await;
        let _ = ctx.schedule_cancel(&format!("digest-{slot}")).await;
    }
    let _ = ctx.schedule_cancel("resets-tick").await;

    // 全局 tick：按「平台 + 登录账号」锚点登记，每个锚点一条；KV last_tick 去重保证每分钟只执行一次
    let mut anchors: Vec<(String, Target)> = Vec::new();
    let mut seen_anchor: HashSet<String> = HashSet::new();
    for t in &active_targets {
        let slot = anchor_slot(t);
        if seen_anchor.insert(slot.clone()) {
            anchors.push((slot, t.clone()));
        }
    }
    let want_tick =
        enabled && aihot && !anchors.is_empty() && (realtime_on || schedule_on || resets_on);
    let want_digest = enabled && !feeds.is_empty() && !anchors.is_empty();
    let interval = cfg_u64(cfg, "interval_seconds", 3600).max(30);

    let mut tick_slots: Vec<String> = Vec::new();
    let mut digest_slots: Vec<String> = Vec::new();
    for (slot, target) in &anchors {
        if want_tick {
            if let Err(e) = ctx
                .schedule_set_target(
                    &format!("tick-{slot}"),
                    60,
                    target,
                    json!({"phase": "tick"}),
                )
                .await
            {
                ctx.log(
                    "warn",
                    &format!("register tick failed for {}: {}", target.masked(), e.code),
                );
            } else {
                tick_slots.push(slot.clone());
            }
        } else {
            let _ = ctx.schedule_cancel(&format!("tick-{slot}")).await;
        }
        if want_digest {
            if let Err(e) = ctx
                .schedule_set_target(
                    &format!("digest-{slot}"),
                    interval,
                    target,
                    json!({"phase": "digest"}),
                )
                .await
            {
                ctx.log(
                    "warn",
                    &format!("register digest failed for {}: {}", target.masked(), e.code),
                );
            } else {
                digest_slots.push(slot.clone());
            }
        } else {
            let _ = ctx.schedule_cancel(&format!("digest-{slot}")).await;
        }
    }

    // 取消已不存在的锚点任务
    let old_ticks: Vec<String> = ctx
        .kv_get("scheduled_tick_slots")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    for slot in old_ticks {
        if !tick_slots.contains(&slot) {
            let _ = ctx.schedule_cancel(&format!("tick-{slot}")).await;
        }
    }
    let old_digests: Vec<String> = ctx
        .kv_get("scheduled_digest_slots")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    for slot in old_digests {
        if !digest_slots.contains(&slot) {
            let _ = ctx.schedule_cancel(&format!("digest-{slot}")).await;
        }
    }
    let _ = ctx.kv_set("scheduled_tick_slots", json!(tick_slots)).await;
    let _ = ctx
        .kv_set("scheduled_digest_slots", json!(digest_slots))
        .await;
    let current_keys: Vec<String> = all_targets.iter().map(Target::key).collect();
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

// ===================== 抓取与投递 =====================

async fn fetch_items_shared(
    ctx: &PluginContext,
    cfg: &Value,
    mode: &str,
    window: &str,
    category: &str,
    query: &str,
    limit: u64,
    conditional: bool,
    manual: bool,
) -> Result<Option<Vec<Item>>, String> {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let limit = limit.clamp(1, 100);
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
    let fetched = if manual {
        get_json_manual(ctx, cfg, &base, &path, Some("items"), conditional).await?
    } else {
        get_json(ctx, cfg, &base, &path, Some("items"), conditional).await?
    };
    match fetched {
        None => Ok(None),
        Some(value) => {
            let items = parse_items_value(&value);
            let items = if fold_enabled(cfg) {
                fold_items(items)
            } else {
                items
            };
            Ok(Some(items))
        }
    }
}

async fn update_latest_items(ctx: &PluginContext, items: &[Item]) {
    let latest: Vec<Value> = items
        .iter()
        .take(12)
        .map(|it| {
            json!({
                "id": it.id, "title": it.title, "link": it.link, "original": it.original,
                "source": it.source, "category": it.category, "score": it.score,
                "published_at": it.published_at,
            })
        })
        .collect();
    let _ = ctx.kv_set("latest_items", Value::Array(latest)).await;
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
                    &format!(
                        "news card sent {} ({}{})",
                        target.masked(),
                        out.pages_sent,
                        if out.complete {
                            ""
                        } else {
                            "，部分页失败"
                        }
                    ),
                );
                if out.complete {
                    return Ok(items.len());
                }
                return Ok((out.pages_sent * card_max_items(cfg)).min(items.len()));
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
                if is_target_error(&e) || e.code == "card_partial" {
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
    let head_title = format!("{} {}", report.label, report.key);
    if !report.lead.is_empty() && !lead_is_redundant(&report.lead, &groups) {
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
                if is_target_error(&e) || e.code == "card_partial" {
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

// ===================== 实时轮询（单次抓取 + 多目标扇出） =====================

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

struct TargetPlan {
    target: Target,
    mode: String,
    category: String,
}

async fn poll_all_targets(ctx: &PluginContext, cfg: &Value, manual: bool) -> Result<usize, String> {
    if !aihot_enabled(cfg) {
        return Ok(0);
    }
    let targets = effective_targets(cfg);
    let disabled = load_disabled(ctx).await;
    let prefs = load_prefs(ctx).await;
    let mut plans: Vec<TargetPlan> = Vec::new();
    for t in targets {
        if target_disabled(&disabled, &t) {
            continue;
        }
        let pref = merged_pref(cfg, &prefs, &t);
        if pref.get("realtime").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if realtime_muted(cfg, &t) {
            continue;
        }
        let (qs, qe) = eff_quiet(&pref, cfg);
        if in_quiet_range(&qs, &qe) {
            continue;
        }
        plans.push(TargetPlan {
            mode: eff_mode(&pref, cfg),
            category: eff_category(&pref, cfg),
            target: t,
        });
    }
    if plans.is_empty() {
        return Ok(0);
    }
    let need_selected = plans.iter().any(|p| p.mode == "selected");
    let need_all = plans.iter().any(|p| p.mode == "all");
    let rt_max = cfg_u64(cfg, "realtime_max_items", 30).clamp(1, 200);
    let fetch_limit = limit(cfg).max(rt_max.min(100)).clamp(1, 100);
    let mut pools: HashMap<String, Vec<Item>> = HashMap::new();
    let mut last_err = String::new();
    let mut fetched_any = false;
    for (mode, needed) in [("selected", need_selected), ("all", need_all)] {
        if !needed {
            continue;
        }
        match fetch_items_shared(ctx, cfg, mode, "24h", "", "", fetch_limit, true, manual).await {
            Ok(Some(items)) => {
                fetched_any = true;
                if mode == "selected" || !pools.contains_key("selected") {
                    update_latest_items(ctx, &items).await;
                }
                pools.insert(mode.to_string(), items);
            }
            Ok(None) => {
                fetched_any = true;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!(
                        "poll fetch({mode}) failed: {}",
                        e.chars().take(140).collect::<String>()
                    ),
                );
                last_err = e;
            }
        }
    }
    let _ = ctx.kv_set("last_poll", json!(now_secs())).await;
    if fetched_any {
        let _ = ctx.kv_set("last_error", json!("")).await;
    } else if !last_err.is_empty() {
        let safe: String = last_err.chars().take(160).collect();
        let _ = ctx.kv_set("last_error", json!(safe.clone())).await;
        return Err(safe);
    }
    if pools.is_empty() {
        return Ok(0);
    }

    let mut seen = load_seen(ctx, dedupe_days_val(cfg)).await;
    let mut titles_map = load_seen_titles(ctx, dedupe_days_val(cfg)).await;
    let now = now_secs();
    let max_age_min = cfg_u64(cfg, "realtime_max_age_minutes", 1440);
    let min_items = cfg_u64(cfg, "min_items", 1).clamp(1, 100) as usize;
    let cap = cfg_u64(cfg, "realtime_max_per_hour", 60);
    let fold = fold_enabled(cfg);
    let mut delivered_total = 0usize;
    let mut pace_budget = 45_000u64;
    let mut delivered_any = false;
    let mut seen_dirty = false;

    for plan in &plans {
        let Some(items) = pools.get(&plan.mode) else {
            continue;
        };
        let prefix = seen_prefix(&plan.target);
        let tkey = target_base_key(&plan.target);
        let seen_titles: Vec<String> = titles_map
            .get(&tkey)
            .map(|v| v.iter().map(|x| x.k.clone()).collect())
            .unwrap_or_default();
        let mut fresh: Vec<Item> = Vec::new();
        let mut skipped_keys: Vec<String> = Vec::new();
        for it in items {
            if !plan.category.is_empty() && normalize_category(&it.category) != plan.category {
                continue;
            }
            let key = seen_key(it, true);
            if seen_has(&seen, &prefix, &key) {
                continue;
            }
            if it.published_at > 0 && now - it.published_at > (max_age_min * 60) as i64 {
                skipped_keys.push(key);
                continue;
            }
            if fold && matches_seen_title(&it.title, &seen_titles) {
                skipped_keys.push(key);
                continue;
            }
            fresh.push(it.clone());
        }
        if !skipped_keys.is_empty() {
            for k in &skipped_keys {
                seen_put(&mut seen, &prefix, k, now);
            }
            seen_dirty = true;
        }
        if fresh.is_empty() || fresh.len() < min_items {
            continue;
        }
        let hour_now = now / 3600;
        let hk = hour_bucket_key(&plan.target);
        let hrec = ctx.kv_get(&hk).await.ok().flatten().unwrap_or(json!({}));
        let used = if hrec.get("bucket").and_then(Value::as_i64) == Some(hour_now) {
            hrec.get("count").and_then(Value::as_u64).unwrap_or(0)
        } else {
            0
        };
        if used >= cap {
            continue;
        }
        fresh.truncate((cap - used) as usize);
        fresh.truncate(rt_max as usize);
        if fresh.len() < min_items {
            continue;
        }
        if delivered_any {
            if pace_budget == 0 {
                break;
            }
            if !pace_step(cfg, &mut pace_budget).await {
                break;
            }
        }
        let title = format!("{}速报", cfg_str(cfg, "title", "AI 资讯"));
        let op_id = batch_op_id("brief", &plan.target, &fresh);
        match deliver_items_payload(
            ctx,
            cfg,
            "实时速报",
            "LIVE BRIEF",
            &title,
            &fresh,
            &plan.target,
            None,
            &op_id,
            "AIHOT · aihot.news",
        )
        .await
        {
            Ok(n) => {
                let delivered = n.min(fresh.len());
                delivered_any = true;
                delivered_total += delivered;
                for it in &fresh[..delivered] {
                    seen_put(&mut seen, &prefix, &seen_key(it, true), now);
                    titles_map.entry(tkey.clone()).or_default().push(SeenTitle {
                        k: norm_title(&it.title),
                        at: now,
                    });
                }
                seen_dirty = true;
                let _ = ctx
                    .kv_set(
                        &hk,
                        json!({"bucket": hour_now, "count": used + delivered as u64}),
                    )
                    .await;
                let _ = ctx
                    .kv_set(
                        "recent_sent",
                        json!(
                            fresh
                                .iter()
                                .take(delivered.min(20))
                                .map(|it| json!({"title": it.title, "at": now}))
                                .collect::<Vec<_>>()
                        ),
                    )
                    .await;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!(
                        "poll deliver failed for {}: {}",
                        plan.target.masked(),
                        e.code
                    ),
                );
                if is_target_error(&e) {
                    // 目标不可用：不标记已读，下轮重试
                    continue;
                }
                continue;
            }
        }
    }
    if seen_dirty {
        store_seen(ctx, &mut seen).await;
        store_seen_titles(ctx, &mut titles_map).await;
    }
    Ok(delivered_total)
}

// ===================== RSS 汇总（单次抓取 + 多目标扇出） =====================

async fn digest_rss_all(
    ctx: &PluginContext,
    cfg: &Value,
    only_target: Option<&Target>,
) -> Result<(usize, Vec<String>), String> {
    let feeds = cfg_list(cfg, "feeds");
    if feeds.is_empty() {
        return Ok((0, Vec::new()));
    }
    let mut items: Vec<Item> = Vec::new();
    let mut seen_titles: HashSet<String> = HashSet::new();
    for feed in &feeds {
        match fetch_feed(ctx, cfg, feed).await {
            Ok(value) => {
                let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
                let body = value.get("body").and_then(Value::as_str).unwrap_or("");
                if status == 200 {
                    for it in parse_rss(body, feed) {
                        let k = norm_title(&it.title);
                        if seen_titles.insert(k) {
                            items.push(it);
                        }
                    }
                } else {
                    ctx.log("warn", &format!("RSS feed HTTP {status}"));
                }
            }
            Err(e) => ctx.log("warn", &format!("RSS feed fetch failed: {e}")),
        }
    }
    if items.is_empty() {
        return Ok((0, Vec::new()));
    }
    let targets: Vec<Target> = match only_target {
        Some(t) => vec![t.clone()],
        None => {
            let disabled = load_disabled(ctx).await;
            effective_targets(cfg)
                .into_iter()
                .filter(|t| !target_disabled(&disabled, t))
                .collect()
        }
    };
    if targets.is_empty() {
        return Ok((0, Vec::new()));
    }
    let mut seen = load_seen(ctx, dedupe_days_val(cfg)).await;
    let max_items = cfg_u64(cfg, "max_items", 5).clamp(1, 50) as usize;
    let title = cfg_str(cfg, "title", "AI 资讯");
    let mut total = 0usize;
    let mut errors: Vec<String> = Vec::new();
    let mut pace_budget = 45_000u64;
    let mut delivered_any = false;
    let mut dirty = false;
    let now = now_secs();
    for target in &targets {
        let prefix = seen_prefix(target);
        let fresh: Vec<Item> = items
            .iter()
            .filter(|it| !seen_has(&seen, &prefix, &seen_key(it, false)))
            .cloned()
            .collect();
        let chosen: Vec<Item> = fresh.into_iter().take(max_items).collect();
        if chosen.is_empty() {
            continue;
        }
        if delivered_any && !pace_step(cfg, &mut pace_budget).await {
            break;
        }
        let op_id = batch_op_id("digest", target, &chosen);
        match deliver_items_payload(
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
        {
            Ok(n) => {
                let delivered = n.min(chosen.len());
                delivered_any = true;
                total += delivered;
                for item in &chosen[..delivered] {
                    seen_put(&mut seen, &prefix, &seen_key(item, false), now);
                }
                dirty = true;
            }
            Err(e) => {
                errors.push(format!("{}: {}", target.masked(), e.code));
            }
        }
    }
    if dirty {
        store_seen(ctx, &mut seen).await;
    }
    Ok((total, errors))
}

// ===================== 定时档（日报/周报/月报/热点/速递） =====================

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

#[derive(Clone)]
enum SlotData {
    Report { report: aihot::Report },
    Hot(Vec<aihot::HotTopicView>),
    Brief(Vec<Item>),
}

async fn fetch_report_latest_auto(
    ctx: &PluginContext,
    cfg: &Value,
    kind: &str,
) -> Result<Option<Value>, String> {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let collection = match kind {
        "weekly" => "weeklies",
        "monthly" => "monthlies",
        _ => "dailies",
    };
    let path = format!("/api/v1/{collection}/latest");
    get_json(
        ctx,
        cfg,
        &base,
        &path,
        Some(&format!("report_latest:{kind}")),
        true,
    )
    .await
}

async fn fetch_slot_data(
    ctx: &PluginContext,
    cfg: &Value,
    kind: &str,
    manual: bool,
) -> Result<SlotData, String> {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    match kind {
        "daily" | "weekly" | "monthly" => {
            let value = if manual {
                let collection = match kind {
                    "weekly" => "weeklies",
                    "monthly" => "monthlies",
                    _ => "dailies",
                };
                get_json_manual(
                    ctx,
                    cfg,
                    &base,
                    &format!("/api/v1/{collection}/latest"),
                    Some(&format!("report_latest:{kind}")),
                    true,
                )
                .await?
            } else {
                fetch_report_latest_auto(ctx, cfg, kind).await?
            };
            let v = value.ok_or_else(|| "empty report response".to_string())?;
            let report = parse_report(&v, kind);
            Ok(SlotData::Report { report })
        }
        "hot" => {
            let v = if manual {
                get_json_manual(ctx, cfg, &base, "/api/v1/hot-topics", Some("hot"), true).await?
            } else {
                get_json(ctx, cfg, &base, "/api/v1/hot-topics", Some("hot"), true).await?
            };
            let v = v.ok_or_else(|| "empty hot response".to_string())?;
            Ok(SlotData::Hot(parse_hot_topics(&v)))
        }
        _ => {
            let window = cfg_str(cfg, "window", "24h");
            let rt_max = cfg_u64(cfg, "realtime_max_items", 30).clamp(1, 200);
            let fetch_limit = limit(cfg)
                .max(cfg_u64(cfg, "max_items", 5) * 4)
                .max(rt_max.min(100))
                .clamp(1, 100);
            match fetch_items_shared(
                ctx,
                cfg,
                "selected",
                &window,
                "",
                "",
                fetch_limit,
                true,
                manual,
            )
            .await?
            {
                Some(items) => Ok(SlotData::Brief(items)),
                None => Ok(SlotData::Brief(Vec::new())),
            }
        }
    }
}

async fn execute_slot_with(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    kind: &str,
    force: bool,
    data: &SlotData,
) -> SlotExec {
    if !aihot_enabled(cfg) {
        return SlotExec::RetryLater;
    }
    let _ = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let now_ts = now_secs();
    let bj = beijing_now();
    let today = bj.format("%Y-%m-%d").to_string();
    match kind {
        "daily" | "weekly" | "monthly" => {
            let SlotData::Report { report } = data else {
                return SlotExec::RetryLater;
            };
            if report_is_empty(report) {
                return SlotExec::MarkDone;
            }
            if kind != "daily" && !force {
                // 需要原始响应判断 period covers；用 report.subtitle/信息近似：改用 period 日期范围
                let covers = report_period_covers(report, &today);
                let age_ok = if report.generated_at > 0 {
                    let age = now_ts - report.generated_at;
                    (-3600..=3 * 86400).contains(&age)
                } else {
                    false
                };
                let cycle_fallback = if report.generated_at == 0 {
                    if kind == "weekly" {
                        bj.weekday() == chrono::Weekday::Mon || report.key == iso_week_key(&bj)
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
            match deliver_report_payload(ctx, cfg, report, target, None, &op_id).await {
                Ok(n) if n > 0 => {
                    let _ = ctx
                        .kv_set(&done_key, json!({"key": report.key, "at": now_ts}))
                        .await;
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
        "hot" => {
            let SlotData::Hot(topics) = data else {
                return SlotExec::RetryLater;
            };
            if topics.is_empty() {
                return SlotExec::MarkDone;
            }
            let op_id = if force {
                unique_op_id("slot_hot")
            } else {
                format!("ai:slot:hot:{}:{:016x}", today, fnv_u64(&target.key()))
            };
            match deliver_hot_payload(ctx, cfg, topics, target, None, &op_id).await {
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
        "brief" => {
            let SlotData::Brief(items) = data else {
                return SlotExec::RetryLater;
            };
            let prefs = load_prefs(ctx).await;
            let cat = eff_category(&merged_pref(cfg, &prefs, target), cfg);
            let mut seen = load_seen(ctx, dedupe_days_val(cfg)).await;
            let prefix = seen_prefix(target);
            let max_items = cfg_u64(cfg, "max_items", 5).clamp(1, 50) as usize;
            let chosen: Vec<Item> = items
                .iter()
                .filter(|it| cat.is_empty() || normalize_category(&it.category) == cat)
                .filter(|it| !seen_has(&seen, &prefix, &seen_key(it, true)))
                .take(max_items)
                .cloned()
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
                    let delivered = n.min(chosen.len());
                    let now = now_secs();
                    for item in &chosen[..delivered] {
                        seen_put(&mut seen, &prefix, &seen_key(item, true), now);
                    }
                    store_seen(ctx, &mut seen).await;
                    SlotExec::Sent(delivered)
                }
                Err(e) => {
                    ctx.log(
                        "warn",
                        &format!("brief slot send failed for {}: {}", target.masked(), e.code),
                    );
                    SlotExec::RetryLater
                }
            }
        }
        _ => SlotExec::MarkDone,
    }
}

fn report_period_covers(report: &Report, date: &str) -> bool {
    !report.period_start.is_empty()
        && !report.period_end.is_empty()
        && report.period_start.as_str() <= date
        && date <= report.period_end.as_str()
}

fn slot_specs_for(cfg: &Value) -> Vec<SlotSpec> {
    let mut specs = Vec::new();
    if cfg_bool(cfg, "daily_enabled", true)
        && let Some(hms) = parse_hms(&cfg_str(cfg, "daily_time", "08:20:00"))
    {
        specs.push(SlotSpec {
            name: "daily".into(),
            kind: "daily".into(),
            hms,
        });
    }
    if cfg_bool(cfg, "weekly_enabled", true)
        && let Some(hms) = parse_hms(&cfg_str(cfg, "weekly_time", "10:40:00"))
    {
        specs.push(SlotSpec {
            name: "weekly".into(),
            kind: "weekly".into(),
            hms,
        });
    }
    if cfg_bool(cfg, "monthly_enabled", true)
        && let Some(hms) = parse_hms(&cfg_str(cfg, "monthly_time", "10:50:00"))
    {
        specs.push(SlotSpec {
            name: "monthly".into(),
            kind: "monthly".into(),
            hms,
        });
    }
    if cfg_bool(cfg, "hot_topics_enabled", true)
        && let Some(hms) = parse_hms(&cfg_str(cfg, "hot_topics_time", "21:40:00"))
    {
        specs.push(SlotSpec {
            name: "hot".into(),
            kind: "hot".into(),
            hms,
        });
    }
    if cfg_bool(cfg, "brief_enabled", true) {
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

async fn run_slots_all(ctx: &PluginContext, cfg: &Value) {
    if !cfg_bool(cfg, "schedule_enabled", true) || !aihot_enabled(cfg) {
        return;
    }
    let targets = effective_targets(cfg);
    if targets.is_empty() {
        return;
    }
    let disabled = load_disabled(ctx).await;
    let prefs = load_prefs(ctx).await;
    let now_bj = beijing_now();
    let now_sec =
        (now_bj.hour() as u64) * 3600 + (now_bj.minute() as u64) * 60 + (now_bj.second() as u64);
    let date = now_bj.format("%Y-%m-%d").to_string();
    let specs = slot_specs_for(cfg);
    struct Due {
        target: Target,
        spec: SlotSpec,
        key: String,
        legacy: String,
    }
    let mut due: Vec<Due> = Vec::new();
    let mut needed_kinds: BTreeSet<String> = BTreeSet::new();
    for target in &targets {
        if target_disabled(&disabled, target) {
            continue;
        }
        let (qs, qe) = eff_quiet(&merged_pref(cfg, &prefs, target), cfg);
        if in_quiet_range(&qs, &qe) {
            continue;
        }
        for spec in &specs {
            let t_sec = hms_secs(spec.hms);
            if !(now_sec >= t_sec && now_sec < t_sec + 120) {
                continue;
            }
            let key = format!("slot:{}:{}:{}", target_base_key(target), spec.name, date);
            let legacy = format!("slot:{}:{}:{}", target.legacy_key(), spec.name, date);
            if slot_done(ctx, &key, &legacy).await {
                continue;
            }
            needed_kinds.insert(spec.kind.clone());
            due.push(Due {
                target: target.clone(),
                spec: spec.clone(),
                key,
                legacy,
            });
        }
    }
    if due.is_empty() {
        return;
    }
    // 同一轮同一种定时档只抓取一次，多目标共享
    let mut data_cache: HashMap<String, Option<SlotData>> = HashMap::new();
    for kind in &needed_kinds {
        if !quota_allow_auto(ctx, cfg, 2).await {
            data_cache.insert(kind.clone(), None);
            continue;
        }
        match fetch_slot_data(ctx, cfg, kind, false).await {
            Ok(d) => {
                data_cache.insert(kind.clone(), Some(d));
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!(
                        "slot {kind} fetch failed: {}",
                        e.chars().take(120).collect::<String>()
                    ),
                );
                data_cache.insert(kind.clone(), None);
            }
        }
    }
    let mut pace_budget = 20_000u64;
    let mut delivered_any = false;
    for d in due {
        let Some(Some(data)) = data_cache.get(&d.spec.kind) else {
            continue; // RetryLater：下轮 tick 在 120s 窗口内重试
        };
        if delivered_any && !pace_step(cfg, &mut pace_budget).await {
            break;
        }
        match execute_slot_with(ctx, cfg, &d.target, &d.spec.kind, false, data).await {
            SlotExec::Sent(_) => {
                mark_slot_done(ctx, &d.key).await;
                let _ = &d.legacy;
                delivered_any = true;
            }
            SlotExec::MarkDone => {
                mark_slot_done(ctx, &d.key).await;
            }
            SlotExec::RetryLater => {}
        }
    }
}

// ===================== 额度重置自动跟踪（status + revision） =====================

fn reset_providers(args: &str) -> Vec<(&'static str, &'static str)> {
    let word = args.trim().to_lowercase();
    if word.is_empty() || word == "全部" || word == "all" {
        return PROVIDERS.to_vec();
    }
    PROVIDERS
        .iter()
        .filter(|(slug, name)| {
            slug.contains(&word)
                || name.to_lowercase().contains(&word)
                || (word == "grok" && slug.starts_with("grok"))
        })
        .copied()
        .collect()
}

fn provider_slug(label: &str) -> &'static str {
    for (slug, name) in PROVIDERS {
        if name == label {
            return slug;
        }
    }
    "codex"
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
        "id": ev.id, "title": ev.title, "display_label": ev.display_label, "kind_type": ev.kind_type,
        "status": ev.status, "phase": ev.phase, "phase_zh": ev.phase_zh, "tone": ev.tone,
        "schedule_label": ev.schedule_label, "estimate_label": ev.estimate_label,
        "scope_label": ev.scope_label, "audience": ev.audience, "products": ev.products,
        "exceptions": ev.exceptions, "redeem_before": ev.redeem_before, "redeem_expired": ev.redeem_expired,
        "terms_url": ev.terms_url, "post_text": ev.post_text, "post_url": ev.post_url,
        "post_author": ev.post_author, "post_at": ev.post_at, "link": ev.link,
    })
}

fn reset_ev_from_json(v: &Value) -> ResetEventView {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    ResetEventView {
        id: s("id"),
        title: s("title"),
        display_label: s("display_label"),
        kind_type: s("kind_type"),
        status: s("status"),
        phase: s("phase"),
        phase_zh: s("phase_zh"),
        tone: {
            let t = s("tone");
            if t.is_empty() { "neutral".into() } else { t }
        },
        schedule_label: s("schedule_label"),
        estimate_label: s("estimate_label"),
        scope_label: s("scope_label"),
        audience: s("audience"),
        products: s("products"),
        exceptions: s("exceptions"),
        redeem_before: s("redeem_before"),
        redeem_expired: v
            .get("redeem_expired")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        terms_url: s("terms_url"),
        post_text: s("post_text"),
        post_url: s("post_url"),
        post_author: s("post_author"),
        post_at: v.get("post_at").and_then(Value::as_i64).unwrap_or(0),
        link: s("link"),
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
        let confirmed = is_reset_confirmed(ev);
        let upcoming = is_reset_upcoming(ev);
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
            rec.insert("phase".into(), json!(ev.phase));
            rec.insert("confirmed_notified".into(), json!(c_notified));
            rec.insert("upcoming_notified".into(), json!(u_notified));
            rec.insert("last_seen".into(), json!(now));
            ev_map.insert(id.to_string(), Value::Object(rec));
        } else {
            let (c_notified, u_notified) = if !initialized {
                (confirmed, true)
            } else if confirmed {
                (true, true)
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
            ev_map.insert(
                id.to_string(),
                json!({
                    "status": ev.status, "phase": ev.phase,
                    "confirmed_notified": c_notified, "upcoming_notified": u_notified, "last_seen": now,
                }),
            );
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
    let mut providers_checked = 0usize;
    let mut provider_summary: Map<String, Value> = Map::new();
    let mut status_requests = 0usize;

    for (slug, label) in PROVIDERS {
        if !quota_allow_auto(ctx, cfg, 4).await {
            ctx.log("warn", "reset check skipped: hourly quota budget exhausted");
            break;
        }
        let rev_key = format!("reset_rev:{slug}");
        let stored_rev: String = ctx
            .kv_get(&rev_key)
            .await
            .ok()
            .flatten()
            .and_then(|v| {
                v.get("revision")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default();
        // 1) /status：只读一个小 JSON，比较 revision
        let status_res = get_json(
            ctx,
            cfg,
            &base,
            &format!("/api/v1/{slug}-resets/status"),
            None,
            false,
        )
        .await;
        status_requests += 1;
        let mut status_rev = String::new();
        match &status_res {
            Ok(Some(v)) => status_rev = pick_str(v, &["revision"]),
            Ok(None) => {}
            Err(e) => {
                if !e.contains("HTTP 404") && !e.contains("HTTP 405") {
                    ctx.log(
                        "debug",
                        &format!(
                            "reset status {slug} failed: {}",
                            e.chars().take(100).collect::<String>()
                        ),
                    );
                }
            }
        }
        let status_unaligned = status_rev.is_empty() || stored_rev != status_rev;
        if status_unaligned {
            // 2) revision 变化（或首次）：条件抓 /recent
            let recent_path = format!("/api/v1/{slug}-resets/recent");
            let recent_key = format!("reset_recent:{slug}");
            match get_json(ctx, cfg, &base, &recent_path, Some(&recent_key), true).await {
                Ok(Some(v)) => {
                    providers_checked += 1;
                    let meta = parse_reset_meta(&v);
                    let effective_rev = if !status_rev.is_empty() && meta.revision == status_rev {
                        status_rev.clone()
                    } else if !meta.revision.is_empty() {
                        meta.revision.clone()
                    } else {
                        status_rev.clone()
                    };
                    if !effective_rev.is_empty() {
                        let _ = ctx
                            .kv_set(
                                &rev_key,
                                json!({"revision": effective_rev, "at": now, "product": slug}),
                            )
                            .await;
                    }
                    let _ = ctx
                        .kv_set(
                            &format!("reset_monitor:{slug}"),
                            json!({"monitor": meta.monitor, "outage": meta.outage, "checked_at": meta.checked_at, "at": now}),
                        )
                        .await;
                    let outage_text = if meta.outage.is_object() {
                        let t = pick_str(&meta.outage, &["text", "originalText"]);
                        clip_clean(&t, 80)
                    } else {
                        String::new()
                    };
                    provider_summary.insert(
                        slug.to_string(),
                        json!({
                            "checked_at": meta.checked_at,
                            "revision": effective_rev,
                            "monitor_status": meta.monitor.get("status").and_then(Value::as_str).unwrap_or(""),
                            "outage": outage_text,
                        }),
                    );
                    let key = format!("reset_ledger:{slug}");
                    let mut store: Map<String, Value> = ctx
                        .kv_get(&key)
                        .await
                        .ok()
                        .flatten()
                        .and_then(|v| v.as_object().cloned())
                        .unwrap_or_default();
                    let events = parse_reset_events(&v);
                    let alerts = apply_reset_feed(&mut store, &events, now);
                    let _ = ctx.kv_set(&key, Value::Object(store)).await;
                    for (confirmed, ev) in alerts {
                        let stage_label = if confirmed {
                            "额度重置已确认"
                        } else if matches!(ev.phase.as_str(), "mostly" | "received") {
                            "额度重置进展"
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
                Ok(None) => {}
                Err(e) => ctx.log(
                    "warn",
                    &format!(
                        "reset recent {slug} fetch failed: {}",
                        e.chars().take(120).collect::<String>()
                    ),
                ),
            }
        } else if let Some((_, _)) = PROVIDERS.iter().find(|(s, _)| *s == slug) {
            provider_summary.insert(
                slug.to_string(),
                json!({"checked_at": "", "revision": stored_rev, "status": "unchanged"}),
            );
        }
    }
    let _ = ctx
        .kv_set(
            "reset_summary",
            json!({"at": now, "checked": providers_checked, "status_requests": status_requests, "providers": provider_summary}),
        )
        .await;

    // 排队 + 去重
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
    let mut delivered_any = false;

    for target in &deliver_list {
        let arr: Vec<Value> = match pending.get(&target.key()).and_then(Value::as_array) {
            Some(a) if !a.is_empty() => a.clone(),
            _ => continue,
        };
        let (qs, qe) = eff_quiet(&merged_pref(cfg, &prefs, target), cfg);
        if in_quiet_range(&qs, &qe) {
            continue;
        }
        if delivered_any && !pace_step(cfg, &mut pace_budget).await {
            break;
        }
        let mut provider_order: Vec<String> = Vec::new();
        let mut grouped: HashMap<String, (Vec<ResetEventView>, String, Vec<String>)> =
            HashMap::new();
        for item in &arr {
            let provider = item
                .get("provider")
                .and_then(Value::as_str)
                .unwrap_or("额度重置")
                .to_string();
            if !grouped.contains_key(&provider) {
                provider_order.push(provider.clone());
                let slug = provider_slug(&provider);
                grouped.insert(
                    provider.clone(),
                    (
                        Vec::new(),
                        format!("{}/{}-reset", base.trim_end_matches('/'), slug),
                        Vec::new(),
                    ),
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
        let mut all_dedupes: Vec<String> = Vec::new();
        for p in &provider_order {
            if let Some((evs, home, dlist)) = grouped.remove(p) {
                all_dedupes.extend(dlist);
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
            match card::send_reset_cards(
                ctx,
                cfg,
                &sections,
                "额度重置提醒",
                "新动态",
                true,
                target,
                None,
                &op_id,
            )
            .await
            {
                Ok(out) if out.sent() => delivered = true,
                Ok(_) => {}
                Err(e) => {
                    if e.code == "send_unknown" {
                        errors.push(format!("{}: send_unknown", target.masked()));
                        continue;
                    }
                    if is_target_error(&e) || e.code == "card_partial" {
                        errors.push(format!("{}: {}", target.masked(), e.code));
                        ctx.log(
                            "warn",
                            &format!(
                                "reset reminder card failed for {}: {}",
                                target.masked(),
                                e.code
                            ),
                        );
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
            let blocks = reset_fallback_blocks(&sections);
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
            delivered_any = true;
        }
    }
    let _ = ctx.kv_set("reset_pending", Value::Object(pending)).await;
    json!({"ok": errors.is_empty(), "sent": total_sent, "ok_targets": ok_targets, "failed_targets": errors.len(), "errors": errors, "checked": providers_checked})
}

fn reset_fallback_blocks(sections: &[(String, Vec<ResetEventView>, String)]) -> Vec<String> {
    let mut blocks = Vec::new();
    for (provider, evs, home) in sections {
        for ev in evs {
            let mut b = format!(
                "{} · {} [{}] {}",
                provider, ev.title, ev.phase_zh, ev.schedule_label
            );
            if !ev.display_label.is_empty() && ev.display_label != ev.title {
                b.push_str(&format!("\n类型：{}", ev.display_label));
            }
            let cond = reset_condition(ev);
            if !cond.is_empty() {
                b.push_str(&format!("\n范围：{}", clip_clean(&cond, 120)));
            }
            if !ev.redeem_before.is_empty() {
                b.push_str(&format!(
                    "\n兑换截止：{}{}",
                    ev.redeem_before,
                    if ev.redeem_expired {
                        "（已过期）"
                    } else {
                        ""
                    }
                ));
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
                b.push_str(&format!("\n{}", link));
            }
            blocks.push(b);
        }
    }
    blocks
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

/// 常见中文/别名 → AIHOT 厂商 slug（用于 `前缀+ai厂商 阿里` 这类直觉查询）。
fn provider_alias(word: &str) -> Option<&'static str> {
    let w = word.trim().to_lowercase();
    let table: &[(&[&str], &str)] = &[
        (
            &["阿里", "阿里巴巴", "阿里云", "通义", "千问", "qwen"],
            "alibaba",
        ),
        (&["谷歌", "google", "gemini"], "google"),
        (&["脸书", "meta", "llama"], "meta"),
        (&["月之暗面", "kimi", "moonshot"], "moonshot"),
        (&["智谱", "glm", "z.ai", "zai", "zhipu"], "z-ai"),
        (&["深度求索", "deepseek"], "deepseek"),
        (
            &["字节", "字节跳动", "bytedance", "豆包", "doubao"],
            "bytedance",
        ),
        (&["腾讯", "tencent", "混元", "hunyuan"], "tencent"),
        (&["百度", "baidu", "文心", "ernie"], "baidu"),
        (&["小米", "xiaomi", "mimo"], "xiaomi"),
        (&["阶跃", "stepfun"], "stepfun"),
        (&["英伟达", "nvidia"], "nvidia"),
        (&["亚马逊", "amazon"], "amazon"),
        (&["微软", "microsoft"], "microsoft"),
        (&["grok", "xai", "x.ai", "马斯克"], "xai"),
        (&["minimax", "海螺"], "minimax"),
        (&["mistral"], "mistral"),
        (&["cohere"], "cohere"),
        (&["anthropic", "claude"], "anthropic"),
        (&["openai", "gpt", "chatgpt"], "openai"),
        (&["inclusionai", "蚂蚁", "百灵"], "inclusionai"),
        (&["thinking machines", "inkling"], "thinking-machines"),
    ];
    for (aliases, slug) in table {
        if aliases
            .iter()
            .any(|a| w == *a || (a.len() > 1 && w.contains(a)))
        {
            return Some(slug);
        }
    }
    None
}

fn board_variant(word: &str) -> Option<&'static str> {
    match word.trim().to_ascii_lowercase().as_str() {
        "开源" | "开源权重" | "开源榜" | "open" | "open-weights" => Some("open-weights"),
        "国产" | "国产榜" | "国内" | "domestic" => Some("domestic"),
        "性价比" | "性价比榜" | "value" => Some("value"),
        _ => None,
    }
}

async fn send_plain(
    ctx: &PluginContext,
    target: &Target,
    text: &str,
    reply_to: Option<&str>,
    prefix: &str,
) -> Result<(), String> {
    card::send_text_target(ctx, target, text, reply_to, &unique_op_id(prefix))
        .await
        .map_err(|e| e.code.to_string())?;
    Ok(())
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
                } else if let Some(slug) = parse_category_slug(word) {
                    category = slug.to_string();
                } else if word == "全部" || word == "all" {
                    category.clear();
                }
            }
            let limit = limit(cfg);
            let mode = mode_str(cfg);
            match fetch_items_shared(ctx, cfg, &mode, &window, &category, "", limit, true, true)
                .await
            {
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
                    send_plain(
                        ctx,
                        target,
                        "AIHOT 暂无该条件下的资讯内容。",
                        reply_to,
                        "empty_items",
                    )
                    .await
                }
                Err(e) => Err(format!("AIHOT 资讯读取失败：{e}")),
            }
        }
        "ai搜索" => {
            let mut q_parts: Vec<&str> = args.split_whitespace().collect();
            let mut window = cfg_str(cfg, "window", "24h");
            if let Some(last) = q_parts.last().copied() {
                if last == "24h" || last == "24小时" {
                    window = "24h".into();
                    q_parts.pop();
                } else if last == "7d" || last == "7天" {
                    window = "7d".into();
                    q_parts.pop();
                }
            }
            let q = q_parts.join(" ");
            let q = q.trim();
            if q.is_empty() {
                let command = command_ref(ctx, "ai搜索");
                send_plain(
                    ctx,
                    target,
                    &format!("用法：{command} <关键词> [24h|7d]，例如：{command} 推理模型"),
                    reply_to,
                    "usage_search",
                )
                .await?;
                return Ok(());
            }
            let limit = limit(cfg);
            match fetch_items_shared(ctx, cfg, "all", &window, "", q, limit, true, true).await {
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
                    send_plain(
                        ctx,
                        target,
                        &format!("没有找到「{q}」相关的资讯，换个关键词试试。"),
                        reply_to,
                        "empty_search",
                    )
                    .await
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
            let key = args.trim().trim_start_matches('@');
            let key = if kind == "weekly" {
                key.to_ascii_uppercase()
            } else {
                key.to_string()
            };
            let path = if key.is_empty() {
                format!("/api/v1/{collection}/latest")
            } else {
                format!("/api/v1/{collection}/{}", uri_encode(&key))
            };
            match get_json_manual(ctx, cfg, &base, &path, None, false).await {
                Ok(Some(v)) => {
                    let report = parse_report(&v, kind);
                    if report_is_empty(&report) {
                        send_plain(
                            ctx,
                            target,
                            &format!("AIHOT {label}暂无内容。"),
                            reply_to,
                            "empty_report",
                        )
                        .await?;
                        return Ok(());
                    }
                    let op_id = unique_op_id(&format!("cmd_{kind}"));
                    deliver_report_payload(ctx, cfg, &report, target, reply_to, &op_id)
                        .await
                        .map_err(|e| format!("{label}发送失败（{}）。", e.code))?;
                    Ok(())
                }
                Ok(None) => {
                    send_plain(
                        ctx,
                        target,
                        &format!("AIHOT {label}暂无内容。"),
                        reply_to,
                        "none_report",
                    )
                    .await
                }
                Err(e) if e.contains("HTTP 404") => {
                    send_plain(
                        ctx,
                        target,
                        &format!("AIHOT 没有找到该期{label}（请检查日期/期号格式）。"),
                        reply_to,
                        "notfound_report",
                    )
                    .await
                }
                Err(e) => Err(format!("AIHOT {label}读取失败：{e}")),
            }
        }
        "ai热点" => {
            match get_json_manual(ctx, cfg, &base, "/api/v1/hot-topics", Some("hot"), true).await {
                Ok(Some(v)) => {
                    let topics = parse_hot_topics(&v);
                    if topics.is_empty() {
                        send_plain(ctx, target, "AIHOT 热点榜暂无内容。", reply_to, "empty_hot")
                            .await?;
                        return Ok(());
                    }
                    if let Some(rank) = args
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
                            send_plain(
                                ctx,
                                target,
                                &format!("当前热点榜只有 {} 条，没有第 {rank} 名。", topics.len()),
                                reply_to,
                                "hot_oob",
                            )
                            .await?;
                            return Ok(());
                        };
                        let mut story_val: Option<Value> = None;
                        if !topic.story_public_id.is_empty() {
                            let p =
                                format!("/api/v1/stories/{}", uri_encode(&topic.story_public_id));
                            let ns = format!("story:{}", topic.story_public_id);
                            if let Ok(Some(sv)) =
                                get_json_manual(ctx, cfg, &base, &p, Some(&ns), true).await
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
                                Err(e) if is_target_error(&e) => {
                                    return Err(format!("热点详情发送失败（{}）。", e.code));
                                }
                                _ => {}
                            }
                        }
                        let story = story_val.as_ref().map(parse_story);
                        let mut blocks = Vec::new();
                        if let Some(s) = &story {
                            if !s.latest.is_empty() {
                                blocks.push(format!("最新进展：{}", clip_clean(&s.latest, 160)));
                            }
                            for p in s
                                .digest
                                .split("\n\n")
                                .map(str::trim)
                                .filter(|p| !p.is_empty())
                                .take(4)
                            {
                                blocks.push(clip_clean(p, 280));
                            }
                            for r in s.reports.iter().take(4) {
                                let t = fmt_bj(r.published_at, "%m-%d %H:%M");
                                blocks.push(format!(
                                    "{}{} · {}\n{}",
                                    if t.is_empty() {
                                        String::new()
                                    } else {
                                        format!("{t} · ")
                                    },
                                    r.source,
                                    clip_clean(&r.title, 60),
                                    clip_clean(&r.summary, 100)
                                ));
                            }
                        }
                        if blocks.is_empty() && !topic.summary.is_empty() {
                            blocks.push(clip_clean(&topic.summary, 300));
                        }
                        if !topic.link.is_empty() {
                            blocks.push(format!("事件链接：{}", topic.link));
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
                    send_plain(ctx, target, "AIHOT 热点榜暂无内容。", reply_to, "none_hot").await
                }
                Err(e) => Err(format!("AIHOT 热点榜读取失败：{e}")),
            }
        }
        "ai模型榜" | "ai价格榜" => {
            let prices_cmd = cmd == "ai价格榜";
            let mut slug = "";
            let mut cat_label = "综合";
            let mut variant: Option<&str> = None;
            for raw in args.split_whitespace() {
                if let Some(v) = board_variant(raw) {
                    variant = Some(v);
                    continue;
                }
                if raw == "综合" || raw == "全部" {
                    continue;
                }
                let (s, l) = board_slug(raw);
                if !s.is_empty() {
                    slug = s;
                    cat_label = l;
                }
            }
            let mut kind = board::BoardKind::Models;
            let (path, title, kicker_zh, kicker_en, src_label, page_rel) = if prices_cmd {
                kind = board::BoardKind::Prices;
                let path = if slug.is_empty() {
                    "/leaderboard/prices.md".to_string()
                } else {
                    format!("/leaderboard/category/{slug}/prices.md")
                };
                let title = if cat_label == "综合" {
                    "AIHOT API 价格榜".to_string()
                } else {
                    format!("AIHOT {cat_label}价格榜")
                };
                let rel = if slug.is_empty() {
                    "/leaderboard/prices".to_string()
                } else {
                    format!("/leaderboard/category/{slug}/prices")
                };
                (
                    path,
                    title,
                    "价格榜".to_string(),
                    "PRICES",
                    "AIHOT · API 价格",
                    rel,
                )
            } else {
                match variant.unwrap_or("") {
                    "value" => {
                        kind = board::BoardKind::Value;
                        let path = if slug.is_empty() {
                            "/leaderboard/value.md".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}/value.md")
                        };
                        let title = if cat_label == "综合" {
                            "AIHOT 性价比榜".to_string()
                        } else {
                            format!("AIHOT {cat_label}性价比榜")
                        };
                        let rel = if slug.is_empty() {
                            "/leaderboard/value".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}/value")
                        };
                        (
                            path,
                            title,
                            "性价比榜".to_string(),
                            "VALUE",
                            "AIHOT · 性价比榜",
                            rel,
                        )
                    }
                    "open-weights" => {
                        let path = if slug.is_empty() {
                            "/leaderboard/open-weights.md".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}/open-weights.md")
                        };
                        let title = if cat_label == "综合" {
                            "AIHOT 开源模型榜".to_string()
                        } else {
                            format!("AIHOT {cat_label}开源榜")
                        };
                        let rel = if slug.is_empty() {
                            "/leaderboard/open-weights".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}/open-weights")
                        };
                        (
                            path,
                            title,
                            "开源榜".to_string(),
                            "OPEN WEIGHTS",
                            "AIHOT · 开源模型榜",
                            rel,
                        )
                    }
                    "domestic" => {
                        let title = "AIHOT 国产模型榜".to_string();
                        (
                            "/leaderboard/domestic.md".to_string(),
                            title,
                            "国产榜".to_string(),
                            "DOMESTIC",
                            "AIHOT · 国产模型榜",
                            "/leaderboard/domestic".to_string(),
                        )
                    }
                    _ => {
                        let path = if slug.is_empty() {
                            "/leaderboard.md".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}.md")
                        };
                        let title = if cat_label == "综合" {
                            "AIHOT 模型榜".to_string()
                        } else {
                            format!("AIHOT {cat_label}模型榜")
                        };
                        let rel = if slug.is_empty() {
                            "/leaderboard".to_string()
                        } else {
                            format!("/leaderboard/category/{slug}")
                        };
                        (
                            path,
                            title,
                            "模型榜".to_string(),
                            "MODELS",
                            "AIHOT · 模型评测",
                            rel,
                        )
                    }
                }
            };
            let max_rows = leaderboard_max_items(cfg);
            let cache_min = leaderboard_cache_minutes(cfg);
            let fallback_link = format!("{}{}", base.trim_end_matches('/'), page_rel);
            match get_text_cached(ctx, cfg, &base, &path, cache_min, true).await {
                Ok(md) => match board::parse_board_md(&md, kind, max_rows) {
                    Some(table) => {
                        let caption = match kind {
                            board::BoardKind::Prices => {
                                "每百万 Token 人民币标价（略去括号内美元原价）"
                            }
                            board::BoardKind::Value => {
                                "按一般用量折算（缓存:输入:输出 = 7:2:1）· 标「斩杀线」为同预算最高分"
                            }
                            _ => "AIHOT 综合多家第三方实测评分",
                        };
                        if card_enabled(cfg) {
                            let op_id = unique_op_id("cmd_board");
                            match card::send_board_card(
                                ctx,
                                cfg,
                                &table,
                                &title,
                                &kicker_zh,
                                kicker_en,
                                &format!("共展示 {} 个模型", table.rows.len()),
                                None,
                                src_label,
                                caption,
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
                        let blocks = board_fallback_blocks(&table);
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
                        send_plain(
                            ctx,
                            target,
                            "AIHOT 榜单暂时无可用条目（结构可能调整），请稍后再试。",
                            reply_to,
                            "board_empty",
                        )
                        .await
                    }
                },
                Err(e) if e.contains("HTTP 404") => {
                    send_plain(
                        ctx,
                        target,
                        "AIHOT 没有该分类或该榜单，可用分类：编程、科研、专业办公、知识问答。",
                        reply_to,
                        "board_404",
                    )
                    .await
                }
                Err(e) => Err(format!("AIHOT 榜单读取失败：{e}")),
            }
        }
        "ai厂商" => {
            let cache_min = leaderboard_cache_minutes(cfg);
            let query = args.trim().trim_matches(['@', ' ']).to_string();
            if query.is_empty() {
                match get_text_cached(
                    ctx,
                    cfg,
                    &base,
                    "/leaderboard/providers.md",
                    cache_min,
                    true,
                )
                .await
                {
                    Ok(md) => match board::parse_board_md(
                        &md,
                        board::BoardKind::Providers,
                        leaderboard_max_items(cfg),
                    ) {
                        Some(table) => {
                            let title = "AIHOT 厂商榜";
                            if card_enabled(cfg) {
                                let op_id = unique_op_id("cmd_providers");
                                if let Ok(out) = card::send_board_card(
                                    ctx,
                                    cfg,
                                    &table,
                                    title,
                                    "厂商榜",
                                    "PROVIDERS",
                                    &format!("共 {} 家厂商", table.rows.len()),
                                    None,
                                    "AIHOT · 厂商榜",
                                    "按厂商汇总排名、开源权重与官方 API 价格",
                                    &format!(
                                        "{}/leaderboard/providers",
                                        base.trim_end_matches('/')
                                    ),
                                    target,
                                    reply_to,
                                    &op_id,
                                )
                                .await
                                    && out.sent()
                                {
                                    return Ok(());
                                }
                            }
                            let blocks = board_fallback_blocks(&table);
                            card::send_fallback(
                                ctx,
                                cfg,
                                target,
                                title,
                                &blocks,
                                reply_to,
                                &unique_op_id("cmd_providers_fb"),
                            )
                            .await
                            .map_err(|e| e.code.to_string())?;
                            Ok(())
                        }
                        None => {
                            send_plain(
                                ctx,
                                target,
                                "AIHOT 厂商榜暂时无可用条目，请稍后再试。",
                                reply_to,
                                "providers_empty",
                            )
                            .await
                        }
                    },
                    Err(e) => Err(format!("AIHOT 厂商榜读取失败：{e}")),
                }
            } else {
                // 先查厂商索引找匹配名称 → slug；中文/别名直接映射
                let mut slug: Option<String> = provider_alias(&query).map(str::to_string);
                if slug.is_none()
                    && let Ok(md) = get_text_cached(
                        ctx,
                        cfg,
                        &base,
                        "/leaderboard/providers.md",
                        cache_min,
                        true,
                    )
                    .await
                    && let Some(t) = board::parse_board_md(&md, board::BoardKind::Providers, 100)
                {
                    let q = query.to_lowercase();
                    for r in &t.rows {
                        let name = r.name.to_lowercase();
                        let s = r.link.rsplit('/').next().unwrap_or("").to_string();
                        if name.contains(&q) || q.contains(&name) || s.contains(&q) {
                            slug = Some(s);
                            break;
                        }
                    }
                }
                let slug = slug.unwrap_or_else(|| {
                    query
                        .to_lowercase()
                        .chars()
                        .map(|c| if c.is_alphanumeric() { c } else { '-' })
                        .collect::<String>()
                        .split('-')
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("-")
                });
                let path = format!("/leaderboard/providers/{slug}.md");
                match get_text_cached(ctx, cfg, &base, &path, cache_min, true).await {
                    Ok(md) => match board::parse_provider_detail(&md, leaderboard_max_items(cfg)) {
                        Some(detail) => {
                            if card_enabled(cfg) {
                                let op_id = unique_op_id("cmd_provider");
                                match card::send_provider_card(ctx, cfg, &detail, target, reply_to, &op_id)
                                    .await
                                {
                                    Ok(out) if out.sent() => return Ok(()),
                                    Err(e) if is_target_error(&e) => {
                                        return Err(format!("厂商卡片发送失败（{}）。", e.code));
                                    }
                                    _ => {}
                                }
                            }
                            let mut blocks = Vec::new();
                            if !detail.intro.is_empty() {
                                blocks.push(clip_clean(&detail.intro, 280));
                            }
                            if let Some(t) = &detail.table {
                                blocks.extend(board_fallback_blocks(t));
                            }
                            let name = detail.title.split(" 大模型").next().unwrap_or(&detail.title).trim();
                            card::send_fallback(
                                ctx,
                                cfg,
                                target,
                                &format!("{name} · 厂商详情"),
                                &blocks,
                                reply_to,
                                &unique_op_id("cmd_provider_fb"),
                            )
                            .await
                            .map_err(|e| e.code.to_string())?;
                            Ok(())
                        }
                        None => {
                            send_plain(
                                ctx,
                                target,
                                &format!("AIHOT 暂无厂商「{query}」的数据。"),
                                reply_to,
                                "provider_empty",
                            )
                            .await
                        }
                    },
                    Err(e) if e.contains("HTTP 404") => {
                        let command = command_ref(ctx, "ai厂商");
                        send_plain(
                            ctx,
                            target,
                            &format!(
                                "未找到厂商「{query}」，可发送 {command} 查看全部厂商（如 Anthropic、OpenAI、Google、DeepSeek、Alibaba、Moonshot AI）。"
                            ),
                            reply_to,
                            "provider_404",
                        )
                        .await
                    }
                    Err(e) => Err(format!("AIHOT 厂商详情读取失败：{e}")),
                }
            }
        }
        "ai模型" => {
            let query = args.trim().trim_matches(['@', ' ']).to_string();
            if query.is_empty() {
                let command = command_ref(ctx, "ai模型");
                send_plain(
                    ctx,
                    target,
                    &format!("用法：{command} <模型名>，例如：{command} Claude Opus 5.6"),
                    reply_to,
                    "usage_model",
                )
                .await?;
                return Ok(());
            }
            let cache_min = leaderboard_cache_minutes(cfg);
            let mut model_path: Option<String> = None;
            if let Ok(md) =
                get_text_cached(ctx, cfg, &base, "/leaderboard.md", cache_min, true).await
            {
                let table = board::parse_board_md(&md, board::BoardKind::Models, 100);
                if let Some(t) = table {
                    let q = query.to_lowercase();
                    for r in &t.rows {
                        let name = r.name.to_lowercase();
                        if name.contains(&q) || q.contains(&name) {
                            if let Some(rel) = r.link.strip_prefix(base.trim_end_matches('/')) {
                                model_path = Some(format!("{rel}.md"));
                            }
                            break;
                        }
                    }
                }
            }
            let path = model_path.unwrap_or_else(|| {
                let slug: String = query
                    .to_lowercase()
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '-' })
                    .collect::<String>()
                    .split('-')
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("-");
                format!("/leaderboard/{slug}.md")
            });
            match get_text_cached(ctx, cfg, &base, &path, cache_min, true).await {
                Ok(md) => match board::parse_model_detail(&md) {
                    Some(detail) => {
                        let fallback_link = format!(
                            "{}{}",
                            base.trim_end_matches('/'),
                            path.trim_end_matches(".md")
                        );
                        if card_enabled(cfg) {
                            let op_id = unique_op_id("cmd_model");
                            match card::send_model_detail_card(
                                ctx,
                                cfg,
                                &detail,
                                &fallback_link,
                                target,
                                reply_to,
                                &op_id,
                            )
                            .await
                            {
                                Ok(out) if out.sent() => return Ok(()),
                                Err(e) if is_target_error(&e) => {
                                    return Err(format!("型号卡片发送失败（{}）。", e.code));
                                }
                                _ => {}
                            }
                        }
                        let name = detail.title.split(" 评测").next().unwrap_or(&detail.title);
                        let mut blocks = vec![clip_clean(&detail.intro, 300)];
                        for (k, v) in &detail.prices {
                            blocks.push(format!("{k}：{}", v));
                        }
                        for r in &detail.ranks {
                            blocks.push(format!(
                                "{}：第 {} 名 · 评分 {} · {} 项评测",
                                r.0, r.1, r.2, r.3
                            ));
                        }
                        for b in detail.benchmarks.iter().take(5) {
                            blocks.push(format!(
                                "[{}] {}（{}）：{} → 折算 {} · 第 {} 名",
                                b.domain, b.name, b.org, b.score, b.converted, b.rank
                            ));
                        }
                        blocks.push(format!("链接：{fallback_link}"));
                        card::send_fallback(
                            ctx,
                            cfg,
                            target,
                            &format!("{name} · 型号详情"),
                            &blocks,
                            reply_to,
                            &unique_op_id("cmd_model_fb"),
                        )
                        .await
                        .map_err(|e| e.code.to_string())?;
                        Ok(())
                    }
                    None => {
                        send_plain(
                            ctx,
                            target,
                            &format!("AIHOT 暂无模型「{query}」的评测页。"),
                            reply_to,
                            "model_empty",
                        )
                        .await
                    }
                },
                Err(e) if e.contains("HTTP 404") => {
                    let command = command_ref(ctx, "ai模型榜");
                    send_plain(
                        ctx,
                        target,
                        &format!("未找到模型「{query}」，可发送 {command} 查看榜单中的模型名称。"),
                        reply_to,
                        "model_404",
                    )
                    .await
                }
                Err(e) => Err(format!("AIHOT 型号详情读取失败：{e}")),
            }
        }
        "ai羊毛" | "ai免费额度" | "ai免费" => {
            let cache_min = leaderboard_cache_minutes(cfg);
            match get_text_cached(ctx, cfg, &base, "/free-tokens.md", cache_min, true).await {
                Ok(md) => {
                    let doc = freetokens::parse_free_tokens(&md);
                    if doc.deals.is_empty() {
                        send_plain(
                            ctx,
                            target,
                            "AIHOT Token 羊毛暂无内容。",
                            reply_to,
                            "empty_ft",
                        )
                        .await?;
                        return Ok(());
                    }
                    let mut cad_filter: Option<&str> = None;
                    let mut words: Vec<String> = Vec::new();
                    for raw in args.split_whitespace() {
                        let w = raw.trim().trim_start_matches('@');
                        match w.to_lowercase().as_str() {
                            "每天" | "每日" | "daily" => cad_filter = Some("daily"),
                            "每周" | "weekly" => cad_filter = Some("weekly"),
                            "每月" | "monthly" => cad_filter = Some("monthly"),
                            "其他" | "其他福利" | "other" => cad_filter = Some("other"),
                            "全部" | "all" => cad_filter = None,
                            _ => words.push(w.to_string()),
                        }
                    }
                    let keyword = words.join(" ");
                    let max = free_tokens_max_items(cfg);
                    let mut selected: Vec<freetokens::Deal> = Vec::new();
                    if !keyword.is_empty() || cad_filter.is_some() {
                        for d in &doc.deals {
                            if let Some(c) = cad_filter
                                && d.cadence != c
                            {
                                continue;
                            }
                            if !keyword.is_empty() && !freetokens::deal_matches(d, &keyword) {
                                continue;
                            }
                            selected.push(d.clone());
                            if selected.len() >= max {
                                break;
                            }
                        }
                    } else {
                        // 默认：每天 + 每周 + 每月（不含需一次性注册的其他福利）
                        for cad in ["daily", "weekly", "monthly"] {
                            for d in doc.deals.iter().filter(|d| d.cadence == cad) {
                                selected.push(d.clone());
                                if selected.len() >= max {
                                    break;
                                }
                            }
                            if selected.len() >= max {
                                break;
                            }
                        }
                    }
                    if selected.is_empty() {
                        let command = command_ref(ctx, "ai羊毛");
                        send_plain(
                            ctx,
                            target,
                            &format!("没有找到匹配的免费额度活动，可发 {command} 查看今日可领，或 {command} 其他 查看新人福利。"),
                            reply_to,
                            "empty_ft_filter",
                        )
                        .await?;
                        return Ok(());
                    }
                    if card_enabled(cfg) {
                        let op_id = unique_op_id("cmd_freetokens");
                        match card::send_free_tokens_card(
                            ctx, cfg, &doc, &selected, target, reply_to, &op_id,
                        )
                        .await
                        {
                            Ok(out) if out.sent() => return Ok(()),
                            Err(e) if is_target_error(&e) || e.code == "card_partial" => {
                                return Err(format!("Token 羊毛卡片发送失败（{}）。", e.code));
                            }
                            _ => {}
                        }
                    }
                    let blocks: Vec<String> = selected
                        .iter()
                        .enumerate()
                        .map(|(i, d)| {
                            let mut s = format!(
                                "{:02}. {}（{}）\n{}",
                                i + 1,
                                d.title,
                                d.provider,
                                d.amount
                            );
                            if !d.threshold.is_empty() {
                                s.push_str(&format!("\n门槛：{}", d.threshold));
                            }
                            if !d.deadline.is_empty() {
                                s.push_str(&format!("\n截止：{}", d.deadline));
                            }
                            if !d.claim_url.is_empty() {
                                s.push_str(&format!("\n去领：{}", d.claim_url));
                            }
                            s
                        })
                        .collect();
                    card::send_fallback(
                        ctx,
                        cfg,
                        target,
                        "Token 羊毛 · 免费额度",
                        &blocks,
                        reply_to,
                        &unique_op_id("cmd_ft_fb"),
                    )
                    .await
                    .map_err(|e| e.code.to_string())?;
                    Ok(())
                }
                Err(e) if e.contains("HTTP 404") => {
                    send_plain(
                        ctx,
                        target,
                        "AIHOT Token 羊毛页面暂不可用。",
                        reply_to,
                        "ft_404",
                    )
                    .await
                }
                Err(e) => Err(format!("AIHOT Token 羊毛读取失败：{e}")),
            }
        }
        "ai研究" | "ai数据月报" => {
            let cache_min = leaderboard_cache_minutes(cfg);
            let arg = args.trim().trim_matches(['@', ' ']);
            match get_text_cached(ctx, cfg, &base, "/research.md", cache_min, true).await {
                Ok(idx_md) => {
                    let entries = research::parse_research_index(&idx_md);
                    let picked = if arg.is_empty() {
                        entries.first().cloned()
                    } else {
                        let a = arg.to_lowercase();
                        entries
                            .iter()
                            .find(|e| {
                                e.key.to_lowercase().contains(&a)
                                    || a.contains(&e.key.to_lowercase())
                            })
                            .cloned()
                    };
                    let Some(entry) = picked else {
                        send_plain(
                            ctx,
                            target,
                            "AIHOT 暂无该月的行业数据月报（格式如 2026-11）。",
                            reply_to,
                            "research_none",
                        )
                        .await?;
                        return Ok(());
                    };
                    let path = entry
                        .md_url
                        .strip_prefix(base.trim_end_matches('/'))
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("/research/{}.md", entry.key));
                    match get_text_cached(ctx, cfg, &base, &path, cache_min, true).await {
                        Ok(md) => {
                            let doc = research::parse_research(&md);
                            if card_enabled(cfg) {
                                let op_id = unique_op_id("cmd_research");
                                match card::send_research_card(
                                    ctx, cfg, &doc, target, reply_to, &op_id,
                                )
                                .await
                                {
                                    Ok(out) if out.sent() => return Ok(()),
                                    Err(e) if is_target_error(&e) => {
                                        return Err(format!(
                                            "研究月报卡片发送失败（{}）。",
                                            e.code
                                        ));
                                    }
                                    _ => {}
                                }
                            }
                            let mut blocks = vec![clip_clean(&doc.intro, 300)];
                            for sec in doc.sections.iter().take(6) {
                                let mut b = format!("【{}】", sec.title);
                                if let Some(p) = sec.paragraphs.first() {
                                    b.push_str(&format!("\n{}", clip_clean(p, 160)));
                                }
                                for st in sec.stats.iter().take(4) {
                                    b.push_str(&format!("\n{}：{}", st.label, st.value));
                                }
                                for it in sec.items.iter().take(2) {
                                    b.push_str(&format!("\n· {} {}", it.text, it.meta.join(" · ")));
                                }
                                blocks.push(b);
                            }
                            if !doc.page_url.is_empty() {
                                blocks.push(format!("报告链接：{}", doc.page_url));
                            }
                            card::send_fallback(
                                ctx,
                                cfg,
                                target,
                                &format!("AI 行业数据月报 · {}", doc.period),
                                &blocks,
                                reply_to,
                                &unique_op_id("cmd_research_fb"),
                            )
                            .await
                            .map_err(|e| e.code.to_string())?;
                            Ok(())
                        }
                        Err(e) if e.contains("HTTP 404") => {
                            send_plain(
                                ctx,
                                target,
                                "AIHOT 该月行业数据月报暂不可用。",
                                reply_to,
                                "research_404",
                            )
                            .await
                        }
                        Err(e) => Err(format!("AIHOT 行业数据月报读取失败：{e}")),
                    }
                }
                Err(e) if e.contains("HTTP 404") => {
                    send_plain(
                        ctx,
                        target,
                        "AIHOT 暂无行业数据月报。",
                        reply_to,
                        "research_idx_404",
                    )
                    .await
                }
                Err(e) => Err(format!("AIHOT 行业数据月报读取失败：{e}")),
            }
        }
        "ai重置" => {
            let providers = reset_providers(args);
            if providers.is_empty() {
                let command = command_ref(ctx, "ai重置");
                send_plain(
                    ctx,
                    target,
                    &format!("用法：{command} [Codex|Claude|Antigravity|Grok Bot|MiniMax]，留空查看全部。"),
                    reply_to,
                    "usage_reset",
                )
                .await?;
                return Ok(());
            }
            let mut sections: Vec<(String, Vec<ResetEventView>, String)> = Vec::new();
            let mut first_err = String::new();
            for (slug, label) in providers {
                let path = format!("/api/v1/{slug}-resets/recent");
                let ns = format!("reset_recent:{slug}");
                match get_json_manual(ctx, cfg, &base, &path, Some(&ns), true).await {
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
                send_plain(
                    ctx,
                    target,
                    "最近 7 天暂无额度重置事件。",
                    reply_to,
                    "empty_reset",
                )
                .await?;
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
                match card::send_reset_cards(
                    ctx,
                    cfg,
                    &sections,
                    &title,
                    "最近 7 天动态",
                    false,
                    target,
                    reply_to,
                    &op_id,
                )
                .await
                {
                    Ok(out) if out.sent() => return Ok(()),
                    Err(e) => {
                        if is_target_error(&e) || e.code == "card_partial" {
                            return Err(format!("额度重置卡片发送失败（{}）。", e.code));
                        }
                        ctx.log("warn", &format!("reset card failed ({}), fallback", e.code));
                    }
                    _ => {}
                }
            }
            let blocks = reset_fallback_blocks(&sections);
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
            send_plain(
                ctx,
                target,
                &format!("未知资讯指令：{cmd}"),
                reply_to,
                "unknown_cmd",
            )
            .await
        }
    }
}

fn board_fallback_blocks(table: &BoardTable) -> Vec<String> {
    let mut blocks = Vec::new();
    for r in &table.rows {
        let cells: Vec<String> = table
            .cols
            .iter()
            .zip(r.cells.iter())
            .filter(|(_, v)| !v.is_empty() && v.as_str() != "—")
            .map(|(c, v)| format!("{} {}", c.label, v))
            .collect();
        let mut s = format!(
            "{}. {} {}",
            r.rank_label,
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
    blocks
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
        Some("私聊" | "user" | "private") => "private",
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
                Err(_) => {
                    let command = command_ref(ctx, "ai推送");
                    return format!(
                        "用法：{command} 添加 [群|私聊] <ID>，或直接写 red:group:群号 / wechat:private:ID"
                    );
                }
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
                Err(_) => return format!("用法：{} 删除 <目标>", command_ref(ctx, "ai推送")),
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
            if changed
                && let Err(e) = self_config_patch(
                    ctx,
                    json!({"targets": new_t, "groups": new_g, "private_users": new_u}),
                )
                .await
            {
                return format!("删除目标失败：{e}");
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
            ensure_schedules(ctx, cfg).await;
            return format!("已开启 {} 的推送。", key);
        }
        "关闭" | "off" => {
            let target = resolve_push_target(cfg, &mut parts, current);
            let key = target_base_key(&target);
            let legacy = target.legacy_key();
            disabled.retain(|t| t != &key && t != &legacy && t != &target.key());
            disabled.push(key.clone());
            let _ = ctx.kv_set("disabled_targets", json!(disabled)).await;
            ensure_schedules(ctx, cfg).await;
            return format!("已关闭 {key} 的推送（配置与去重记忆保留）。");
        }
        "重置" | "reset" => {
            let _ = ctx.kv_del("prefs").await;
            let _ = ctx.kv_del("disabled_targets").await;
            ensure_schedules(ctx, cfg).await;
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
    let quota = quota_used(ctx).await;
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
        "\n去重记忆 {} 条 · 轮询 {}s · 近 1 小时 AIHOT 请求 {}/{}",
        seen_count,
        poll_seconds(cfg),
        quota,
        hourly_request_budget(cfg)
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
        let mark = if target_base_key(target) == target_base_key(current) {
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
            _ => {
                return format!(
                    "用法：{} 模式 精选|全部 [目标]",
                    command_ref(ctx, "ai实时")
                );
            }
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
        _ => format!(
            "用法：{} 开启|关闭 [目标] · {} 模式 精选|全部 · {} 状态 [目标]",
            command_ref(ctx, "ai实时"),
            command_ref(ctx, "ai实时"),
            command_ref(ctx, "ai实时")
        ),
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
    if let Some((a, b)) = word.split_once('-')
        && let (Some((ah, am, _)), Some((bh, bm, _))) = (parse_hms(a), parse_hms(b))
    {
        let sa = format!("{ah:02}:{am:02}");
        let sb = format!("{bh:02}:{bm:02}");
        set_pref(ctx, &target, "quiet_start", Some(json!(sa))).await;
        set_pref(ctx, &target, "quiet_end", Some(json!(sb))).await;
        return format!("{} 静默时段 {sa}-{sb}。", target.key());
    }
    format!(
        "用法：{} HH:MM-HH:MM | 关闭 | 默认",
        command_ref(ctx, "ai静默")
    )
}

// ===================== 插件入口 =====================

struct AiNews;

async fn run_tick(ctx: &PluginContext, cfg: &Value) -> Value {
    let now = now_secs();
    let last: i64 = ctx
        .kv_get("last_tick")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    if now - last < 50 {
        return json!({"ok": true, "skipped": "recent_tick"});
    }
    let _ = ctx.kv_set("last_tick", json!(now)).await;
    let mut out = Map::new();
    out.insert("ok".into(), json!(true));
    // 1) 实时轮询（一次性抓取，多目标扇出）
    if cfg_bool(cfg, "realtime_enabled", true) && aihot_enabled(cfg) {
        let slow = slow_left(ctx).await > 0;
        let poll_s = effective_poll_seconds(cfg, slow);
        let last_poll: i64 = ctx
            .kv_get("last_poll")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if now - last_poll >= poll_s as i64 {
            let left = backoff_left(ctx).await;
            if left > 0 {
                let _ = ctx.kv_set("last_poll", json!(now)).await;
                out.insert("poll".into(), json!({"skipped": "backoff", "left": left}));
            } else if !quota_allow_auto(ctx, cfg, 2).await {
                let _ = ctx.kv_set("last_poll", json!(now)).await;
                out.insert("poll".into(), json!({"skipped": "quota"}));
            } else {
                match poll_all_targets(ctx, cfg, false).await {
                    Ok(n) => {
                        out.insert("poll".into(), json!({"ok": true, "sent": n}));
                    }
                    Err(e) => {
                        let safe: String = e.chars().take(140).collect();
                        out.insert("poll".into(), json!({"ok": false, "error": safe}));
                    }
                }
            }
        }
    }
    // 2) 定时档
    if cfg_bool(cfg, "schedule_enabled", true) && aihot_enabled(cfg) {
        run_slots_all(ctx, cfg).await;
    }
    // 3) 额度重置（status + revision，每 reset_check_minutes 一次）
    if cfg_bool(cfg, "resets_enabled", true) && aihot_enabled(cfg) {
        let interval = reset_check_minutes(cfg) * 60;
        let last_resets: i64 = ctx
            .kv_get("last_resets")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if now - last_resets >= interval as i64 - 5 {
            let _ = ctx.kv_set("last_resets", json!(now)).await;
            if quota_allow_auto(ctx, cfg, 6).await {
                let res = check_resets(ctx, cfg).await;
                out.insert("resets".into(), res);
            } else {
                out.insert("resets".into(), json!({"ok": true, "skipped": "quota"}));
            }
        }
    }
    Value::Object(out)
}

async fn run_digest_tick(ctx: &PluginContext, cfg: &Value) -> Value {
    let now = now_secs();
    let interval = cfg_u64(cfg, "interval_seconds", 3600).max(30);
    let last: i64 = ctx
        .kv_get("last_digest")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    if now - last < interval as i64 - 5 {
        return json!({"ok": true, "skipped": "recent_digest"});
    }
    let _ = ctx.kv_set("last_digest", json!(now)).await;
    match digest_rss_all(ctx, cfg, None).await {
        Ok((n, errors)) => {
            if !errors.is_empty() {
                ctx.log("warn", &format!("RSS digest errors: {}", errors.join("; ")));
            }
            json!({"ok": errors.is_empty(), "sent": n, "errors": errors})
        }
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
}

async fn dispatch_schedule_job(ctx: &PluginContext, cfg: &Value, job: &JobEnvelope) -> Value {
    let phase = job
        .payload
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or("");
    match phase {
        "tick" | "watch" | "slots" => run_tick(ctx, cfg).await,
        "digest" => run_digest_tick(ctx, cfg).await,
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
                .unwrap_or("tick");
            let tpart = event
                .payload
                .get("target")
                .and_then(Value::as_str)
                .unwrap_or("global");
            // 同一 phase 全局唯一 op_key：防止多个锚点/上一轮未结束时并发重复执行
            let op_key = format!(
                "tick:{phase}:{}",
                if tpart == "global" { "global" } else { tpart }
            );
            let opts = json!({
                "max_attempts": 1, "deadline_ms": 240_000, "priority": 5,
                "op_key": op_key,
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
                | "ai厂商"
                | "ai模型"
                | "ai重置"
                | "ai羊毛"
                | "ai免费额度"
                | "ai免费"
                | "ai研究"
                | "ai数据月报"
        );

        if needs_aihot && !aihot_enabled(&cfg) {
            let _ = ctx.send_text("AIHOT 未启用：请在「AI 资讯」配置中开启「启用 AIHOT 资讯源」（aihot_enabled）后再使用。").await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if name == "ai搜索" && args.is_empty() {
            let command = command_ref(ctx, "ai搜索");
            let _ = ctx
                .send_text(&format!(
                    "用法：{command} <关键词> [24h|7d]，例如：{command} 推理模型"
                ))
                .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        if name == "ai重置" && reset_providers(args).is_empty() {
            let command = command_ref(ctx, "ai重置");
            let _ = ctx
                .send_text(
                    &format!(
                        "用法：{command} [Codex|Claude|Antigravity|Grok Bot|MiniMax]，留空查看全部。"
                    ),
                )
                .await;
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }

        if needs_aihot {
            let target = event_current_target(&event);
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

        let current = event_current_target(&event);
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
        let latest = ctx
            .kv_get("latest_items")
            .await
            .ok()
            .flatten()
            .unwrap_or(json!([]));
        let reset_summary = ctx
            .kv_get("reset_summary")
            .await
            .ok()
            .flatten()
            .unwrap_or(json!({}));
        Ok(json!({
            "targets": targets, "disabled": disabled, "disabled_targets": disabled, "prefs": prefs,
            "group_preferences": cfg.get("group_preferences").cloned().unwrap_or(json!({})),
            "feeds": cfg_list(&cfg, "feeds"), "platform": default_platform(&cfg),
            "aihot_base": cfg_str(&cfg, "aihot_base", "https://aihot.news"),
            "aihot_enabled": aihot_enabled(&cfg),
            "seen_count": seen, "poll_seconds": poll_seconds(&cfg),
            "quota_used": quota_used(ctx).await,
            "quota_budget": hourly_request_budget(&cfg),
            "quota_hard_limit": QUOTA_HARD_LIMIT,
            "slow_left": slow_left(ctx).await,
            "last_poll": ctx.kv_get("last_poll").await.ok().flatten().unwrap_or(json!(0)),
            "last_error": ctx.kv_get("last_error").await.ok().flatten().unwrap_or(json!("")),
            "backoff_left": backoff_left(ctx).await,
            "reset_summary": reset_summary,
            "design_version": card::DESIGN_VERSION,
            "recent_items": recent,
            "latest_items": latest,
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
                let _ = ctx.kv_del("seen_titles").await;
                Ok(json!({"ok": true, "cleared": "seen"}))
            }
            "poll_now" => {
                if !aihot_enabled(&cfg) {
                    return Ok(
                        json!({"ok": false, "new_items": 0, "sent": 0, "errors": ["AIHOT 未启用"], "skipped": "aihot_disabled"}),
                    );
                }
                if backoff_left(ctx).await > 0 {
                    return Ok(
                        json!({"ok": false, "sent": 0, "errors": ["AIHOT 冷却中"], "skipped": "backoff"}),
                    );
                }
                if !quota_allow_manual(ctx, 2).await {
                    return Ok(
                        json!({"ok": false, "sent": 0, "errors": ["AIHOT 请求配额已用尽"], "skipped": "quota"}),
                    );
                }
                match poll_all_targets(ctx, &cfg, true).await {
                    Ok(n) => Ok(json!({"ok": true, "new_items": n, "sent": n})),
                    Err(e) => Ok(json!({"ok": false, "sent": 0, "errors": [e]})),
                }
            }
            "digest" | "digest_now" => {
                let list: Vec<Target> = targets
                    .into_iter()
                    .filter(|t| !target_disabled(&disabled, t))
                    .collect();
                if list.is_empty() {
                    return Ok(json!({"ok": false, "sent": 0, "errors": ["没有可用推送目标"]}));
                }
                let has_feeds = !cfg_list(&cfg, "feeds").is_empty();
                if has_feeds {
                    match digest_rss_all(ctx, &cfg, None).await {
                        Ok((sent, errors)) => Ok(
                            json!({"ok": errors.is_empty(), "sent": sent, "ok_targets": if errors.is_empty() { list.len() } else { 0 }, "failed_targets": errors.len(), "errors": errors}),
                        ),
                        Err(e) => Ok(json!({"ok": false, "sent": 0, "errors": [e]})),
                    }
                } else {
                    // 无 RSS：一次性抓取精选（手动预算），按目标分类过滤并做跨轮去重
                    if !quota_allow_manual(ctx, 2).await {
                        return Ok(
                            json!({"ok": false, "sent": 0, "errors": ["AIHOT 请求配额已用尽"]}),
                        );
                    }
                    let window = cfg_str(&cfg, "window", "24h");
                    let max_items = cfg_u64(&cfg, "max_items", 5).clamp(1, 50) as usize;
                    let fetch_n = (max_items as u64).max(limit(&cfg)).max(30).clamp(1, 100);
                    match fetch_items_shared(
                        ctx, &cfg, "selected", &window, "", "", fetch_n, true, true,
                    )
                    .await
                    {
                        Ok(Some(items)) => {
                            let mut seen = load_seen(ctx, dedupe_days_val(&cfg)).await;
                            let mut titles_map = load_seen_titles(ctx, dedupe_days_val(&cfg)).await;
                            let now = now_secs();
                            let title = cfg_str(&cfg, "title", "AI 资讯");
                            let prefs = load_prefs(ctx).await;
                            let mut sent = 0usize;
                            let mut ok_targets = 0usize;
                            let mut errors = Vec::new();
                            let mut pace_budget = 6_000u64;
                            let mut delivered_any = false;
                            for target in &list {
                                if delivered_any && !pace_step(&cfg, &mut pace_budget).await {
                                    break;
                                }
                                let pref = merged_pref(&cfg, &prefs, target);
                                let cat = eff_category(&pref, &cfg);
                                let prefix = seen_prefix(target);
                                let tkey = target_base_key(target);
                                let seen_titles: Vec<String> = titles_map
                                    .get(&tkey)
                                    .map(|v| v.iter().map(|x| x.k.clone()).collect())
                                    .unwrap_or_default();
                                let chosen: Vec<Item> = items
                                    .iter()
                                    .filter(|it| {
                                        cat.is_empty() || normalize_category(&it.category) == cat
                                    })
                                    .filter(|it| !seen_has(&seen, &prefix, &seen_key(it, true)))
                                    .filter(|it| {
                                        !fold_enabled(&cfg)
                                            || !matches_seen_title(&it.title, &seen_titles)
                                    })
                                    .take(max_items)
                                    .cloned()
                                    .collect();
                                if chosen.is_empty() {
                                    ok_targets += 1;
                                    continue;
                                }
                                let op_id = batch_op_id("digest", target, &chosen);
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
                                    Ok(n) => {
                                        let delivered = n.min(chosen.len());
                                        delivered_any = true;
                                        sent += delivered;
                                        ok_targets += 1;
                                        for it in &chosen[..delivered] {
                                            seen_put(&mut seen, &prefix, &seen_key(it, true), now);
                                            titles_map.entry(tkey.clone()).or_default().push(
                                                SeenTitle {
                                                    k: norm_title(&it.title),
                                                    at: now,
                                                },
                                            );
                                        }
                                    }
                                    Err(e) => {
                                        errors.push(format!("{}: {}", target.masked(), e.code))
                                    }
                                }
                            }
                            store_seen(ctx, &mut seen).await;
                            store_seen_titles(ctx, &mut titles_map).await;
                            Ok(
                                json!({"ok": errors.is_empty(), "sent": sent, "ok_targets": ok_targets, "failed_targets": errors.len(), "errors": errors}),
                            )
                        }
                        Ok(None) => Ok(
                            json!({"ok": true, "sent": 0, "ok_targets": list.len(), "errors": []}),
                        ),
                        Err(e) => Ok(json!({"ok": false, "sent": 0, "errors": [e]})),
                    }
                }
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
                let (kind, _slot_name): (&str, String) = match slot_raw {
                    "daily" => ("daily", "daily".into()),
                    "weekly" => ("weekly", "weekly".into()),
                    "monthly" => ("monthly", "monthly".into()),
                    "hot" | "hot_topics" => ("hot", "hot".into()),
                    "brief" => (
                        "brief",
                        format!("brief-now-{}", RUN_SEQ.fetch_add(1, Ordering::Relaxed)),
                    ),
                    s if s.starts_with("brief-") => ("brief", format!("brief-{s}")),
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
                        .iter()
                        .filter(|t| !target_disabled(&disabled, t))
                        .cloned()
                        .collect(),
                };
                if list.is_empty() {
                    return Ok(
                        json!({"ok": false, "sent": 0, "errors": ["没有可用推送目标，请先在配置 targets 中添加目标，或在 params.target 指定目标"]}),
                    );
                }
                if !quota_allow_manual(ctx, 2).await {
                    return Ok(json!({"ok": false, "sent": 0, "errors": ["AIHOT 请求配额已用尽"]}));
                }
                let data = match fetch_slot_data(ctx, &cfg, kind, true).await {
                    Ok(d) => d,
                    Err(e) => {
                        return Ok(
                            json!({"ok": false, "sent": 0, "errors": [format!("AIHOT 抓取失败：{e}")]}),
                        );
                    }
                };
                let mut sent = 0usize;
                let mut ok_targets = 0usize;
                let mut errors = Vec::new();
                let mut notes = Vec::new();
                let mut pace_budget = 8_000u64;
                let mut delivered_any = false;
                for target in &list {
                    if delivered_any && !pace_step(&cfg, &mut pace_budget).await {
                        break;
                    }
                    match execute_slot_with(ctx, &cfg, target, kind, true, &data).await {
                        SlotExec::Sent(n) => {
                            delivered_any = true;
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
            "resets_now" => {
                if !aihot_enabled(&cfg) {
                    return Ok(
                        json!({"ok": false, "errors": ["AIHOT 未启用"], "skipped": "aihot_disabled"}),
                    );
                }
                let res = check_resets(ctx, &cfg).await;
                Ok(res)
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
                let lim = limit(&cfg);
                match fetch_items_shared(ctx, &cfg, "selected", &window, &cat, "", lim, true, true)
                    .await
                {
                    Ok(Some(items)) => {
                        update_latest_items(ctx, &items).await;
                        let latest = ctx
                            .kv_get("latest_items")
                            .await
                            .ok()
                            .flatten()
                            .unwrap_or(json!([]));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, phase: &str, status: &str) -> aihot::ResetEventView {
        aihot::ResetEventView {
            id: id.into(),
            title: format!("event {id}"),
            status: status.into(),
            phase: phase.into(),
            phase_zh: "测试".into(),
            tone: "accent".into(),
            display_label: "重置卡发放".into(),
            kind_type: "reset_credit".into(),
            schedule_label: "北京时间 12 月 30 日 10:00".into(),
            audience: "Pro、Max".into(),
            products: "所有模型".into(),
            redeem_before: "12-31 23:59".into(),
            post_text: "原文".into(),
            link: "https://aihot.news/codex-reset".into(),
            ..Default::default()
        }
    }

    #[test]
    fn reset_feed_alerts_upcoming_once_then_confirmed_once() {
        let mut store = Map::new();
        // 首次初始化：历史事件不提醒
        let first = apply_reset_feed(&mut store, &[ev("e1", "completed", "confirmed")], 100);
        assert!(first.is_empty());

        // 新预告：提醒一次
        let a = apply_reset_feed(
            &mut store,
            &[
                ev("e2", "in_progress", "announced"),
                ev("e1", "completed", "confirmed"),
            ],
            200,
        );
        assert_eq!(a.len(), 1);
        assert!(!a[0].0);
        assert_eq!(a[0].1.id, "e2");

        // 同一状态重复检查：不重复提醒
        let b = apply_reset_feed(
            &mut store,
            &[
                ev("e2", "in_progress", "announced"),
                ev("e1", "completed", "confirmed"),
            ],
            300,
        );
        assert!(b.is_empty());

        // 完成：再提醒一次（confirmed=true）
        let c = apply_reset_feed(
            &mut store,
            &[
                ev("e2", "completed", "confirmed"),
                ev("e1", "completed", "confirmed"),
            ],
            400,
        );
        assert_eq!(c.len(), 1);
        assert!(c[0].0);
        assert_eq!(c[0].1.id, "e2");

        // 之后不再提醒
        let d = apply_reset_feed(&mut store, &[ev("e2", "completed", "confirmed")], 500);
        assert!(d.is_empty());
    }

    #[test]
    fn reset_feed_ignores_unverified_expired_status() {
        let mut store = Map::new();
        apply_reset_feed(&mut store, &[], 100);
        let alerts = apply_reset_feed(
            &mut store,
            &[ev("old", "unverified", "expired_unconfirmed")],
            200,
        );
        assert!(alerts.is_empty());
    }

    #[test]
    fn reset_event_json_roundtrip_preserves_v2_fields() {
        let e = ev("r1", "mostly", "announced");
        let j = reset_ev_to_json(&e, "Codex", "额度重置进展", "codex:r1:upcoming", 123);
        let back = reset_ev_from_json(&j);
        assert_eq!(back.id, "r1");
        assert_eq!(back.phase, "mostly");
        assert_eq!(back.phase_zh, e.phase_zh);
        assert_eq!(back.tone, "accent");
        assert_eq!(back.display_label, "重置卡发放");
        assert_eq!(back.audience, "Pro、Max");
        assert_eq!(back.products, "所有模型");
        assert_eq!(back.redeem_before, "12-31 23:59");
        assert_eq!(back.kind_type, "reset_credit");
    }

    #[test]
    fn config_defaults_and_clamps() {
        let empty = json!({});
        assert_eq!(cfg::card_scale(&empty), 2.0);
        assert_eq!(cfg::poll_seconds(&empty), 60);
        assert_eq!(cfg::poll_seconds(&json!({"poll_seconds": 5})), 60);
        assert_eq!(
            cfg::reset_check_minutes(&json!({"reset_check_minutes": 1})),
            10
        );
        assert_eq!(cfg::hourly_request_budget(&empty), 120);
        assert_eq!(
            cfg::hourly_request_budget(&json!({"hourly_request_budget": 999})),
            150
        );
        assert_eq!(cfg::limit(&json!({"limit": 999})), 100);
        assert_eq!(cfg::free_tokens_max_items(&empty), 18);
        // 旧配置 card_scale=3 保持兼容在 1..=4 内
        assert_eq!(cfg::card_scale(&json!({"card_scale": 3})), 3.0);
    }

    #[test]
    fn provider_alias_resolves_common_names() {
        assert_eq!(provider_alias("阿里"), Some("alibaba"));
        assert_eq!(provider_alias("通义千问"), Some("alibaba"));
        assert_eq!(provider_alias("月之暗面"), Some("moonshot"));
        assert_eq!(provider_alias("DeepSeek"), Some("deepseek"));
        assert_eq!(provider_alias("Anthropic"), Some("anthropic"));
        assert_eq!(provider_alias("不存在厂商"), None);
    }

    #[test]
    fn board_variant_and_slug_parse() {
        assert_eq!(board_variant("开源"), Some("open-weights"));
        assert_eq!(board_variant("国产榜"), Some("domestic"));
        assert_eq!(board_variant("性价比"), Some("value"));
        assert_eq!(board_variant("编程"), None);
        assert_eq!(board_slug("编程").0, "coding");
        assert_eq!(board_slug("知识问答").0, "knowledge");
        assert_eq!(board_slug("综合").0, "");
    }

    #[test]
    fn report_period_covers_date_bounds() {
        let mut r = aihot::parse_report(
            &serde_json::from_str(include_str!("../tests/fixtures/weekly.json")).unwrap(),
            "weekly",
        );
        assert!(report_period_covers(&r, "2026-12-24"));
        assert!(!report_period_covers(&r, "2026-12-31"));
        r.period_start.clear();
        assert!(!report_period_covers(&r, "2026-12-24"));
    }

    #[test]
    fn pace_budget_respects_cap() {
        // 预算为 0 时不等待且返回 false
        let mut budget = 0u64;
        let cfg = json!({"send_interval_seconds": 0, "send_interval_max_seconds": 0});
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            assert!(!pace_step(&cfg, &mut budget).await);
        });
    }
}
