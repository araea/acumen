mod aihot;
mod card;

use aihot::*;
use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext, Target};
use serde_json::{Value, json};

fn aihot_enabled(cfg: &Value) -> bool {
    if cfg.get("aihot_enabled").and_then(Value::as_bool).unwrap_or(false) { return true; }
    let old_style = cfg.get("groups").and_then(Value::as_array).is_some()
        || cfg.get("private_users").and_then(Value::as_array).is_some()
        || cfg.get("realtime").is_some();
    old_style
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn clean_text(raw: &str) -> String {
    let s = raw.replace("<![CDATA[", "").replace("]]>", "");
    let mut out = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        if ch == '<' { in_tag = true; }
        else if ch == '>' { in_tag = false; }
        else if !in_tag { out.push(ch); }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn xml_text(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = block.find(&open)?;
    let gt = block[start..].find('>')? + start;
    let rest = &block[gt + 1..];
    let close = format!("</{tag}>");
    let end = rest.find(&close)?;
    let text = clean_text(&rest[..end]);
    if text.is_empty() { None } else { Some(text) }
}

fn xml_attr(block: &str, tag: &str, attr: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = block.find(&open)?;
    let gt = block[start..].find('>')? + start;
    let head = &block[start..gt];
    let needle = format!("{attr}=");
    let pos = head.find(&needle)? + needle.len();
    let quote = head[pos..].chars().next()?;
    let rest = &head[pos + 1..];
    let end = rest.find(quote)?;
    Some(rest[..end].trim().to_string())
}

fn parse_rss(xml: &str) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut rest = xml;
    loop {
        let item_at = rest.find("<item");
        let entry_at = rest.find("<entry");
        let (tag, start) = match (item_at, entry_at) {
            (Some(a), Some(b)) if a <= b => ("item", a),
            (Some(a), None) => ("item", a),
            (_, Some(b)) => ("entry", b),
            (None, None) => break,
        };
        let close = format!("</{tag}>");
        let Some(rel_end) = rest[start..].find(&close) else { break; };
        let block = &rest[start..start + rel_end];
        rest = &rest[start + rel_end + close.len()..];
        let Some(title) = xml_text(block, "title") else { continue; };
        let link = xml_text(block, "link").or_else(|| xml_attr(block, "link", "href")).unwrap_or_default();
        let summary = xml_text(block, "description").or_else(|| xml_text(block, "summary")).or_else(|| xml_text(block, "content")).unwrap_or_default();
        let summary: String = summary.chars().take(180).collect();
        if items.iter().all(|it| it.title != title) {
            items.push(Item { title, link, summary, ..Default::default() });
        }
    }
    items
}

fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(default).to_string()
}
fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}
fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}
fn cfg_list(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

fn default_platform(cfg: &Value) -> String {
    let raw = cfg_str(cfg, "platform", "red");
    if raw.trim().is_empty() { "red".into() } else { raw.trim().to_ascii_lowercase() }
}

fn parse_raw_target(cfg: &Value, raw: &str) -> Result<Target, String> {
    let platform = default_platform(cfg);
    Target::parse(raw, &platform, "group")
}

async fn effective_targets(ctx: &PluginContext, cfg: &Value) -> Vec<Target> {
    let platform = default_platform(cfg);
    let mut targets: Vec<Target> = Vec::new();
    if let Some(Value::Array(list)) = ctx.kv_get("custom_targets").await.ok().flatten() {
        for value in &list {
            match Target::from_value(value, &platform, "group") {
                Ok(target) => targets.push(target),
                Err(error) => ctx.log("warn", &format!("ignore invalid custom target: {error}")),
            }
        }
    } else {
        if let Some(list) = cfg.get("targets").and_then(Value::as_array) {
            for value in list {
                match Target::from_value(value, &platform, "group") {
                    Ok(target) => targets.push(target),
                    Err(error) => ctx.log("warn", &format!("ignore invalid target: {error}")),
                }
            }
        }
        for group in cfg_list(cfg, "groups") {
            match Target::group(&platform, &group) {
                Ok(target) => targets.push(target),
                Err(error) => ctx.log("warn", &format!("ignore invalid group target: {error}")),
            }
        }
        for user in cfg_list(cfg, "private_users") {
            match Target::private(&platform, &user) {
                Ok(target) => targets.push(target),
                Err(error) => ctx.log("warn", &format!("ignore invalid private target: {error}")),
            }
        }
    }
    targets.sort_by(|a, b| a.key().cmp(&b.key()));
    targets.dedup_by(|a, b| a.key() == b.key());
    targets
}

fn target_slot(key: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in key.as_bytes() { h ^= *b as u64; h = h.wrapping_mul(1099511628211); }
    format!("{:x}", h & 0xffffffff)
}

fn batch_op_id(prefix: &str, target: &Target, items: &[Item]) -> String {
    let mut seed = format!("{prefix}|{}", target.key());
    for item in items {
        seed.push('|');
        seed.push_str(&seen_key(item, true));
    }
    format!("ai:{prefix}:{:016x}", {
        let mut h: u64 = 1469598103934665603;
        for b in seed.as_bytes() { h ^= *b as u64; h = h.wrapping_mul(1099511628211); }
        h
    })
}

fn is_target_error(error: &ProtoError) -> bool {
    matches!(error.code.as_str(),
        "not_connected" | "ambiguous_target" | "target_platform_required" |
        "permission_denied" | "cross_channel_denied" | "cross_scope_denied" |
        "scope_denied" | "bad_params" | "bad_token" | "stale_token")
}

fn target_disabled(disabled: &[String], target: &Target) -> bool {
    let key = target.key();
    let legacy = target.legacy_key();
    disabled.iter().any(|t| t == &key || t == &legacy)
}

fn pref_for<'a>(prefs: &'a serde_json::Map<String, Value>, target: &Target) -> Option<&'a Value> {
    prefs.get(&target.key()).or_else(|| prefs.get(&target.legacy_key()))
}

fn beijing_now() -> chrono::DateTime<chrono::FixedOffset> {
    let offset = chrono::FixedOffset::east_opt(8 * 3600).unwrap();
    chrono::Utc::now().with_timezone(&offset)
}

async fn send_to_target(ctx: &PluginContext, target: &Target, text: &str, op_id: &str) -> Result<Value, ProtoError> {
    ctx.send_to_explicit(target, text, None, op_id).await
}

fn seen_key(item: &Item, aihot_mode: bool) -> String {
    if aihot_mode { return item_key(item); }
    if !item.link.is_empty() { return item.link.clone(); }
    format!("title:{}", item.title)
}

async fn load_seen(ctx: &PluginContext, dedupe_days: i64) -> serde_json::Map<String, Value> {
    let mut seen = ctx.kv_get("seen").await.ok().flatten().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let cutoff = now_secs() - dedupe_days.clamp(1, 90) * 86400;
    seen.retain(|_, v| v.as_i64().unwrap_or(0) >= cutoff);
    seen
}

async fn load_prefs(ctx: &PluginContext) -> serde_json::Map<String, Value> {
    ctx.kv_get("prefs").await.ok().flatten().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn in_quiet_range(start: &str, end: &str) -> bool {
    if start.is_empty() || end.is_empty() { return false; }
    let now = beijing_now().format("%H:%M").to_string();
    let (now, start_cmp, end_cmp) = (now.as_str(), start, end);
    if start_cmp <= end_cmp { now >= start_cmp && now < end_cmp } else { now >= start_cmp || now < end_cmp }
}

fn target_prefs<'a>(prefs: &'a serde_json::Map<String, Value>, target: &str) -> Option<&'a Value> {
    prefs.get(target)
}

async fn ensure_schedules(ctx: &PluginContext, cfg: &Value) {
    if !cfg_bool(cfg, "enabled", true) || !aihot_enabled(cfg) && cfg_list(cfg, "feeds").is_empty() {
        let old: Vec<String> = ctx.kv_get("scheduled_targets").await.ok().flatten()
            .and_then(|v| v.as_array().cloned()).unwrap_or_default()
            .iter().filter_map(Value::as_str).map(str::to_string).collect();
        for gone in &old {
            let slot = target_slot(gone);
            let _ = ctx.schedule_cancel(&format!("digest-{slot}")).await;
            let _ = ctx.schedule_cancel(&format!("watch-{slot}")).await;
        }
        if !old.is_empty() { let _ = ctx.kv_set("scheduled_targets", json!([])).await; }
        return;
    }
    let targets = effective_targets(ctx, cfg).await;
    let keys: Vec<String> = targets.iter().map(Target::key).collect();
    let feeds = cfg_list(cfg, "feeds");
    let aihot = aihot_enabled(cfg);
    let interval = cfg_u64(cfg, "interval_seconds", 3600).max(30);
    let poll = cfg_u64(cfg, "poll_seconds", 60).max(30);
    let old: Vec<String> = ctx.kv_get("scheduled_targets").await.ok().flatten()
        .and_then(|v| v.as_array().cloned()).unwrap_or_default()
        .iter().filter_map(Value::as_str).map(str::to_string).collect();
    for gone in old.iter().filter(|t| !keys.contains(t)) {
        let slot = target_slot(gone);
        let _ = ctx.schedule_cancel(&format!("digest-{slot}")).await;
        let _ = ctx.schedule_cancel(&format!("watch-{slot}")).await;
    }
    for target in &targets {
        let key = target.key();
        let slot = target_slot(&key);
        if !feeds.is_empty() {
            let payload = json!({"phase": "digest", "target": key});
            if let Err(e) = ctx.schedule_set_target(&format!("digest-{slot}"), interval, target, payload).await {
                ctx.log("warn", &format!("schedule digest for {} failed: {} ({})", target.masked(), e.code, e.message));
            }
        }
        if aihot {
            let payload = json!({"phase": "watch", "target": key});
            if let Err(e) = ctx.schedule_set_target(&format!("watch-{slot}"), poll, target, payload).await {
                ctx.log("warn", &format!("schedule watch for {} failed: {} ({})", target.masked(), e.code, e.message));
            }
        }
    }
    let _ = ctx.kv_set("scheduled_targets", json!(keys)).await;
}

async fn digest_rss(ctx: &PluginContext, cfg: &Value, target: &Target) -> Result<usize, String> {
    let feeds = cfg_list(cfg, "feeds");
    let mut items: Vec<Item> = Vec::new();
    for feed in &feeds {
        match ctx.http_get(feed, 512 * 1024).await {
            Ok(value) => {
                let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
                let body = value.get("body").and_then(Value::as_str).unwrap_or("");
                if status == 200 { items.extend(parse_rss(body)); }
                else { ctx.log("warn", &format!("feed {feed} HTTP {status}")); }
            }
            Err(e) => ctx.log("warn", &format!("feed {feed} failed: {e}")),
        }
    }
    if items.is_empty() { return Ok(0); }
    let mut seen = load_seen(ctx, cfg.get("dedupe_days").and_then(Value::as_i64).unwrap_or(14)).await;
    let fresh: Vec<Item> = items.into_iter().filter(|it| !seen.contains_key(&seen_key(it, false))).collect();
    let max_items = cfg_u64(cfg, "max_items", 5).clamp(1, 20) as usize;
    let chosen: Vec<Item> = fresh.into_iter().take(max_items).collect();
    if chosen.is_empty() { return Ok(0); }
    let title = cfg_str(cfg, "title", "AI 资讯");
    let include_summary = cfg_bool(cfg, "include_summary", true);
    let text = items_text(&title, &chosen, include_summary);
    let op_id = batch_op_id("digest", target, &chosen);
    send_to_target(ctx, target, &text, &op_id).await.map_err(|e| format!("{} ({})", e.code, if is_target_error(&e) { target.masked() } else { e.message }))?;
    let now = now_secs();
    for item in &chosen { seen.insert(seen_key(item, false), json!(now)); }
    let _ = ctx.kv_set("seen", Value::Object(seen)).await;
    Ok(chosen.len())
}

async fn fetch_items(ctx: &PluginContext, cfg: &Value, mode: &str, window: &str, category: &str, query: &str, poll: bool) -> Result<Option<Vec<Item>>, String> {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let limit = cfg_u64(cfg, "limit", 10).clamp(1, 50);
    let mut path = format!("/api/v1/items?mode={}&window={}&by=timeline&limit={}", uri_encode(mode), uri_encode(window), limit);
    if !category.is_empty() { path.push_str(&format!("&category={}", uri_encode(category))); }
    if !query.is_empty() { path.push_str(&format!("&q={}", uri_encode(query))); }
    let cache = if poll { Some("items") } else { None };
    match get_json(ctx, &base, &path, cache, poll).await? {
        None => Ok(None),
        Some(value) => {
            let items = parse_items_value(&value);
            let items = if cfg_bool(cfg, "fold_same_event", true) { fold_items(items) } else { items };
            Ok(Some(items))
        }
    }
}

async fn poll_aihot(ctx: &PluginContext, cfg: &Value, target: &Target) -> Result<usize, String> {
    let left = backoff_left(ctx).await;
    if left > 0 { return Err(format!("AIHOT backoff {left}s")); }
    let prefs = load_prefs(ctx).await;
    let pref = pref_for(&prefs, target);
    if pref.and_then(|p| p.get("realtime")).and_then(Value::as_bool) == Some(false) { return Ok(0); }
    let mode = pref.and_then(|p| p.get("mode")).and_then(Value::as_str).filter(|s| !s.is_empty())
        .unwrap_or(&cfg_str(cfg, "mode", "selected")).to_string();
    let category = pref.and_then(|p| p.get("category")).and_then(Value::as_str)
        .filter(|s| !s.is_empty() && *s != "all").map(str::to_string)
        .unwrap_or_else(|| cfg_str(cfg, "category", ""));
    let Some(items) = fetch_items(ctx, cfg, &mode, "24h", &category, "", true).await? else {
        let _ = ctx.kv_set("last_poll", json!(now_secs())).await;
        return Ok(0);
    };
    let latest: Vec<Value> = items.iter().take(12).map(|it| json!({"title": it.title, "link": it.link, "source": it.source, "published_at": it.published_at})).collect();
    let _ = ctx.kv_set("latest_items", Value::Array(latest)).await;
    let _ = ctx.kv_set("last_poll", json!(now_secs())).await;
    let mut seen = load_seen(ctx, cfg.get("dedupe_days").and_then(Value::as_i64).unwrap_or(14)).await;
    let mut fresh: Vec<Item> = items.into_iter().filter(|it| !seen.contains_key(&seen_key(it, true))).collect();
    if fresh.is_empty() { return Ok(0); }
    let qs = pref.and_then(|p| p.get("quiet_start")).and_then(Value::as_str).unwrap_or("").to_string();
    let qe = pref.and_then(|p| p.get("quiet_end")).and_then(Value::as_str).unwrap_or("").to_string();
    let qs = if qs.is_empty() { cfg_str(cfg, "quiet_start", "") } else { qs };
    let qe = if qe.is_empty() { cfg_str(cfg, "quiet_end", "") } else { qe };
    if in_quiet_range(&qs, &qe) { return Ok(0); }
    let limit = cfg_u64(cfg, "limit", 10).clamp(1, 50) as usize;
    fresh.truncate(limit);
    let title = cfg_str(cfg, "title", "AI 资讯");
    let card_title = format!("⚡ {title}速报");
    let card_enabled = cfg_bool(cfg, "card_enabled", true);
    let op_id = batch_op_id("brief", target, &fresh);
    let mut card_sent = false;
    if card_enabled {
        match card::send_items_card(ctx, cfg, "brief", &card_title, &fresh, target, &op_id).await {
            Ok(ids) if !ids.is_empty() => { card_sent = true; ctx.log("info", &format!("news card sent {} ({})", ids.join(","), card_title)); }
            Ok(_) => { ctx.log("warn", &format!("news card produced no message id for {}; falling back to text", target.masked())); }
            Err(error) => {
                if is_target_error(&error) {
                    ctx.log("warn", &format!("news push skipped for {}: {} ({})", target.masked(), error.code, error.message));
                    return Err(format!("target {} unresolved: {}", target.masked(), error.code));
                }
                ctx.log("warn", &format!("news card for {} failed, falling back to text: {}", target.masked(), error));
            }
        }
    }
    if !card_sent {
        let text = items_text(&card_title, &fresh, cfg_bool(cfg, "include_summary", true));
        send_to_target(ctx, target, &text, &op_id).await.map_err(|e| {
            if is_target_error(&e) {
                ctx.log("warn", &format!("news push skipped for {}: {} ({})", target.masked(), e.code, e.message));
                format!("target {} unresolved: {}", target.masked(), e.code)
            } else {
                e.to_string()
            }
        })?;
    }
    let now = now_secs();
    for item in &fresh { seen.insert(seen_key(item, true), json!(now)); }
    let _ = ctx.kv_set("seen", Value::Object(seen)).await;
    let _ = ctx.kv_set("last_error", json!("")).await;
    Ok(fresh.len())
}

fn hm_between(hm: &str, start: &str, end: &str) -> bool { hm >= start && hm < end }

async fn slot_done(ctx: &PluginContext, key: &str, legacy: &str) -> bool {
    if ctx.kv_get(key).await.ok().flatten().is_some() { return true; }
    legacy != key && ctx.kv_get(legacy).await.ok().flatten().is_some()
}

async fn send_slot(ctx: &PluginContext, target: &Target, slot_name: &str, key: &str, legacy: &str, text: String) -> bool {
    let op_id = format!("ai:slot:{}", target_slot(&format!("{key}|{slot_name}")));
    match send_to_target(ctx, target, &text, &op_id).await {
        Ok(_) => { let _ = ctx.kv_set(key, json!(now_secs())).await; let _ = legacy; true }
        Err(e) => {
            if is_target_error(&e) {
                ctx.log("warn", &format!("slot {slot_name} skipped for {}: {} ({})", target.masked(), e.code, e.message));
            } else {
                ctx.log("warn", &format!("slot {slot_name} send failed for {}: {}", target.masked(), e.code));
            }
            false
        }
    }
}

async fn run_slots(ctx: &PluginContext, cfg: &Value, target: &Target) {
    if !cfg_bool(cfg, "schedule_enabled", true) || !aihot_enabled(cfg) { return; }
    use chrono::Datelike;
    let now = beijing_now();
    let hm = now.format("%H:%M").to_string();
    let date = now.format("%Y-%m-%d").to_string();
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let key_for = |slot: &str| format!("slot:{}:{slot}:{date}", target.key());
    let legacy_for = |slot: &str| format!("slot:{}:{slot}:{date}", target.legacy_key());
    if hm_between(&hm, "08:20", "08:35") {
        let (key, legacy) = (key_for("daily"), legacy_for("daily"));
        if !slot_done(ctx, &key, &legacy).await {
            if let Ok(Some(v)) = get_json(ctx, &base, "/api/v1/dailies/latest", None, false).await {
                let _ = send_slot(ctx, target, "daily", &key, &legacy, report_text("日报", &v)).await;
            }
        }
    }
    if now.weekday() == chrono::Weekday::Mon && hm_between(&hm, "10:40", "10:55") {
        let (key, legacy) = (key_for("weekly"), legacy_for("weekly"));
        if !slot_done(ctx, &key, &legacy).await {
            if let Ok(Some(v)) = get_json(ctx, &base, "/api/v1/weeklies/latest", None, false).await {
                let _ = send_slot(ctx, target, "weekly", &key, &legacy, report_text("周报", &v)).await;
            }
        }
    }
    if now.day() == 1 && hm_between(&hm, "10:50", "11:05") {
        let (key, legacy) = (key_for("monthly"), legacy_for("monthly"));
        if !slot_done(ctx, &key, &legacy).await {
            if let Ok(Some(v)) = get_json(ctx, &base, "/api/v1/monthlies/latest", None, false).await {
                let _ = send_slot(ctx, target, "monthly", &key, &legacy, report_text("月报", &v)).await;
            }
        }
    }
    for (slot, start, end, label) in [("digest-noon", "12:50", "13:05", "精选速递"), ("digest-night", "20:10", "20:25", "精选速递")] {
        if !hm_between(&hm, start, end) { continue; }
        let (key, legacy) = (key_for(slot), legacy_for(slot));
        if slot_done(ctx, &key, &legacy).await { continue; }
        let window = cfg_str(cfg, "window", "24h");
        let cat = cfg_str(cfg, "category", "");
        if let Ok(Some(items)) = fetch_items(ctx, cfg, "selected", &window, &cat, "", false).await {
            let mut seen = load_seen(ctx, cfg.get("dedupe_days").and_then(Value::as_i64).unwrap_or(14)).await;
            let fresh: Vec<Item> = items.into_iter().filter(|it| !seen.contains_key(&seen_key(it, true))).take(cfg_u64(cfg, "max_items", 5).clamp(1, 20) as usize).collect();
            if !fresh.is_empty() {
                let text = items_text(label, &fresh, true);
                if send_slot(ctx, target, slot, &key, &legacy, text).await {
                    let now_s = now_secs();
                    for item in &fresh { seen.insert(seen_key(item, true), json!(now_s)); }
                    let _ = ctx.kv_set("seen", Value::Object(seen)).await;
                }
            }
        }
    }
    if hm_between(&hm, "21:40", "21:55") {
        let (key, legacy) = (key_for("hot"), legacy_for("hot"));
        if !slot_done(ctx, &key, &legacy).await {
            if let Ok(Some(v)) = get_json(ctx, &base, "/api/v1/hot-topics", None, false).await {
                let _ = send_slot(ctx, target, "hot", &key, &legacy, hot_topics_text(&v)).await;
            }
        }
    }
}

fn parse_category(word: &str) -> Option<&'static str> {
    match word.trim().to_ascii_lowercase().as_str() {
        "模型" | "ai-models" => Some("ai-models"),
        "产品" | "ai-products" => Some("ai-products"),
        "行业" | "industry" => Some("industry"),
        "论文" | "paper" => Some("paper"),
        "教程" | "tip" => Some("tip"),
        "观点" | "opinion" => Some("opinion"),
        _ => None,
    }
}

async fn cmd_items(ctx: &PluginContext, cfg: &Value, args: &str, search: bool) -> String {
    let mut window = cfg_str(cfg, "window", "24h");
    let mut category = cfg_str(cfg, "category", "");
    let mut query: Vec<String> = Vec::new();
    for raw in args.split_whitespace() {
        let word = raw.trim();
        if !search && (word == "24h" || word == "7d" || word == "24小时" || word == "7天") {
            window = if word.starts_with('7') { "7d".into() } else { "24h".into() };
        } else if !search && category.is_empty() && parse_category(word).is_some() {
            category = parse_category(word).unwrap().to_string();
        } else {
            query.push(word.to_string());
        }
    }
    let q = if search { query.join(" ") } else { String::new() };
    if search && q.is_empty() { return "用法：ai搜索 <关键词>".to_string(); }
    let mode = if search { "all" } else { "selected" };
    match fetch_items(ctx, cfg, mode, &window, &category, &q, false).await {
        Ok(Some(items)) => {
            let title = if search { format!("AIHOT 搜索「{q}」") } else { "AIHOT 最新资讯".to_string() };
            items_text(&title, &items, true).chars().take(7500).collect()
        }
        Ok(None) => "AIHOT 暂无内容。".into(),
        Err(e) => format!("AIHOT 资讯读取失败：{e}"),
    }
}

async fn cmd_hot(ctx: &PluginContext, cfg: &Value, args: &str) -> String {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    match get_json(ctx, &base, "/api/v1/hot-topics", None, false).await {
        Ok(Some(v)) => {
            let list = hot_topics_value(&v);
            let mut text = hot_topics_text(&v);
            if let Some(rank) = args.trim().split_whitespace().next().and_then(|w| w.parse::<usize>().ok()) {
                if let Some(topic) = list.get(rank.saturating_sub(1)) {
                    let id = topic.get("storyPublicId").and_then(Value::as_str)
                        .or_else(|| topic.pointer("/links/story").and_then(Value::as_str).and_then(|u| u.rsplit('/').next()))
                        .unwrap_or("");
                    if !id.is_empty() {
                        if let Ok(Some(story)) = get_json(ctx, &base, &format!("/api/v1/stories/{}", uri_encode(id)), None, false).await {
                            let title = story.get("title").and_then(Value::as_str).unwrap_or("");
                            let digest = story.get("digest").and_then(Value::as_str).or_else(|| story.pointer("/story/digest").and_then(Value::as_str)).unwrap_or("");
                            if !title.is_empty() || !digest.is_empty() {
                                text.push_str(&format!("\n\n第 {rank} 条详情\n{title}\n{digest}"));
                            }
                        }
                    }
                }
            }
            text.chars().take(7500).collect()
        }
        Ok(None) => "AIHOT 热点榜暂无内容。".into(),
        Err(e) => format!("AIHOT 热点榜读取失败：{e}"),
    }
}

async fn cmd_report(ctx: &PluginContext, cfg: &Value, kind: &str, args: &str) -> String {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let (collection, label) = match kind {
        "daily" => ("dailies", "日报"),
        "weekly" => ("weeklies", "周报"),
        "monthly" => ("monthlies", "月报"),
        _ => return "未知报告类型".into(),
    };
    let key = args.trim();
    let path = if key.is_empty() { format!("/api/v1/{collection}/latest") } else { format!("/api/v1/{collection}/{}", uri_encode(key)) };
    match get_json(ctx, &base, &path, None, false).await {
        Ok(Some(v)) => report_text(label, &v).chars().take(7500).collect(),
        Ok(None) => format!("AIHOT {label}暂无内容。"),
        Err(e) => format!("AIHOT {label}读取失败：{e}"),
    }
}

fn board_slug(word: &str) -> (&'static str, &'static str) {
    match word.trim().to_ascii_lowercase().as_str() {
        "编程" | "代码" | "coding" | "code" => ("coding", "编程"),
        "科研" | "推理" | "reasoning" => ("reasoning", "科研"),
        "专业办公" | "专业" | "办公" | "professional" => ("professional", "专业办公"),
        "知识问答" | "知识" | "问答" | "knowledge" => ("knowledge", "知识问答"),
        _ => ("", "综合"),
    }
}

async fn cmd_board(ctx: &PluginContext, cfg: &Value, args: &str, prices: bool) -> String {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let (slug, label) = board_slug(args.split_whitespace().next().unwrap_or(""));
    let path = match (prices, slug.is_empty()) {
        (true, true) => "/leaderboard/prices.md".to_string(),
        (true, false) => format!("/leaderboard/category/{slug}/prices.md"),
        (false, true) => "/leaderboard.md".to_string(),
        (false, false) => format!("/leaderboard/category/{slug}.md"),
    };
    match get_text(ctx, &base, &path).await {
        Ok(md) => {
            let title = if prices { format!("AIHOT {label} API 价格榜") } else { format!("AIHOT {label}模型榜") };
            format!("{title}\n{}\n数据来源：AIHOT (aihot.news)", markdown_table_text(&md, 15)).chars().take(7500).collect()
        }
        Err(e) => format!("AIHOT 榜单读取失败：{e}"),
    }
}

fn reset_providers(args: &str) -> Vec<(&'static str, &'static str)> {
    let all = [("codex", "Codex"), ("claude", "Claude"), ("antigravity", "Antigravity"), ("grok-bot", "Grok Bot"), ("minimax", "MiniMax")];
    let word = args.trim().to_lowercase();
    if word.is_empty() || word == "全部" || word == "all" { return all.to_vec(); }
    all.iter().filter(|(slug, name)| slug.contains(&word) || name.to_lowercase().contains(&word) || (word == "grok" && slug.starts_with("grok"))).copied().collect()
}

async fn cmd_resets(ctx: &PluginContext, cfg: &Value, args: &str) -> String {
    let base = cfg_str(cfg, "aihot_base", "https://aihot.news");
    let providers = reset_providers(args);
    if providers.is_empty() { return "用法：ai重置 [Codex|Claude|Antigravity|Grok Bot|MiniMax]".into(); }
    let mut out = String::new();
    for (slug, label) in providers {
        match get_json(ctx, &base, &format!("/api/v1/{slug}-resets/recent"), None, false).await {
            Ok(Some(v)) => out.push_str(&format!("\n【{label}】\n{}", resets_text(&v))),
            Ok(None) => {}
            Err(e) => out.push_str(&format!("\n【{label}】读取失败：{e}\n")),
        }
    }
    out.trim().chars().take(7500).collect()
}

fn parse_push_target_with_kind(cfg: &Value, kind: Option<&str>, value: &str) -> Result<Target, String> {
    let platform = default_platform(cfg);
    let value = value.trim();
    if value.is_empty() { return Err("目标为空".into()); }
    if let Some(kind) = kind {
        let k = if matches!(kind, "私聊" | "user" | "private") { "private" } else { "group" };
        return Target::new(&platform, k, value);
    }
    Target::parse(value, &platform, "group")
}

async fn set_pref(ctx: &PluginContext, target: &Target, key: &str, value: Option<Value>) {
    let mut prefs = load_prefs(ctx).await;
    let legacy = target.legacy_key();
    let entry = prefs.entry(target.key()).or_insert_with(|| json!({}));
    if let Some(obj) = entry.as_object_mut() {
        match value {
            Some(v) => { obj.insert(key.to_string(), v); }
            None => { obj.remove(key); }
        }
    }
    if legacy != target.key() { prefs.remove(&legacy); }
    let _ = ctx.kv_set("prefs", Value::Object(prefs)).await;
}

async fn cmd_push(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let sub = parts.next().unwrap_or("状态");
    let mut active = effective_targets(ctx, cfg).await;
    let mut disabled: Vec<String> = ctx.kv_get("disabled_targets").await.ok().flatten()
        .and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(Value::as_str).map(str::to_string).collect();
    match sub {
        "添加" | "add" => {
            let first = parts.next().unwrap_or("");
            let (kind, value) = if matches!(first, "群" | "私聊" | "user" | "private") {
                (Some(first), parts.next().unwrap_or(""))
            } else {
                (None, first)
            };
            let target = match parse_push_target_with_kind(cfg, kind, value) {
                Ok(target) => target,
                Err(_) => return "用法：ai推送添加 群 <群号> | 私聊 <ID> | 平台:group:群号 | 平台:private:ID（可加 |登录ID）".into(),
            };
            if !active.iter().any(|t| t.key() == target.key()) { active.push(target.clone()); }
            let keys: Vec<String> = active.iter().map(Target::key).collect();
            let _ = ctx.kv_set("custom_targets", json!(keys)).await;
            ensure_schedules(ctx, cfg).await;
            return format!("已添加推送目标 {}，当前 {} 个目标。", target.key(), active.len());
        }
        "删除" | "del" | "remove" => {
            let first = parts.next().unwrap_or("");
            let (kind, value) = if matches!(first, "群" | "私聊" | "user" | "private") {
                (Some(first), parts.next().unwrap_or(""))
            } else {
                (None, first)
            };
            let target = match parse_push_target_with_kind(cfg, kind, value) {
                Ok(target) => target,
                Err(_) => return "用法：ai推送删除 <目标>".into(),
            };
            active.retain(|t| t.key() != target.key());
            let keys: Vec<String> = active.iter().map(Target::key).collect();
            let _ = ctx.kv_set("custom_targets", json!(keys)).await;
            ensure_schedules(ctx, cfg).await;
            return format!("已删除推送目标 {}。", target.key());
        }
        "开启" | "on" => {
            let target = resolve_push_target(cfg, &mut parts, current);
            let key = target.key();
            let legacy = target.legacy_key();
            disabled.retain(|t| t != &key && t != &legacy);
            let _ = ctx.kv_set("disabled_targets", json!(disabled)).await;
            return format!("已开启 {} 的推送。", target.key());
        }
        "关闭" | "off" => {
            let target = resolve_push_target(cfg, &mut parts, current);
            let key = target.key();
            let legacy = target.legacy_key();
            disabled.retain(|t| t != &key && t != &legacy);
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
    let seen = load_seen(ctx, 9999).await.len();
    let mut out = format!("AI 资讯推送\n目标 {} 个", active.len());
    if !disabled.is_empty() { out.push_str(&format!("（停推 {}）", disabled.join("、"))); }
    out.push_str(&format!("\n去重记忆 {} 条 · 轮询间隔 {}s", seen, cfg_u64(cfg, "poll_seconds", 60)));
    for target in &active {
        let is_disabled = target_disabled(&disabled, target);
        let state = if is_disabled { "关闭" } else { "开启" };
        let p = pref_for(&prefs, target);
        let mode = p.and_then(|p| p.get("mode")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| cfg_str(cfg, "mode", "selected"));
        let category = p.and_then(|p| p.get("category")).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| cfg_str(cfg, "category", "全部"));
        let realtime = p.and_then(|p| p.get("realtime")).and_then(Value::as_bool).unwrap_or(true);
        let mark = if target.key() == current.key() { " ← 当前" } else { "" };
        out.push_str(&format!("\n· {} [{state}] 池:{mode} 分类:{category} 实时:{}", target.key(), if realtime { "开" } else { "关" }));
        out.push_str(mark);
    }
    out
}

fn resolve_push_target(cfg: &Value, parts: &mut std::str::SplitWhitespace<'_>, current: &Target) -> Target {
    let Some(first) = parts.next() else { return current.clone(); };
    if matches!(first, "群" | "私聊" | "user" | "private") {
        return parse_push_target_with_kind(cfg, Some(first), parts.next().unwrap_or("")).unwrap_or_else(|_| current.clone());
    }
    parse_push_target_with_kind(cfg, None, first).unwrap_or_else(|_| current.clone())
}

async fn cmd_realtime(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let sub = parts.next().unwrap_or("");
    let target = resolve_push_target(cfg, &mut parts, current);
    match sub {
        "开启" | "on" => { set_pref(ctx, &target, "realtime", Some(json!(true))).await; format!("{} 已开启实时快报。", target.key()) }
        "关闭" | "off" => { set_pref(ctx, &target, "realtime", Some(json!(false))).await; format!("{} 已关闭实时快报。", target.key()) }
        "模式" | "mode" => {
            let mode = match parts.next().unwrap_or("") { "全部" | "all" => "all", _ => "selected" };
            set_pref(ctx, &target, "mode", Some(json!(mode))).await;
            format!("{} 实时池已切换为 {mode}。", target.key())
        }
        _ => "用法：ai实时 开启|关闭 [目标] · ai实时 模式 精选|全部".into(),
    }
}

async fn cmd_category(ctx: &PluginContext, cfg: &Value, args: &str, current: &Target) -> String {
    let mut parts = args.split_whitespace();
    let word = parts.next().unwrap_or("");
    let target = resolve_push_target(cfg, &mut parts, current);
    if word.is_empty() { return "用法：ai分类 [模型|产品|行业|论文|教程|观点|全部|默认]".into(); }
    if word == "默认" {
        set_pref(ctx, &target, "category", None).await;
        return format!("{} 分类恢复默认。", target.key());
    }
    if word == "全部" || word == "all" {
        set_pref(ctx, &target, "category", Some(json!("all"))).await;
        return format!("{} 分类不限。", target.key());
    }
    match parse_category(word) {
        Some(slug) => { set_pref(ctx, &target, "category", Some(json!(slug))).await; format!("{} 分类设为 {slug}。", target.key()) }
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
        if a.len() == 5 && b.len() == 5 {
            set_pref(ctx, &target, "quiet_start", Some(json!(a))).await;
            set_pref(ctx, &target, "quiet_end", Some(json!(b))).await;
            return format!("{} 静默时段 {a}-{b}。", target.key());
        }
    }
    "用法：ai静默 HH:MM-HH:MM | 关闭 | 默认".into()
}

struct AiNews;

#[async_trait::async_trait]
impl Plugin for AiNews {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("ai_news manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) { return Ok(()); }
        ensure_schedules(ctx, &cfg).await;
        if cfg_list(&cfg, "feeds").is_empty() && aihot_enabled(&cfg) {
            ctx.log("info", "ai_news AIHOT mode ready");
        }
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) { return EventResult::default(); }
        if event.topic == "schedule.tick" {
            let phase = event.payload.get("phase").and_then(Value::as_str).unwrap_or("digest");
            let target_raw = event.payload.get("target").and_then(Value::as_str).unwrap_or("");
            let targets = effective_targets(ctx, &cfg).await;
            let Some(target) = targets.iter().find(|t| t.key() == target_raw || t.legacy_key() == target_raw).cloned() else {
                ctx.log("warn", "schedule tick skipped: target is not configured");
                return EventResult::default();
            };
            let disabled: Vec<String> = ctx.kv_get("disabled_targets").await.ok().flatten().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(Value::as_str).map(str::to_string).collect();
            if target_disabled(&disabled, &target) { return EventResult::default(); }
            if phase == "digest" {
                if let Err(e) = digest_rss(ctx, &cfg, &target).await { ctx.log("warn", &format!("digest {}: {e}", target.masked())); }
            } else if phase == "watch" {
                if cfg_bool(&cfg, "realtime_enabled", true) {
                    if let Err(e) = poll_aihot(ctx, &cfg, &target).await {
                        let _ = ctx.kv_set("last_error", json!(e.to_string())).await;
                        ctx.log("warn", &format!("poll {}: {e}", target.masked()));
                    }
                }
                run_slots(ctx, &cfg, &target).await;
            }
            return EventResult::default();
        }
        if event.topic != "message.created" { return EventResult::default(); }
        if let Some(reply) = card::extract_reply(ctx, event.reply_to.as_deref(), &event.text).await {
            if let Err(error) = ctx.send_text(&reply).await { ctx.log("error", &format!("card extract send failed: {error}")); }
            return EventResult { action: EventAction::Consume, rewrite_text: None };
        }
        let Some(cmd) = event.command.as_ref() else { return EventResult::default(); };
        let name = cmd.name.as_str();
        if !name.starts_with("ai") { return EventResult::default(); }
        let active = effective_targets(ctx, &cfg).await;
        let current = current_target(&active, &event);
        let args = cmd.args.trim();
        let mut doc_card: Option<(&str, String)> = None;
        let reply = if !aihot_enabled(&cfg) && name != "ai推送" && name != "ai实时" && name != "ai分类" && name != "ai静默" {
            "AIHOT 未启用；请在配置中开启 aihot_enabled。".to_string()
        } else {
            match name {
                "ai资讯" | "ai新闻" => cmd_items(ctx, &cfg, args, false).await,
                "ai搜索" => cmd_items(ctx, &cfg, args, true).await,
                "ai热点" => cmd_hot(ctx, &cfg, args).await,
                "ai日报" => { let t = cmd_report(ctx, &cfg, "daily", args).await; doc_card = Some(("daily", "AI 日报".into())); t },
                "ai周报" => { let t = cmd_report(ctx, &cfg, "weekly", args).await; doc_card = Some(("daily", "AI 周报".into())); t },
                "ai月报" => { let t = cmd_report(ctx, &cfg, "monthly", args).await; doc_card = Some(("daily", "AI 月报".into())); t },
                "ai模型榜" => { let t = cmd_board(ctx, &cfg, args, false).await; doc_card = Some(("models", "AI 模型榜".into())); t },
                "ai价格榜" => { let t = cmd_board(ctx, &cfg, args, true).await; doc_card = Some(("prices", "API 价格榜".into())); t },
                "ai重置" => { let t = cmd_resets(ctx, &cfg, args).await; doc_card = Some(("reset", "额度重置".into())); t },
                "ai推送" => cmd_push(ctx, &cfg, args, &current).await,
                "ai实时" => cmd_realtime(ctx, &cfg, args, &current).await,
                "ai分类" => cmd_category(ctx, &cfg, args, &current).await,
                "ai静默" => cmd_quiet(ctx, &cfg, args, &current).await,
                other => format!("未知资讯指令：{other}"),
            }
        };
        let clipped: String = reply.chars().take(7800).collect();
        let mut sent_as_card = false;
        if let Some((kind, title)) = doc_card {
            let looks_like_content = !clipped.trim().is_empty()
                && !clipped.contains("失败")
                && !clipped.contains("暂无内容")
                && !clipped.starts_with("用法：")
                && !clipped.starts_with("未知资讯指令")
                && !clipped.starts_with("AIHOT 未启用");
            if looks_like_content && cfg_bool(&cfg, "card_enabled", true) {
                let quote = if event.message_id.is_empty() { None } else { Some(event.message_id.as_str()) };
                match card::send_doc_card(ctx, &cfg, kind, &title, &clipped, quote).await {
                    Ok(ids) if !ids.is_empty() => { sent_as_card = true; ctx.log("info", &format!("news doc card sent ({})", ids.join(","))); }
                    Ok(_) => ctx.log("warn", "news doc card produced no message id; falling back to text"),
                    Err(error) => ctx.log("warn", &format!("news doc card failed, falling back to text: {error}")),
                }
            }
        }
        if !sent_as_card {
            if let Err(e) = ctx.send_text(&clipped).await {
                ctx.log("error", &format!("reply send failed: {e}"));
            }
        }
        EventResult { action: EventAction::Consume, rewrite_text: None }
    }

    async fn on_config_changed(&self, ctx: &PluginContext, config: Value) {
        if cfg_bool(&config, "enabled", true) {
            ensure_schedules(ctx, &config).await;
        }
    }

    async fn on_panel_view(&self, ctx: &PluginContext, panel: &str, _params: Value) -> Result<Value, ProtoError> {
        if panel != "news_console" { return Ok(json!({})); }
        let cfg = ctx.config();
        let targets: Vec<String> = effective_targets(ctx, &cfg).await.iter().map(Target::key).collect();
        let disabled: Vec<String> = ctx.kv_get("disabled_targets").await.ok().flatten().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(Value::as_str).map(str::to_string).collect();
        let seen = ctx.kv_get("seen").await.ok().flatten().and_then(|v| v.as_object().map(|o| o.len())).unwrap_or(0);
        let recent = ctx.kv_get("recent_sent").await.ok().flatten().unwrap_or(json!([]));
        Ok(json!({
            "targets": targets, "disabled": disabled, "feeds": cfg_list(&cfg, "feeds"), "platform": default_platform(&cfg),
            "aihot_base": cfg_str(&cfg, "aihot_base", "https://aihot.news"),
            "aihot_enabled": aihot_enabled(&cfg),
            "seen_count": seen, "poll_seconds": cfg_u64(&cfg, "poll_seconds", 60),
            "last_poll": ctx.kv_get("last_poll").await.ok().flatten().unwrap_or(json!(0)),
            "last_error": ctx.kv_get("last_error").await.ok().flatten().unwrap_or(json!("")),
            "backoff_left": backoff_left(ctx).await, "recent_items": recent
        }))
    }

    async fn on_panel_action(&self, ctx: &PluginContext, panel: &str, action: &str, _params: Value) -> Result<Value, ProtoError> {
        if panel != "news_console" { return Err(ProtoError::new("not_found", "unknown panel")); }
        let cfg = ctx.config();
        let targets = effective_targets(ctx, &cfg).await;
        let disabled: Vec<String> = ctx.kv_get("disabled_targets").await.ok().flatten().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(Value::as_str).map(str::to_string).collect();
        match action {
            "reset_seen" => { let _ = ctx.kv_del("seen").await; Ok(json!({"ok": true, "cleared": "seen"})) }
            "poll_now" => {
                let mut total = 0usize;
                let mut errors = Vec::new();
                for target in &targets {
                    if target_disabled(&disabled, target) { continue; }
                    match poll_aihot(ctx, &cfg, target).await {
                        Ok(n) => total += n,
                        Err(e) => errors.push(format!("{}: {e}", target.masked())),
                    }
                }
                Ok(json!({"ok": errors.is_empty(), "new_items": total, "errors": errors}))
            }
            "digest" | "digest_now" => {
                let mut sent = 0usize;
                let mut errors = Vec::new();
                for target in &targets {
                    if target_disabled(&disabled, target) { continue; }
                    if !cfg_list(&cfg, "feeds").is_empty() {
                        match digest_rss(ctx, &cfg, target).await {
                            Ok(n) => sent += n,
                            Err(e) => errors.push(format!("{}: {e}", target.masked())),
                        }
                    } else {
                        let window = cfg_str(&cfg, "window", "24h");
                        let cat = cfg_str(&cfg, "category", "");
                        match fetch_items(ctx, &cfg, "selected", &window, &cat, "", false).await {
                            Ok(Some(items)) => {
                                let max_items = cfg_u64(&cfg, "max_items", 5).clamp(1, 20) as usize;
                                let chosen: Vec<Item> = items.into_iter().take(max_items).collect();
                                let text = items_text(&cfg_str(&cfg, "title", "AI 资讯"), &chosen, true);
                                let op_id = batch_op_id("manual", target, &chosen);
                                match send_to_target(ctx, target, &text, &op_id).await {
                                    Ok(_) => sent += chosen.len(),
                                    Err(e) => {
                                        let detail = if is_target_error(&e) {
                                            ctx.log("warn", &format!("digest skipped for {}: {} ({})", target.masked(), e.code, e.message));
                                            e.code.clone()
                                        } else { e.to_string() };
                                        errors.push(format!("{}: {detail}", target.masked()));
                                    }
                                }
                            }
                            Ok(None) => {}
                            Err(e) => errors.push(format!("{}: {e}", target.masked())),
                        }
                    }
                }
                Ok(json!({"ok": errors.is_empty(), "sent": sent, "errors": errors}))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }

    async fn on_service(&self, ctx: &PluginContext, service: &str, method: &str, _params: Value) -> Result<Value, ProtoError> {
        if service != "news.items" { return Err(ProtoError::new("unsupported", "unknown service")); }
        match method {
            "latest" => {
                let items = ctx.kv_get("latest_items").await.ok().flatten().unwrap_or(json!([]));
                Ok(json!({"items": items}))
            }
            "refresh" => {
                let cfg = ctx.config();
                let window = cfg_str(&cfg, "window", "24h");
                let cat = cfg_str(&cfg, "category", "");
                match fetch_items(ctx, &cfg, "selected", &window, &cat, "", false).await {
                    Ok(Some(items)) => {
                        let latest: Vec<Value> = items.iter().take(12).map(|it| json!({"title": it.title, "link": it.link, "source": it.source, "published_at": it.published_at})).collect();
                        let _ = ctx.kv_set("latest_items", Value::Array(latest.clone())).await;
                        Ok(json!({"items": latest}))
                    }
                    Ok(None) => Ok(json!({"items": []})),
                    Err(e) => Err(ProtoError::new("http", e)),
                }
            }
            other => Err(ProtoError::new("unsupported", format!("unknown method {other}"))),
        }
    }
}

fn current_target(active: &[Target], event: &EventEnvelope) -> Target {
    let event_platform = if event.platform.trim().is_empty() { "red".to_string() } else { event.platform.trim().to_ascii_lowercase() };
    for target in active {
        if target.platform != event_platform { continue; }
        if let Some(group) = &event.group_id {
            if target.kind == "group" && target.channel_id == *group { return target.clone(); }
        } else if target.kind == "private" && (target.channel_id == event.channel_id || target.channel_id == event.user_id) {
            return target.clone();
        }
    }
    if let Some(group) = &event.group_id {
        Target::group(&event_platform, group).unwrap_or_else(|_| Target { platform: event_platform.clone(), kind: "group".into(), channel_id: group.clone(), login_id: String::new() })
    } else {
        let channel = if event.channel_id.is_empty() { event.user_id.clone() } else { event.channel_id.clone() };
        Target::private(&event_platform, &channel).unwrap_or_else(|_| Target { platform: event_platform.clone(), kind: "private".into(), channel_id: channel.clone(), login_id: String::new() })
    }
}

fn main() {
    acumen_sdk::run(AiNews);
}
