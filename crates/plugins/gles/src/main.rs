mod merge_pdf;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(default)
        .to_string()
}

fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key).and_then(Value::as_u64).unwrap_or(default)
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn str_list(value: Option<&Value>) -> Vec<String> {
    let Some(value) = value else { return Vec::new(); };
    if let Some(s) = value.as_str() {
        let s = s.trim();
        return if s.is_empty() { Vec::new() } else { vec![s.to_string()] };
    }
    let Some(items) = value.as_array() else { return Vec::new(); };
    let mut out = Vec::new();
    for item in items {
        let text = item
            .as_str()
            .or_else(|| item.get("id").and_then(Value::as_str))
            .unwrap_or("")
            .trim();
        if !text.is_empty() && !out.iter().any(|seen| seen == text) {
            out.push(text.to_string());
        }
    }
    out
}

fn parse_target(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("group:") {
        (rest.to_string(), Some(rest.to_string()))
    } else if let Some(rest) = raw.strip_prefix("user:") {
        (rest.to_string(), None)
    } else if raw.ends_with("@chatroom") {
        (raw.to_string(), Some(raw.to_string()))
    } else {
        (raw.to_string(), None)
    }
}

fn target_identity(raw: &str) -> String {
    let raw = raw.trim();
    raw.strip_prefix("group:")
        .or_else(|| raw.strip_prefix("user:"))
        .unwrap_or(raw)
        .to_string()
}

fn session_target(event: &EventEnvelope) -> String {
    if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        return group.to_string();
    }
    if !event.user_id.is_empty() {
        return event.user_id.clone();
    }
    event.channel_id.clone()
}

fn part_matches(want: &str, part: &str) -> bool {
    let want = want.trim();
    let part = part.trim();
    !want.is_empty()
        && !part.is_empty()
        && (part == want || part.contains(want) || want.contains(part))
}

fn kind_matches(want: &str, kind: &str) -> bool {
    let norm = |value: &str| match value.trim().to_ascii_lowercase().as_str() {
        "board" | "sort" | "sorting" | "排序" | "排序单" => "board",
        "delivery" | "deliveries" | "配送" | "配送单" => "delivery",
        _ => "",
    };
    let want = norm(want);
    !want.is_empty() && want == norm(kind)
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Shift {
    #[default]
    All,
    Day,
    Night,
}

impl Shift {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "day" | "白班" | "白天" => Self::Day,
            "night" | "夜班" | "晚上" => Self::Night,
            _ => Self::All,
        }
    }

    fn window(at: i64) -> i64 {
        at.saturating_add(3600).div_euclid(43200)
    }

    fn active(self, at: i64) -> bool {
        match self {
            Self::All => true,
            Self::Day => Self::window(at).rem_euclid(2) == 0,
            Self::Night => Self::window(at).rem_euclid(2) == 1,
        }
    }

    fn accepts(self, created: i64, at: i64) -> bool {
        self == Self::All || (self.active(at) && Self::window(created) == Self::window(at))
    }
}

#[derive(Clone, Default)]
struct Route {
    target: String,
    suppliers: Vec<String>,
    parts: Vec<String>,
    kinds: Vec<String>,
    shift: Shift,
    reminders: bool,
    shift_report: bool,
    enabled: bool,
}

fn route_targets(sub: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |raw: &str| {
        let raw = raw.trim();
        if !raw.is_empty() && !out.iter().any(|seen| seen == raw) {
            out.push(raw.to_string());
        }
    };
    if let Some(recipients) = sub.get("recipients").and_then(Value::as_array) {
        for recipient in recipients {
            if recipient.get("enabled").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            if let Some(text) = recipient.as_str() {
                add(text);
            } else if let Some(text) = recipient
                .get("target")
                .or_else(|| recipient.get("channel_id"))
                .or_else(|| recipient.get("group_id"))
                .or_else(|| recipient.get("user_id"))
                .and_then(Value::as_str)
            {
                add(text);
            }
        }
    }
    if let Some(targets) = sub.get("targets").and_then(Value::as_array) {
        for item in targets {
            if let Some(text) = item.as_str() {
                add(text);
            } else if let Some(text) = item.get("target").and_then(Value::as_str) {
                add(text);
            }
        }
    }
    if let Some(text) = sub.get("target").and_then(Value::as_str) {
        add(text);
    }
    out
}

fn route_from(sub: &Value, target: String) -> Route {
    Route {
        target,
        suppliers: str_list(sub.get("suppliers")),
        parts: str_list(sub.get("parts")),
        kinds: str_list(sub.get("kinds")),
        shift: Shift::parse(sub.get("shift").and_then(Value::as_str).unwrap_or("all")),
        reminders: sub.get("reminders").and_then(Value::as_bool).unwrap_or(true),
        shift_report: sub.get("shift_report").and_then(Value::as_bool).unwrap_or(true),
        enabled: sub.get("enabled").and_then(Value::as_bool).unwrap_or(true),
    }
}

fn routes(cfg: &Value) -> Vec<Route> {
    let mut out = Vec::new();
    let subs = cfg.get("subscriptions").and_then(Value::as_array);
    let has_subs = subs.is_some_and(|list| !list.is_empty());
    if has_subs {
        for sub in subs.into_iter().flatten() {
            for target in route_targets(sub) {
                out.push(route_from(sub, target));
            }
        }
    } else if let Some(target) = cfg.get("target").and_then(Value::as_str).filter(|s| !s.trim().is_empty()) {
        out.push(route_from(&json!({}), target.trim().to_string()));
    }
    out
}

fn all_targets(cfg: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for route in routes(cfg) {
        if route.enabled && !route.target.is_empty() && !out.iter().any(|t| t == &route.target) {
            out.push(route.target);
        }
    }
    out
}

fn site_join(cfg: &Value, path: &str) -> String {
    let base = cfg_str(cfg, "site_url", "https://120.26.241.127/yuantian/");
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

fn uri_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

struct SiteResponse {
    status: u16,
    body: Option<Value>,
    etag: Option<String>,
}

async fn site_request(
    ctx: &PluginContext,
    cfg: &Value,
    path: &str,
    query: &[(&str, &str)],
    etag_key: Option<&str>,
    force: bool,
) -> Result<SiteResponse, String> {
    let token = cfg_str(cfg, "access_token", "");
    if token.is_empty() {
        return Err("尚未配置只读令牌".into());
    }
    let mut url = site_join(cfg, path);
    if !query.is_empty() {
        let pairs: Vec<String> = query
            .iter()
            .map(|(k, v)| format!("{}={}", uri_encode(k), uri_encode(v)))
            .collect();
        url.push('?');
        url.push_str(&pairs.join("&"));
    }
    let mut headers = Map::new();
    headers.insert("Authorization".into(), json!(format!("Bearer {token}")));
    headers.insert("Accept".into(), json!("application/json"));
    headers.insert("Accept-Encoding".into(), json!("gzip"));
    if let Some(key) = etag_key {
        if !force {
            let stored = ctx.kv_get(key).await.ok().flatten();
            let tag = stored
                .as_ref()
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| {
                    stored.as_ref().and_then(|v| {
                        v.get("etag").and_then(Value::as_str).map(str::to_string)
                    })
                });
            if let Some(tag) = tag.filter(|t| !t.is_empty()) {
                headers.insert("If-None-Match".into(), json!(tag));
            }
        }
    }
    let response = ctx
        .http_request("GET", &url, Value::Object(headers), None, 1024 * 1024)
        .await
        .map_err(|e| format!("site connect: {e}"))?;
    let status = response.get("status").and_then(Value::as_u64).unwrap_or(0) as u16;
    if status == 304 {
        return Ok(SiteResponse { status, body: None, etag: None });
    }
    if !(200..300).contains(&status) {
        return Err(format!("site HTTP {status}"));
    }
    let headers_value = response.get("headers").cloned().unwrap_or(Value::Null);
    let etag = headers_value
        .as_object()
        .and_then(|map| {
            map.iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("etag"))
                .and_then(|(_, value)| value.as_str().map(str::to_string))
        })
        .filter(|tag| !tag.is_empty());
    let raw = response.get("body").and_then(Value::as_str).unwrap_or("");
    let body = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str::<Value>(raw).map_err(|e| format!("site JSON: {e}"))?
    };
    Ok(SiteResponse { status, body: Some(body), etag })
}

struct InboxEvent {
    key: String,
    digest: String,
    sequences: Vec<String>,
    ready: bool,
    suppliers: Vec<String>,
    parts: Vec<String>,
    kind: String,
    created: i64,
}

struct Handoff {
    boundary: i64,
    text: String,
}

fn parse_inbox(value: &Value) -> (Vec<InboxEvent>, Option<Handoff>) {
    let mut events = Vec::new();
    for item in value.get("events").and_then(Value::as_array).into_iter().flatten() {
        let key = item.get("key").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if key.is_empty() {
            continue;
        }
        let digest = item.get("digest").and_then(Value::as_str).unwrap_or("").to_string();
        let mut sequences: Vec<String> = item
            .get("sequences")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if sequences.is_empty() {
            if let Some(one) = item.get("sequences").and_then(Value::as_str) {
                if !one.trim().is_empty() {
                    sequences.push(one.to_string());
                }
            }
        }
        let ready = item.get("ready").and_then(Value::as_bool).unwrap_or(true);
        let mut suppliers = str_list(item.get("suppliers"));
        if let Some(one) = item.get("supplier").and_then(Value::as_str) {
            let one = one.trim();
            if !one.is_empty() && !suppliers.iter().any(|s| s == one) {
                suppliers.push(one.to_string());
            }
        }
        let mut parts = str_list(item.get("parts"));
        if let Some(one) = item.get("part").and_then(Value::as_str) {
            let one = one.trim();
            if !one.is_empty() && !parts.iter().any(|p| p == one) {
                parts.push(one.to_string());
            }
        }
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
        let created = item
            .get("created")
            .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
            .unwrap_or(0);
        events.push(InboxEvent { key, digest, sequences, ready, suppliers, parts, kind, created });
    }
    let handoff = value.get("handoff").and_then(Value::as_object).map(|obj| {
        let boundary = obj
            .get("boundary")
            .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
            .unwrap_or(0);
        let text = obj.get("text").and_then(Value::as_str).unwrap_or("").to_string();
        Handoff { boundary, text }
    });
    (events, handoff)
}

#[derive(Default)]
struct TargetState {
    seen: BTreeMap<String, String>,
    handoff: i64,
    last_poll: i64,
    last_error: String,
}

fn state_key(target: &str) -> String {
    format!("gles:state:{target}")
}

async fn load_state(ctx: &PluginContext, target: &str) -> TargetState {
    let Some(value) = ctx.kv_get(&state_key(target)).await.ok().flatten() else {
        return TargetState::default();
    };
    let mut state = TargetState::default();
    let Some(obj) = value.as_object() else { return state; };
    if let Some(seen) = obj.get("seen").and_then(Value::as_object) {
        for (key, digest) in seen {
            if let Some(text) = digest.as_str() {
                state.seen.insert(key.clone(), text.to_string());
            } else if let Some(text) = digest.get("digest").and_then(Value::as_str) {
                state.seen.insert(key.clone(), text.to_string());
            }
        }
    }
    state.handoff = obj
        .get("handoff")
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
        .unwrap_or(0);
    state.last_poll = obj
        .get("last_poll")
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
        .unwrap_or(0);
    state.last_error = obj.get("last_error").and_then(Value::as_str).unwrap_or("").to_string();
    state
}

fn state_value(state: &TargetState) -> Value {
    json!({
        "seen": state.seen,
        "handoff": state.handoff,
        "last_poll": state.last_poll,
        "last_error": state.last_error,
    })
}

fn event_matches(route: &Route, event: &InboxEvent, now: i64) -> bool {
    if !route.enabled {
        return false;
    }
    if !route.suppliers.is_empty()
        && !event
            .suppliers
            .iter()
            .any(|supplier| route.suppliers.iter().any(|want| want.trim() == supplier.trim()))
    {
        return false;
    }
    if !route.parts.is_empty()
        && !event
            .parts
            .iter()
            .any(|part| route.parts.iter().any(|want| part_matches(want, part)))
    {
        return false;
    }
    if !route.kinds.is_empty()
        && !route.kinds.iter().any(|want| kind_matches(want, &event.kind))
    {
        return false;
    }
    let created = if event.created > 0 { event.created } else { now };
    route.shift.accepts(created, now)
}

fn hash_hex(seed: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in seed.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

fn event_op_id(target: &str, event: &InboxEvent) -> String {
    format!(
        "gles:event:{}",
        hash_hex(&format!("{}|{}|{}", target, event.key, event.digest))
    )
}

fn handoff_op_id(target: &str, boundary: i64) -> String {
    format!("gles:handoff:{}", hash_hex(&format!("{}|{}", target, boundary)))
}

fn clip_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

async fn send_to_target(
    ctx: &PluginContext,
    raw: &str,
    text: &str,
    op_id: Option<&str>,
) -> Result<Value, ProtoError> {
    let (channel, group) = parse_target(raw);
    let mut params = Map::new();
    params.insert("text".into(), json!(clip_text(text, 19_000)));
    params.insert("channel_id".into(), json!(channel));
    if let Some(group) = group {
        params.insert("group_id".into(), json!(group));
    } else {
        params.insert("user_id".into(), json!(channel));
    }
    if let Some(op_id) = op_id {
        params.insert("op_id".into(), json!(op_id));
    }
    ctx.call_timeout("send_message", Value::Object(params), 25_000).await
}

async fn send_reply(
    ctx: &PluginContext,
    event: &EventEnvelope,
    text: &str,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let channel = if !event.channel_id.is_empty() {
        event.channel_id.clone()
    } else if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        group.to_string()
    } else {
        event.user_id.clone()
    };
    let mut params = Map::new();
    params.insert("text".into(), json!(clip_text(text, 19_000)));
    params.insert("channel_id".into(), json!(channel));
    if let Some(group) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        params.insert("group_id".into(), json!(group));
    } else {
        let user = if !event.user_id.is_empty() { &event.user_id } else { &channel };
        params.insert("user_id".into(), json!(user));
    }
    params.insert("op_id".into(), json!(op_id));
    ctx.call_timeout("send_message", Value::Object(params), 25_000).await
}

#[derive(Default)]
struct PollReport {
    events: usize,
    handoffs: usize,
    targets: usize,
    errors: Vec<String>,
    not_modified: bool,
}

impl PollReport {
    fn to_value(&self) -> Value {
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

async fn poll_inbox(ctx: &PluginContext, cfg: &Value, force: bool) -> Result<PollReport, String> {
    if !cfg_bool(cfg, "enabled", true) {
        return Ok(PollReport::default());
    }
    let target_list = all_targets(cfg);
    if target_list.is_empty() {
        return Ok(PollReport::default());
    }
    let site = site_request(ctx, cfg, "api/inbox", &[], Some("gles:etag"), force).await?;
    if site.status == 304 {
        let _ = ctx.kv_set("gles:last_poll", json!(now_secs())).await;
        let _ = ctx.kv_set("gles:last_error", json!("")).await;
        return Ok(PollReport {
            targets: target_list.len(),
            not_modified: true,
            ..Default::default()
        });
    }
    let inbox = site.body.as_ref().cloned().unwrap_or_else(|| json!({}));
    let (events, handoff) = parse_inbox(&inbox);
    let all_routes = routes(cfg);
    let now = now_secs();
    let reminders_enabled = cfg_bool(cfg, "reminders_enabled", true);
    let shift_report_enabled = cfg_bool(cfg, "shift_report_enabled", true);
    let mut report = PollReport { targets: target_list.len(), ..Default::default() };
    for target in &target_list {
        let target_routes: Vec<&Route> = all_routes.iter().filter(|r| r.target == *target).collect();
        let mut state = load_state(ctx, target).await;
        let mut target_errors: Vec<String> = Vec::new();
        if let Some(handoff) = handoff.as_ref() {
            if shift_report_enabled && handoff.boundary > 0 && handoff.boundary > state.handoff {
                let eligible = target_routes.iter().any(|route| {
                    route.enabled
                        && route.shift_report
                        && route.shift.active(handoff.boundary.saturating_sub(1))
                });
                if eligible {
                    if handoff.text.trim().is_empty() {
                        state.handoff = handoff.boundary;
                    } else {
                        let op_id = handoff_op_id(target, handoff.boundary);
                        match send_to_target(ctx, target, &handoff.text, Some(&op_id)).await {
                            Ok(_) => {
                                state.handoff = handoff.boundary;
                                report.handoffs += 1;
                            }
                            Err(error) => {
                                let message = format!("{target} handoff: {error}");
                                ctx.log("warn", &message);
                                target_errors.push(message.clone());
                                report.errors.push(message);
                            }
                        }
                    }
                }
            }
        }
        if reminders_enabled {
            for event in &events {
                if !event.ready {
                    continue;
                }
                if event.sequences.iter().all(|s| s.trim().is_empty()) {
                    continue;
                }
                let matched = target_routes.iter().any(|route| {
                    route.enabled && route.reminders && event_matches(route, event, now)
                });
                if !matched {
                    continue;
                }
                if let Some(prev) = state.seen.get(&event.key) {
                    if prev.is_empty() || event.digest.is_empty() || prev == &event.digest {
                        continue;
                    }
                }
                let text = event.sequences.join("\n\n");
                let op_id = event_op_id(target, event);
                match send_to_target(ctx, target, &text, Some(&op_id)).await {
                    Ok(_) => {
                        state.seen.insert(event.key.clone(), event.digest.clone());
                        report.events += 1;
                    }
                    Err(error) => {
                        let message = format!("{target} {}: {error}", event.key);
                        ctx.log("warn", &message);
                        target_errors.push(message.clone());
                        report.errors.push(message);
                    }
                }
            }
        }
        state.last_poll = now;
        state.last_error = target_errors.join("; ");
        if let Err(error) = ctx.kv_set(&state_key(target), state_value(&state)).await {
            report.errors.push(format!("{target} state: {error}"));
        }
    }
    let _ = ctx.kv_set("gles:last_poll", json!(now_secs())).await;
    if report.errors.is_empty() {
        let _ = ctx.kv_set("gles:last_error", json!("")).await;
        if let Some(etag) = site.etag.clone() {
            let _ = ctx.kv_set("gles:etag", json!(etag)).await;
        } else {
            let _ = ctx.kv_del("gles:etag").await;
        }
    } else {
        let _ = ctx.kv_set("gles:last_error", json!(report.errors.join("; "))).await;
        let _ = ctx.kv_del("gles:etag").await;
    }
    Ok(report)
}

fn beijing_offset() -> chrono::FixedOffset {
    chrono::FixedOffset::east_opt(8 * 3600).unwrap()
}

fn clock_text(t: i64) -> String {
    if t <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(t, 0)
        .map(|value| value.with_timezone(&beijing_offset()).format("%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

fn age_text(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 90 {
        format!("{seconds} 秒前")
    } else if seconds < 5400 {
        format!("{} 分钟前", seconds / 60)
    } else if seconds < 172800 {
        format!("{} 小时前", seconds / 3600)
    } else {
        format!("{} 天前", seconds / 86400)
    }
}

fn source_text(source: &str) -> String {
    match source {
        "" => "未知".into(),
        "gateway" | "relay" => "网关".into(),
        "intranet" => "仓库内网".into(),
        value if value.starts_with("push:") => format!("现场接力（{}）", &value[5..]),
        value => value.to_string(),
    }
}

fn value_i64(value: &Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
        .unwrap_or(0)
}

fn origin_text(origin: &Value) -> String {
    let lines = origin
        .get("origins")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if lines.is_empty() {
        return "未配置采集入口".into();
    }
    lines
        .iter()
        .map(|line| {
            let name = line.get("name").and_then(Value::as_str).unwrap_or("");
            let down = line.get("down").and_then(Value::as_bool).unwrap_or(false);
            let last_ok = value_i64(line, "last_ok");
            if down {
                format!(
                    "{} 待机（重试 {} 秒，错误 {} 次）",
                    name,
                    value_i64(line, "retry_in"),
                    value_i64(line, "errors")
                )
            } else if last_ok > 0 {
                format!("{} 正常（上次 {}）", name, clock_text(last_ok))
            } else {
                format!("{name} 正常")
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn status_text(status: &Value) -> String {
    let alive = status.get("alive").and_then(Value::as_bool).unwrap_or(false);
    let mut lines = vec![if alive {
        "排序台｜采集在线".to_string()
    } else {
        "排序台｜采集待机".to_string()
    }];
    let through = value_i64(status, "through");
    if through > 0 {
        lines.push(format!(
            "数据确认 {}（滞后 {}）",
            clock_text(through),
            age_text(value_i64(status, "lag"))
        ));
    } else {
        lines.push("数据确认：尚未成功采集".into());
    }
    let source = status.get("source").and_then(Value::as_str).unwrap_or("");
    lines.push(format!("来源 {}", source_text(source)));
    if let Some(relay) = status.get("relay").filter(|v| v.is_object()) {
        let active = relay.get("active").and_then(Value::as_bool).unwrap_or(false);
        let at = value_i64(relay, "at");
        if active {
            let device = relay.get("device").and_then(Value::as_str).unwrap_or("");
            let source = relay.get("source").and_then(Value::as_str).unwrap_or("");
            let who = if !device.is_empty() { device } else { source };
            lines.push(format!(
                "现场接力 在线 · {} · 心跳 {}",
                if who.is_empty() { "未知设备" } else { who },
                age_text(value_i64(relay, "age"))
            ));
        } else if at > 0 {
            lines.push(format!(
                "现场接力 离线 · 最后心跳 {}（窗口 {} 秒）",
                clock_text(at),
                value_i64(relay, "window")
            ));
        } else {
            lines.push("现场接力 未启用".into());
        }
    }
    if let Some(origin) = status.get("origin").filter(|v| v.is_object()) {
        lines.push(format!("入口 {}", origin_text(origin)));
    }
    if let Some(mirror) = status.get("mirror").filter(|v| v.is_object()) {
        lines.push(format!(
            "发件箱 待发 {} · 已发 {} · 失败 {}",
            value_i64(mirror, "pending"),
            value_i64(mirror, "sent"),
            value_i64(mirror, "failed")
        ));
    }
    let note = status.get("status").and_then(Value::as_str).unwrap_or("");
    if !note.is_empty() && note != "正常" {
        lines.push(format!("提示 {note}"));
    }
    lines.push("命令：排序统计 [本班/白班/夜班/周期/上周期] [全文]".into());
    lines.join("\n")
}

async fn summary_text(ctx: &PluginContext, cfg: &Value, view: &str) -> Result<String, String> {
    let site = site_request(ctx, cfg, "api/summary", &[("view", view)], None, false).await?;
    let value = site.body.unwrap_or_else(|| json!({}));
    let text = value.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
    if text.is_empty() {
        Ok("排序统计这次没有返回内容。发「排序状态」看采集与入口是否正常。".into())
    } else {
        Ok(text)
    }
}

async fn workbench_stats(ctx: &PluginContext, cfg: &Value) -> Result<(usize, usize), String> {
    let site = site_request(
        ctx,
        cfg,
        "api/report",
        &[("format", "workbench"), ("wb", "2")],
        None,
        false,
    )
    .await?;
    let value = site.body.unwrap_or_else(|| json!({}));
    let report = value.get("report").filter(|v| v.is_object()).unwrap_or(&value);
    let orders = report.get("orders").and_then(Value::as_array).map(|list| list.len()).unwrap_or(0);
    let deliveries = report
        .get("deliveries")
        .and_then(Value::as_array)
        .map(|list| list.len())
        .unwrap_or(0);
    Ok((orders, deliveries))
}

fn stats_text(orders: usize, deliveries: usize) -> String {
    format!(
        "待出库 {} 份：排序单 {} · 配送单 {}",
        orders + deliveries,
        orders,
        deliveries
    )
}

static CLAIM_SEQ: AtomicU64 = AtomicU64::new(1);
const CLAIM_ALPHABET: &[u8] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

fn normalize_code(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn claim_value_target(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.trim().to_string();
    }
    value
        .get("target")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

async fn load_claims(ctx: &PluginContext) -> Map<String, Value> {
    match ctx.kv_get("claims").await.ok().flatten() {
        Some(Value::Object(map)) => map,
        Some(Value::Array(items)) => {
            let mut map = Map::new();
            for item in items {
                if let Some(code) = item.get("code").and_then(Value::as_str) {
                    let target = item.get("target").and_then(Value::as_str).unwrap_or("");
                    map.insert(normalize_code(code), json!(target));
                }
            }
            map
        }
        _ => Map::new(),
    }
}

fn new_claim_code(taken: &Map<String, Value>) -> String {
    loop {
        let mut seed = now_secs() as u64
            ^ CLAIM_SEQ.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E3779B97F4A7C15);
        let mut code = String::new();
        for _ in 0..6 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let index = ((seed >> 33) as usize) % CLAIM_ALPHABET.len();
            code.push(CLAIM_ALPHABET[index] as char);
        }
        if !taken.contains_key(&code) {
            return code;
        }
    }
}

async fn create_claim(ctx: &PluginContext) -> Result<Value, ProtoError> {
    let mut claims = load_claims(ctx).await;
    let code = new_claim_code(&claims);
    claims.insert(code.clone(), json!(""));
    ctx.kv_set("claims", Value::Object(claims.clone())).await?;
    Ok(json!({
        "ok": true,
        "code": code,
        "ttl": 900,
        "claim": {"code": code, "claimed": false, "target": ""},
        "claims": claims,
    }))
}

async fn bind_claim(ctx: &PluginContext, event: &EventEnvelope, args: &str) -> String {
    let code = normalize_code(args);
    if code.len() != 6 {
        return "用法：排序绑定 <6 位认领码>；先在控制台「GLES 推送台」生成认领码。".into();
    }
    let target = session_target(event);
    if target.is_empty() {
        return "无法识别当前会话 ID。".into();
    }
    let mut claims = load_claims(ctx).await;
    let Some(existing) = claims.get(&code) else {
        return "认领码不对或已过期（15 分钟）。回控制台重新生成一个。".into();
    };
    let existing_target = claim_value_target(existing);
    if !existing_target.is_empty() && existing_target != target {
        return "这枚认领码已经被另一个会话用了，回控制台换一枚。".into();
    }
    claims.insert(code.clone(), json!(target));
    if let Err(error) = ctx.kv_set("claims", Value::Object(claims)).await {
        return format!("保存认领失败：{error}");
    }
    let what = if target.ends_with("@chatroom") { "群" } else { "好友" };
    format!(
        "已认领这个会话：{what}「{target}」\nID：{target}\n回控制台把它加进订阅的 recipients；15 分钟内有效。"
    )
}

fn parse_summary_view(args: &str) -> Option<&'static str> {
    let mut view = "本班";
    for token in args.split_whitespace() {
        match token {
            "本班" => view = "本班",
            "白班" => view = "白班",
            "夜班" => view = "夜班",
            "周期" => view = "周期",
            "上周期" => view = "上周期",
            "全文" | "文字" | "text" => {}
            _ => return None,
        }
    }
    Some(view)
}

async fn summary_command_text(ctx: &PluginContext, cfg: &Value, args: &str) -> String {
    let Some(view) = parse_summary_view(args) else {
        return "用法：排序统计 [本班 / 白班 / 夜班 / 周期 / 上周期] [全文]".into();
    };
    match summary_text(ctx, cfg, view).await {
        Ok(text) => text,
        Err(error) => format!(
            "排序站点暂不可用（{error}）。请核对站点地址、只读令牌与采集状态；发「排序状态」可看站点自检。"
        ),
    }
}

async fn status_command_text(ctx: &PluginContext, cfg: &Value) -> String {
    match site_request(ctx, cfg, "api/status", &[], None, false).await {
        Ok(site) => status_text(&site.body.unwrap_or_else(|| json!({}))),
        Err(error) => format!("排序站点状态读取失败（{error}）。请核对站点地址与只读令牌。"),
    }
}

async fn print_command_text(ctx: &PluginContext, cfg: &Value, args: &str, quote: &str) -> String {
    let tokens: Vec<&str> = args.split_whitespace().collect();
    let status_only = tokens.iter().any(|t| matches!(*t, "状态" | "status" | "概览" | "概况" | "清单"));
    if status_only {
        return match workbench_stats(ctx, cfg).await {
            Ok((orders, deliveries)) => stats_text(orders, deliveries),
            Err(error) => format!("待出库统计读取失败（{error}）。"),
        };
    }
    let site = cfg_str(cfg, "site_url", "https://120.26.241.127/yuantian/");
    let token = cfg_str(cfg, "access_token", "");
    if site.trim().is_empty() || token.trim().is_empty() {
        return "排序站点或只读令牌尚未配置。".into();
    }
    let scope = tokens.iter().find(|t| matches!(**t, "新" | "未打印" | "全部" | "补打" | "上次")).copied().unwrap_or("未打印");
    let kind_filter = tokens.iter().find(|t| matches!(**t, "排序单" | "看板件" | "配送单" | "标签")).copied();
    let quote_opt = if quote.is_empty() { None } else { Some(quote) };
    if scope == "上次" {
        let Some(last) = ctx.kv_get("gles:last_pack").await.ok().flatten() else {
            return "还没有可重发的打印包。可发「排序打印」按当前未打印待出库单新合并一份。".into();
        };
        let rel = last.get("path").and_then(Value::as_str).unwrap_or("");
        let name = last.get("name").and_then(Value::as_str).unwrap_or("打印包.pdf");
        if rel.is_empty() || !ctx.data_dir().join(rel).is_file() {
            return "上次打印包文件已不在，请重新发「排序打印」生成。".into();
        }
        let mut params = json!({"path": rel, "name": name, "mime": "application/pdf"});
        if let Some(q) = quote_opt { params["reply_to"] = json!(q); }
        return match ctx.call_timeout("send_file", params, 30_000).await {
            Ok(_) => format!("已重发上次打印包：{name}（{} 页，{} 份原单）", last.get("pages").and_then(Value::as_u64).unwrap_or(0), last.get("count").and_then(Value::as_u64).unwrap_or(0)),
            Err(error) => format!("上次打印包重发失败：{error}"),
        };
    }
    let value = match site_request(ctx, cfg, "api/report", &[("format", "workbench"), ("wb", "2")], None, false).await {
        Ok(site) => site.body.unwrap_or_else(|| json!({})),
        Err(error) => return format!("待出库清单读取失败：{error}"),
    };
    let report = value.get("report").filter(|v| v.is_object()).unwrap_or(&value);
    let mut sources: Vec<Value> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (kind, list_key, shipped_check) in [("board", "orders", false), ("delivery", "deliveries", true)] {
        if let Some(list) = report.get(list_key).and_then(Value::as_array) {
            for entry in list {
                let head = entry.get("head").cloned().unwrap_or(Value::Null);
                let pending = if shipped_check {
                    head.get("shipped").and_then(Value::as_bool) != Some(true)
                } else {
                    let status = head.get("status").and_then(Value::as_str).unwrap_or("");
                    !(head.get("done").and_then(Value::as_bool) == Some(true)
                        || head.get("success").and_then(Value::as_bool) == Some(true)
                        || head.get("shipped").and_then(Value::as_bool) == Some(true)
                        || matches!(status, "2" | "3" | "done" | "success" | "shipped" | "完成" | "已出库"))
                };
                if !pending { continue; }
                let head_supplier = head.get("pdf_supplier").and_then(Value::as_str).unwrap_or("").to_string();
                let first_supplier = head.get("suppliers").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("").to_string();
                if let Some(pdfs) = entry.get("pdf_sources").and_then(Value::as_array) {
                    for pdf_src in pdfs {
                        let id = pdf_src.get("id").and_then(Value::as_str).unwrap_or("").trim().to_string();
                        if id.is_empty() || !seen.insert(id.clone()) { continue; }
                        let supplier = pdf_src.get("supplier").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                            .unwrap_or_else(|| if !head_supplier.is_empty() { head_supplier.clone() } else { first_supplier.clone() });
                        let board = pdf_src.get("board").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                            .unwrap_or_else(|| head.get("board").and_then(Value::as_str).unwrap_or("").to_string());
                        let outbound = pdf_src.get("outbound").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
                            .unwrap_or_else(|| head.get("outbound").and_then(Value::as_str).unwrap_or("").to_string());
                        let name = pdf_src.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        let created = head.get("created").and_then(Value::as_i64).unwrap_or(0);
                        sources.push(json!({"kind": kind, "id": id, "name": name, "supplier": supplier, "board": board, "outbound": outbound, "created": created}));
                    }
                }
            }
        }
    }
    if let Some(filter) = kind_filter {
        if matches!(filter, "排序单" | "看板件") { sources.retain(|s| s.get("kind").and_then(Value::as_str) == Some("board")); }
        else { sources.retain(|s| s.get("kind").and_then(Value::as_str) == Some("delivery")); }
    }
    let packed = match ctx.kv_get("gles:packed").await.ok().flatten() {
        Some(Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    sources.retain(|s| {
        let id = s.get("id").and_then(Value::as_str).unwrap_or("");
        match scope {
            "全部" => true,
            "补打" => packed.contains_key(id),
            _ => !packed.contains_key(id),
        }
    });
    if sources.is_empty() {
        let what = match kind_filter { Some("配送单") | Some("标签") => "配送单", _ => "排序单" };
        return format!("当前没有符合条件的待出库{what}。可发「排序打印 状态」看分布，或「排序打印 全部」。");
    }
    let copies = cfg_u64(cfg, "print_copies", 1).clamp(1, 5) as u32;
    let data_dir = ctx.data_dir();
    let _ = std::fs::create_dir_all(data_dir.join("cache/pdf"));
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut inputs: Vec<(Vec<u8>, u32)> = Vec::new();
    let mut board_ids: Vec<String> = Vec::new();
    let mut board_count = 0usize;
    let mut delivery_count = 0usize;
    let mut downloaded_paths: Vec<String> = Vec::new();
    let mut failures: Vec<String> = Vec::new();
    let headers = json!({"Authorization": format!("Bearer {}", token.trim()), "Accept": "application/pdf", "User-Agent": "acumen2-gles"});
    for item in &sources {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
        let rel = format!("cache/pdf/item-{}-{}.pdf", stamp, id);
        let url = format!("{}/api/pdf/{}", site.trim_end_matches('/'), id);
        match ctx.http_download(&url, &rel, headers.clone(), 64 * 1024 * 1024).await {
            Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {
                let bytes = std::fs::read(data_dir.join(&rel)).unwrap_or_default();
                if !bytes.starts_with(b"%PDF-") {
                    failures.push(format!("{id}: 不是 PDF"));
                    let _ = std::fs::remove_file(data_dir.join(&rel));
                    continue;
                }
                downloaded_paths.push(rel);
                if kind == "board" { board_count += 1; board_ids.push(id.to_string()); }
                else { delivery_count += 1; }
                let item_copies = if kind == "board" { copies } else { 1 };
                inputs.push((bytes, item_copies));
            }
            Ok(v) => failures.push(format!("{id}: HTTP {}", v.get("status").and_then(Value::as_u64).unwrap_or(0))),
            Err(error) => failures.push(format!("{id}: {error}")),
        }
    }
    let include_guides = cfg_bool(cfg, "print_sort_guides", true);
    let mut guide_count = 0usize;
    if include_guides && !board_ids.is_empty() {
        let guide_rel = format!("cache/pdf/guide-{}.pdf", stamp);
        let url = format!("{}/api/sort-guide/{}", site.trim_end_matches('/'), board_ids.join(","));
        match ctx.http_download(&url, &guide_rel, headers.clone(), 32 * 1024 * 1024).await {
            Ok(v) if v.get("saved").and_then(Value::as_bool) == Some(true) => {
                let bytes = std::fs::read(data_dir.join(&guide_rel)).unwrap_or_default();
                if bytes.starts_with(b"%PDF-") { inputs.push((bytes, 1)); guide_count = board_ids.len(); }
                downloaded_paths.push(guide_rel);
            }
            Ok(v) => ctx.log("warn", &format!("gles sort guide unavailable: HTTP {}", v.get("status").and_then(Value::as_u64).unwrap_or(0))),
            Err(error) => ctx.log("warn", &format!("gles sort guide failed: {error}")),
        }
    }
    for rel in &downloaded_paths { let _ = std::fs::remove_file(data_dir.join(rel)); }
    if inputs.is_empty() {
        return format!("没有取到可合并的纸单：{}", if failures.is_empty() { "站点未返回 PDF".to_string() } else { failures.join("；") });
    }
    let merged = match tokio::task::spawn_blocking(move || merge_pdf::merge_with_copies(inputs)).await {
        Ok(Ok(m)) => m,
        Ok(Err(error)) => return format!("打印包合并失败：{error}"),
        Err(error) => return format!("打印包合并任务中断：{error}"),
    };
    let out_dir = data_dir.join("out/print");
    let _ = std::fs::create_dir_all(&out_dir);
    if let Ok(entries) = std::fs::read_dir(&out_dir) {
        let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries.flatten()
            .filter_map(|e| e.metadata().ok().and_then(|m| m.modified().ok()).map(|t| (t, e.path()))).collect();
        files.sort_by_key(|(t, _)| *t);
        while files.len() >= 5 { let (_, p) = files.remove(0); let _ = std::fs::remove_file(p); }
    }
    let file = format!("print-pack-{}.pdf", stamp);
    let rel = format!("out/print/{}", file);
    if let Err(error) = std::fs::write(data_dir.join(&rel), &merged.bytes) {
        return format!("打印包保存失败：{error}");
    }
    let stamp_label = chrono::Local::now().format("%m%d-%H%M");
    let name = if guide_count > 0 {
        format!("知微打印包-{}-{}份含速查.pdf", stamp_label, copies)
    } else if board_count > 0 {
        format!("知微打印包-{}-{}份.pdf", stamp_label, copies)
    } else {
        format!("知微打印包-{}.pdf", stamp_label)
    };
    let mut params = json!({"path": rel, "name": name, "mime": "application/pdf"});
    if let Some(q) = quote_opt { params["reply_to"] = json!(q); }
    if let Err(error) = ctx.call_timeout("send_file", params, 30_000).await {
        return format!("打印包已生成但发送失败：{error}（文件：{rel}）");
    }
    let mut packed_map = packed;
    let now = now_secs();
    for item in &sources {
        if let Some(id) = item.get("id").and_then(Value::as_str) { packed_map.insert(id.to_string(), json!(now)); }
    }
    let _ = ctx.kv_set("gles:packed", Value::Object(packed_map)).await;
    let _ = ctx.kv_set("gles:last_pack", json!({"path": rel, "name": name, "pages": merged.pages, "count": sources.len(), "at": now})).await;
    let mut summary = format!("打印包已发送：{} 份原单（排序单 {}、配送单 {}），共 {} 页；速查 {} 张；排序单打印 {} 份", sources.len(), board_count, delivery_count, merged.pages, guide_count, copies);
    if !failures.is_empty() { summary.push_str(&format!("；跳过失败 {} 项：{}", failures.len(), failures.join("；"))); }
    summary
}

struct Gles;

#[async_trait::async_trait]
impl Plugin for Gles {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("gles manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            let _ = ctx.schedule_cancel("watch").await;
            return Ok(());
        }
        let targets = all_targets(&cfg);
        if let Some(target) = targets.first() {
            let (channel, group) = parse_target(target);
            let every = cfg_u64(&cfg, "poll_seconds", 10).clamp(5, 600);
            let payload = json!({"phase": "watch"});
            if let Err(error) = ctx
                .schedule_set_for("watch", every, &channel, group.as_deref(), payload)
                .await
            {
                ctx.log("error", &format!("schedule watch failed: {error}"));
            }
        } else {
            let _ = ctx.schedule_cancel("watch").await;
        }
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        if !cfg_bool(&cfg, "enabled", true) {
            return EventResult::default();
        }
        if event.topic == "schedule.tick" {
            let phase = event.payload.get("phase").and_then(Value::as_str).unwrap_or("");
            if phase.is_empty() || phase == "watch" {
                match poll_inbox(ctx, &cfg, false).await {
                    Ok(_) => {}
                    Err(error) => {
                        ctx.log("warn", &format!("gles poll failed: {error}"));
                        let _ = ctx.kv_set("gles:last_error", json!(error)).await;
                    }
                }
            }
            return EventResult::default();
        }
        if event.topic != "message.created" {
            return EventResult::default();
        }
        if event.command.is_none() {
            return EventResult::default();
        }
        run_command(ctx, &event, &cfg).await
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "gles_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let targets = all_targets(&cfg);
        let claims = ctx
            .kv_get("claims")
            .await
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({}));
        let last_poll = ctx
            .kv_get("gles:last_poll")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        let last_error = ctx
            .kv_get("gles:last_error")
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let poll_seconds = cfg_u64(&cfg, "poll_seconds", 10).clamp(5, 600);
        let site_url = cfg_str(&cfg, "site_url", "https://120.26.241.127/yuantian/");
        let token_set = !cfg_str(&cfg, "access_token", "").is_empty();
        let enabled = cfg_bool(&cfg, "enabled", true);
        let subscriptions = cfg.get("subscriptions").cloned().unwrap_or_else(|| json!([]));
        let config_view = json!({
            "enabled": enabled,
            "site_url": site_url,
            "token_set": token_set,
            "target": cfg_str(&cfg, "target", ""),
            "subscriptions": subscriptions,
            "poll_seconds": poll_seconds,
            "reminders_enabled": cfg_bool(&cfg, "reminders_enabled", true),
            "shift_report_enabled": cfg_bool(&cfg, "shift_report_enabled", true),
            "command_scope": cfg_str(&cfg, "command_scope", "any"),
            "summary_image": cfg_bool(&cfg, "summary_image", false),
        });
        let poll = json!({
            "seconds": poll_seconds,
            "poll_seconds": poll_seconds,
            "last_poll": last_poll,
            "last_error": last_error,
        });
        Ok(json!({
            "panel": "gles_console",
            "config": config_view,
            "targets": targets,
            "poll": poll,
            "claims": claims,
            "enabled": enabled,
            "site_url": site_url,
            "token_set": token_set,
            "poll_seconds": poll_seconds,
            "last_poll": last_poll,
            "last_error": last_error,
            "subscriptions": subscriptions,
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "gles_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        let cfg = ctx.config();
        match action {
            "preview" => {
                let view = panel_view(&params);
                match summary_text(ctx, &cfg, view).await {
                    Ok(text) => Ok(json!({"ok": true, "view": view, "text": text})),
                    Err(error) => Ok(json!({"ok": false, "view": view, "error": error})),
                }
            }
            "poll_now" | "poll" => match poll_inbox(ctx, &cfg, true).await {
                Ok(report) => Ok(report.to_value()),
                Err(error) => Ok(json!({
                    "ok": false,
                    "events": 0,
                    "handoffs": 0,
                    "errors": [error],
                })),
            },
            "test_send" | "test" => {
                let view = panel_view(&params);
                let targets = all_targets(&cfg);
                let mut sent = 0usize;
                let mut errors: Vec<String> = Vec::new();
                if targets.is_empty() {
                    errors.push("没有可用的推送目标".into());
                } else {
                    match summary_text(ctx, &cfg, view).await {
                        Ok(text) => {
                            for target in &targets {
                                let seq = CLAIM_SEQ.fetch_add(1, Ordering::Relaxed);
                                let seed = format!("{}|{}|{}|{}", target, view, now_secs(), seq);
                                let op_id = format!("gles:test:{}", hash_hex(&seed));
                                match send_to_target(ctx, target, &text, Some(&op_id)).await {
                                    Ok(_) => sent += 1,
                                    Err(error) => errors.push(format!("{target}: {error}")),
                                }
                            }
                        }
                        Err(error) => errors.push(error),
                    }
                }
                Ok(json!({
                    "ok": errors.is_empty(),
                    "sent": sent,
                    "targets": targets.len(),
                    "view": view,
                    "errors": errors,
                }))
            }
            "claim_create" | "claim" => create_claim(ctx).await,
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }
}

fn panel_view(params: &Value) -> &'static str {
    let raw = params
        .get("view")
        .or_else(|| params.get("args"))
        .and_then(Value::as_str)
        .unwrap_or("");
    parse_summary_view(raw).unwrap_or("本班")
}

async fn run_command(ctx: &PluginContext, event: &EventEnvelope, cfg: &Value) -> EventResult {
    let Some(command) = event.command.as_ref() else {
        return EventResult::default();
    };
    let name = command.name.as_str();
    let args = command.args.trim();
    let is_bind = matches!(name, "排序绑定" | "排序认领");
    if !is_bind && cfg_str(cfg, "command_scope", "any") == "routes" {
        let session = session_target(event);
        let allowed = all_targets(cfg)
            .iter()
            .any(|target| target_identity(target) == session);
        if !allowed {
            return EventResult::default();
        }
    }
    let reply = match name {
        "排序绑定" | "排序认领" => bind_claim(ctx, event, args).await,
        "排序统计" | "排序汇总" => summary_command_text(ctx, cfg, args).await,
        "排序状态" | "排序自检" => status_command_text(ctx, cfg).await,
        "排序打印" | "排序合并" | "排序打包" => print_command_text(ctx, cfg, args, &event.message_id).await,
        _ => return EventResult::default(),
    };
    let op_seed = if !event.message_id.is_empty() {
        event.message_id.clone()
    } else if !event.event_id.is_empty() {
        event.event_id.clone()
    } else {
        format!("{}", now_secs())
    };
    let op_id = format!("gles:cmd:{}", hash_hex(&op_seed));
    if let Err(error) = send_reply(ctx, event, &reply, &op_id).await {
        ctx.log("error", &format!("gles reply failed: {error}"));
    }
    EventResult { action: EventAction::Consume, rewrite_text: None }
}

fn main() {
    acumen_sdk::run(Gles);
}
