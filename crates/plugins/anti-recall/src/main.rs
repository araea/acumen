mod deliver;
mod media;
mod model;
mod store;

use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{
    EventAction, EventEnvelope, EventResult, JobEnvelope, Plugin, PluginContext, Target,
};
use model::{Cfg, Kept, strip_private};
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::time::Duration;

const RECOVER_DELAYS_MS: [u64; 6] = [0, 150, 400, 900, 1800, 3000];
const BATCH_WINDOW_MS: u64 = 2000;

pub(crate) fn now_secs() -> i64 {
    chrono::Utc::now().timestamp()
}

pub(crate) fn now_ms_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn fnv_hex(input: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

fn v_str(v: &Value, ptr: &str) -> String {
    v.pointer(ptr)
        .map(|x| match x {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
}

fn is_manual_self(event: &EventEnvelope) -> bool {
    event
        .payload
        .pointer("/satori_qq/manual_self")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || event
            .payload
            .pointer("/user/id")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("qq-client:"))
}

fn unescape_xml(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn parse_xml_to_segments(xml: &str) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    if !xml.contains('<') {
        let t = unescape_xml(xml.trim());
        if !t.is_empty() {
            out.push(json!({"type": "text", "data": {"text": t}}));
        }
        return out;
    }
    let mut rest = xml;
    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            let t = unescape_xml(rest);
            if !t.is_empty() {
                out.push(json!({"type": "text", "data": {"text": t}}));
            }
            break;
        };
        let before = &rest[..lt];
        if !before.is_empty() {
            let t = unescape_xml(before);
            if !t.is_empty() {
                out.push(json!({"type": "text", "data": {"text": t}}));
            }
        }
        let after = &rest[lt..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let tag = &after[1..gt];
        rest = &after[gt + 1..];
        if tag.starts_with('/') || tag.starts_with('!') || tag.starts_with('?') {
            continue;
        }
        let mut parts = tag.split_whitespace();
        let name = parts
            .next()
            .unwrap_or("")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        let mut attrs = serde_json::Map::new();
        for tok in parts {
            if let Some((k, v)) = tok.split_once('=') {
                attrs.insert(
                    k.to_string(),
                    json!(unescape_xml(v.trim_matches('"').trim_matches('\''))),
                );
            }
        }
        match name.as_str() {
            "br" => out.push(json!({"type": "text", "data": {"text": "\n"}})),
            "img" | "image" => {
                let src = attrs
                    .get("src")
                    .or_else(|| attrs.get("file"))
                    .cloned()
                    .unwrap_or(json!(""));
                out.push(json!({"type": "image", "data": {"src": src, "file": src}}));
            }
            "audio" | "record" => {
                let src = attrs
                    .get("src")
                    .or_else(|| attrs.get("file"))
                    .cloned()
                    .unwrap_or(json!(""));
                out.push(json!({"type": "record", "data": {"src": src, "file": src}}));
            }
            "video" | "file" | "face" | "emoji" | "at" | "quote" => {
                out.push(json!({"type": name, "data": Value::Object(attrs)}));
            }
            "message" => {
                if attrs.get("forward").is_some() {
                    out.push(json!({"type": "forward", "data": Value::Object(attrs)}));
                }
            }
            "forward" => out.push(json!({"type": "forward", "data": Value::Object(attrs)})),
            _ => {}
        }
    }
    out
}

fn segments_of(event: &EventEnvelope) -> Vec<Value> {
    if let Some(arr) = event.segments.as_array().filter(|a| !a.is_empty()) {
        return arr.clone();
    }
    if let Some(content) = event
        .payload
        .pointer("/message/content")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return parse_xml_to_segments(content);
    }
    if !event.text.is_empty() {
        return vec![json!({"type": "text", "data": {"text": event.text}})];
    }
    Vec::new()
}

fn kept_from_event(event: &EventEnvelope) -> Option<Kept> {
    if event.message_id.is_empty() {
        return None;
    }
    let manual_self = is_manual_self(event);
    let raw_uid = v_str(&event.payload, "/user/id");
    // 机器人经 API 自发不缓存；号主手打（manual_self / qq-client:）缓存以便 self_recalls 使用
    if !manual_self && (raw_uid == event.self_id || event.user_id == event.self_id) {
        return None;
    }
    let segments = segments_of(event);
    let text = if !event.text.is_empty() {
        event.text.clone()
    } else {
        deliver::plain_summary(&segments, "", true)
    };
    if segments.is_empty() && text.trim().is_empty() {
        return None;
    }
    let user_id = if event.user_id.is_empty() {
        raw_uid
    } else {
        event.user_id.clone()
    };
    Some(Kept {
        self_id: event.self_id.clone(),
        login_id: event.login_id.clone(),
        platform: event.platform.clone(),
        message_id: event.message_id.clone(),
        channel_id: event.channel_id.clone(),
        group: event.group_id.clone().filter(|g| !g.is_empty()),
        group_name: media::group_name_from_payload(&event.payload),
        user_id,
        name: media::user_name_from_payload(&event.payload),
        at: if event.timestamp > 0 {
            event.timestamp
        } else {
            now_secs()
        },
        text,
        segments,
        manual_self,
    })
}

fn kept_from_remote(
    login_id: &str,
    platform: &str,
    self_id: &str,
    channel_id: &str,
    group: Option<String>,
    group_name: &str,
    fallback_author: &str,
    v: &Value,
) -> Option<Kept> {
    let message = v.get("message").cloned().unwrap_or_else(|| v.clone());
    let content_xml = message.get("content").and_then(Value::as_str).unwrap_or("");
    let text_direct = v
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| message.get("text").and_then(Value::as_str))
        .unwrap_or("");
    let segments = v
        .get("segments")
        .and_then(Value::as_array)
        .cloned()
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| {
            if content_xml.is_empty() {
                Vec::new()
            } else {
                parse_xml_to_segments(content_xml)
            }
        });
    if segments.is_empty() && text_direct.is_empty() && content_xml.is_empty() {
        return None;
    }
    let text = if !text_direct.is_empty() {
        text_direct.to_string()
    } else {
        deliver::plain_summary(&segments, content_xml, true)
    };
    let remote_uid = v
        .get("user_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            message
                .pointer("/user/id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let user_id = if !fallback_author.is_empty() && fallback_author != "0" {
        fallback_author.to_string()
    } else {
        remote_uid.to_string()
    };
    let ts_raw = v
        .get("timestamp")
        .and_then(Value::as_i64)
        .or_else(|| v.get("received_at").and_then(Value::as_i64))
        .or_else(|| message.get("created_at").and_then(Value::as_i64))
        .unwrap_or_else(now_secs);
    let at = if ts_raw > 10_000_000_000 {
        ts_raw / 1000
    } else {
        ts_raw
    };
    let name = v
        .get("user_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| media::user_name_from_payload(&message));
    let mid = message
        .get("id")
        .map(model::value_id)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.get("message_id")
                .map(model::value_id)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();
    Some(Kept {
        self_id: self_id.to_string(),
        login_id: login_id.to_string(),
        platform: platform.to_string(),
        message_id: mid,
        channel_id: channel_id.to_string(),
        group: group.filter(|g| !g.is_empty()).or_else(|| {
            let g = v.get("group_id").and_then(Value::as_str).unwrap_or("");
            if g.is_empty() {
                None
            } else {
                Some(g.to_string())
            }
        }),
        group_name: if !group_name.is_empty() {
            group_name.to_string()
        } else {
            v.get("group_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        },
        user_id,
        name,
        at,
        text,
        segments,
        manual_self: false,
    })
}

pub(crate) async fn append_recent(ctx: &PluginContext, records: Vec<Value>) {
    if records.is_empty() {
        return;
    }
    let mut cur: Vec<Value> = ctx
        .kv_get("recent_records")
        .await
        .ok()
        .flatten()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    for r in records.into_iter().rev() {
        cur.insert(0, r);
    }
    cur.truncate(50);
    for item in &mut cur {
        if let Some(t) = item.get("text").and_then(Value::as_str).map(str::to_string) {
            item["text"] = json!(deliver::clip_chars(&t, 400));
        }
    }
    if let Err(e) = ctx.kv_set("recent_records", Value::Array(cur)).await {
        ctx.log(
            "warn",
            &format!("anti_recall save recent failed: {}", e.message),
        );
    }
}

fn source_chat_target(event: &EventEnvelope) -> Target {
    let plat = if event.platform.is_empty() {
        "red"
    } else {
        &event.platform
    };
    let t = if let Some(g) = event.group_id.as_deref().filter(|s| !s.is_empty()) {
        Target::group(plat, g)
    } else {
        Target::private(plat, strip_private(&event.channel_id))
    };
    match t {
        Ok(t) => t.with_login(&event.login_id),
        Err(_) => Target {
            platform: plat.to_string(),
            kind: "group".into(),
            channel_id: event.channel_id.clone(),
            login_id: event.login_id.clone(),
        },
    }
}

async fn flush_batch_now(ctx: &PluginContext, dest_key: &str, batch_id: &str) {
    tokio::time::sleep(Duration::from_millis(BATCH_WINDOW_MS)).await;
    let items = {
        let mut map = store::batches().lock().unwrap_or_else(|e| e.into_inner());
        match map.get(dest_key) {
            Some(slot) if slot.id == batch_id => {
                map.remove(dest_key).map(|s| s.items).unwrap_or_default()
            }
            _ => Vec::new(),
        }
    };
    if items.is_empty() {
        return;
    }
    let Ok(target) = Target::parse(dest_key, "red", "group") else {
        return;
    };
    deliver::deliver_batch(ctx, &target, &items).await;
}

async fn enqueue_item(
    ctx: &PluginContext,
    entry: std::sync::Arc<model::CacheEntry>,
    operator: &str,
    recalled_at: i64,
    cfg: &Cfg,
) {
    let dests = cfg.destinations(
        &entry.kept.platform,
        &entry.kept.self_id,
        &entry.kept.login_id,
    );
    for target in dests {
        let dkey = target.key();
        let batch_id = {
            let mut map = store::batches().lock().unwrap_or_else(|e| e.into_inner());
            let slot = map.entry(dkey.clone()).or_insert_with(|| store::BatchSlot {
                id: format!("b{:x}", now_ms_nanos()),
                items: Vec::new(),
            });
            let fresh = slot.items.is_empty();
            slot.items.push(store::PendingItem {
                entry: entry.clone(),
                operator: operator.to_string(),
                recalled_at,
                forward_records: cfg.forward_records,
                include_media: cfg.include_media,
            });
            if fresh { Some(slot.id.clone()) } else { None }
        };
        if let Some(bid) = batch_id {
            let res = ctx
                .submit_job(
                    "flush_batch",
                    json!({"dest_key": dkey, "batch_id": bid}),
                    json!({
                        "max_attempts": 1, "deadline_ms": 180_000, "priority": 10,
                    }),
                )
                .await;
            if let Err(e) = res {
                ctx.log(
                    "warn",
                    &format!("flush_batch submit failed, run inline: {}", e.message),
                );
                flush_batch_now(ctx, &dkey, &bid).await;
            }
        }
    }
}

struct RecoverArgs {
    login_id: String,
    platform: String,
    self_id: String,
    channel_id: String,
    group: Option<String>,
    group_name: String,
    author: String,
    operator: String,
    message_id: String,
    recalled_at: i64,
    cfg: Cfg,
}

async fn recover_and_deliver(ctx: &PluginContext, args: RecoverArgs) {
    let me = args.self_id.clone();
    for (attempt, delay) in RECOVER_DELAYS_MS.iter().enumerate() {
        if *delay > 0 {
            tokio::time::sleep(Duration::from_millis(*delay)).await;
        }
        if let Some(entry) = store::get_cached(
            &args.login_id,
            &args.channel_id,
            &args.message_id,
            args.cfg.retention_minutes,
        ) {
            if args.author != me || entry.kept.manual_self {
                enqueue_item(ctx, entry, &args.operator, args.recalled_at, &args.cfg).await;
                return;
            }
        }
        // 本人消息只认内存缓存（机器人自发不在缓存里，防止拿历史里机器人的消息误报）
        if args.author == me {
            continue;
        }
        // 宿主消息库精确按 message_id 查（走索引，毫秒级），有 content 和 segments
        if let Some(v) = history_lookup(ctx, &args.message_id, &args.channel_id).await {
            if let Some(kept) = kept_from_remote(
                &args.login_id,
                &args.platform,
                &me,
                &args.channel_id,
                args.group.clone(),
                &args.group_name,
                &args.author,
                &v,
            ) {
                let entry = store::insert_kept(kept, args.cfg.retention_minutes);
                if let Some(entry) = entry {
                    prefetch_for_recovered(ctx, &entry).await;
                    enqueue_item(ctx, entry, &args.operator, args.recalled_at, &args.cfg).await;
                    return;
                }
            }
        }
        // 实现端 MsgStore 回读
        if attempt % 2 == 0 {
            if let Some(v) = platform_lookup(ctx, &args.message_id, &args.channel_id).await {
                if let Some(kept) = kept_from_remote(
                    &args.login_id,
                    &args.platform,
                    &me,
                    &args.channel_id,
                    args.group.clone(),
                    &args.group_name,
                    &args.author,
                    &v,
                ) {
                    let mut k = kept;
                    if k.message_id.is_empty() {
                        k.message_id = args.message_id.clone();
                    }
                    let entry = store::insert_kept(k, args.cfg.retention_minutes);
                    if let Some(entry) = entry {
                        prefetch_for_recovered(ctx, &entry).await;
                        enqueue_item(ctx, entry, &args.operator, args.recalled_at, &args.cfg).await;
                        return;
                    }
                }
            }
        }
    }
    {
        let mut t = store::tally();
        t.missed += 1;
        t.last_error = format!("{} 撤回的消息 {} 未找到原文", now_secs(), args.message_id);
    }
    ctx.log(
        "info",
        &format!(
            "anti_recall original not found for message {} after recovery window",
            args.message_id
        ),
    );
}

async fn history_lookup(ctx: &PluginContext, mid: &str, channel_id: &str) -> Option<Value> {
    let res = tokio::time::timeout(
        Duration::from_secs(3),
        ctx.history_query(
            json!({"message_id": mid, "channel_id": channel_id, "limit": 1, "order": "desc"}),
        ),
    )
    .await
    .ok()?
    .ok()?;
    let arr = res.get("messages").and_then(Value::as_array)?;
    arr.iter()
        .find(|m| m.get("message_id").map(model::value_id).as_deref() == Some(mid))
        .cloned()
}

async fn platform_lookup(ctx: &PluginContext, mid: &str, channel_id: &str) -> Option<Value> {
    tokio::time::timeout(
        Duration::from_millis(3200),
        ctx.call_timeout(
            "message_get",
            json!({"message_id": mid, "channel_id": channel_id}),
            3000,
        ),
    )
    .await
    .ok()?
    .ok()
}

async fn prefetch_for_recovered(ctx: &PluginContext, entry: &std::sync::Arc<model::CacheEntry>) {
    // 恢复路径（重启或缓存未命中）里合并转发/引用/媒体尚未预取：在投递前用短预算补齐，能拿到就不留遗憾
    deliver::prefetch_entry(ctx, entry).await;
}

async fn handle_recalled(ctx: &PluginContext, event: &EventEnvelope, cfg: &Cfg) {
    if !cfg.enabled {
        return;
    }
    let message_id = if !event.message_id.is_empty() {
        event.message_id.clone()
    } else {
        v_str(&event.payload, "/message/id")
    };
    if message_id.is_empty() {
        return;
    }
    let me = event.self_id.clone();
    let author = if event.user_id.is_empty() {
        v_str(&event.payload, "/user/id")
    } else {
        event.user_id.clone()
    };
    let mut operator = v_str(&event.payload, "/operator/id");
    if operator == "0" {
        operator.clear();
    }

    // 判据对齐 V1：bot/号主撤别人（管群）跳过；本人撤回未开 self_recalls 跳过；忽略名单（查作者与 operator）；他人代撤开关
    if operator == me && author != me {
        return;
    }
    if author == me && !cfg.self_recalls {
        return;
    }
    if (!author.is_empty() && cfg.ignores(&author))
        || (!operator.is_empty() && cfg.ignores(&operator))
    {
        return;
    }
    let by_other = !operator.is_empty() && operator != author;
    if by_other && !cfg.operator_recalls {
        return;
    }

    let group = event.group_id.clone().filter(|g| !g.is_empty());
    if !cfg.private && group.is_none() {
        return;
    }
    if cfg.is_destination_conversation(&event.platform, group.as_deref(), &event.channel_id) {
        return;
    }

    let effective_op = if by_other { operator } else { String::new() };

    if let Some(entry) = store::get_cached(
        &event.login_id,
        &event.channel_id,
        &message_id,
        cfg.retention_minutes,
    ) {
        if author == me && !entry.kept.manual_self {
            return;
        }
        // 保留缓存里的真实发送者，如果缓存作者与撤回 user 不一致且撤回 user 非空时以撤回 user 为准（少见跨端修正）
        let mut e = entry;
        if !author.is_empty() && e.kept.user_id != author {
            let mut k = e.kept.clone();
            k.user_id = author.clone();
            if let Some(new_entry) = store::insert_kept(k, cfg.retention_minutes) {
                e = new_entry;
            }
        }
        enqueue_item(ctx, e, &effective_op, now_secs(), cfg).await;
        return;
    }

    if author == me {
        // 自己的消息且缓存里没有（机器人发的或已超期），绝不去记录库翻
        return;
    }

    // 撤回事件自带完整 content（部分实现/mock 会带）时先直接构造，零等待零远程调用
    let direct_content = event
        .payload
        .pointer("/message/content")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !direct_content.is_empty() {
        let v = json!({"content": direct_content, "text": event.text, "message_id": message_id});
        if let Some(kept) = kept_from_remote(
            &event.login_id,
            &event.platform,
            &me,
            &event.channel_id,
            group.clone(),
            &media::group_name_from_payload(&event.payload),
            &author,
            &v,
        ) {
            if let Some(entry) = store::insert_kept(kept, cfg.retention_minutes) {
                enqueue_item(ctx, entry, &effective_op, now_secs(), cfg).await;
                return;
            }
        }
    }

    let args = RecoverArgs {
        login_id: event.login_id.clone(),
        platform: event.platform.clone(),
        self_id: me,
        channel_id: event.channel_id.clone(),
        group,
        group_name: media::group_name_from_payload(&event.payload),
        author,
        operator: effective_op,
        message_id,
        recalled_at: now_secs(),
        cfg: cfg.clone(),
    };
    let res = ctx.submit_job("recover", json!({
        "login_id": args.login_id, "platform": args.platform, "self_id": args.self_id,
        "channel_id": args.channel_id, "group": args.group, "group_name": args.group_name,
        "author": args.author, "operator": args.operator, "message_id": args.message_id,
        "recalled_at": args.recalled_at,
        "cfg": {
            "enabled": args.cfg.enabled, "targets": args.cfg.targets_raw, "target": args.cfg.target_raw,
            "private": args.cfg.private, "operator_recalls": args.cfg.operator_recalls,
            "self_recalls": args.cfg.self_recalls, "forward_records": args.cfg.forward_records,
            "ignore_users": args.cfg.ignore_users, "retention_minutes": args.cfg.retention_minutes,
            "include_media": args.cfg.include_media,
        },
    }), json!({"max_attempts": 1, "deadline_ms": 120_000, "priority": 5})).await;
    if let Err(e) = res {
        ctx.log(
            "warn",
            &format!("recover job submit failed, run inline: {}", e.message),
        );
        recover_and_deliver(ctx, args).await;
    }
}

async fn recover_args_from_payload(payload: &Value) -> RecoverArgs {
    RecoverArgs {
        login_id: payload
            .get("login_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        platform: payload
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("red")
            .to_string(),
        self_id: payload
            .get("self_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        channel_id: payload
            .get("channel_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        group: payload
            .get("group")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        group_name: payload
            .get("group_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        author: payload
            .get("author")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        operator: payload
            .get("operator")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        message_id: payload
            .get("message_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        recalled_at: payload
            .get("recalled_at")
            .and_then(Value::as_i64)
            .unwrap_or_else(now_secs),
        cfg: Cfg::from_value(payload.get("cfg").unwrap_or(&Value::Null)),
    }
}

async fn update_self_config(ctx: &PluginContext, patch: Value) -> Result<String, String> {
    let res = ctx
        .call_timeout("self_config_update", json!({"config": patch}), 30_000)
        .await
        .map_err(|e| e.message)?;
    Ok(res.to_string())
}

async fn set_targets_config(ctx: &PluginContext, targets: &[String]) -> Result<(), String> {
    ctx.call_timeout(
        "self_config_update",
        json!({"config": {"targets": targets, "target": ""}}),
        30_000,
    )
    .await
    .map(|_| ())
    .map_err(|e| e.message)
}

async fn status_text(_ctx: &PluginContext, cfg: &Cfg) -> String {
    let dests = cfg.destinations("red", "", "");
    let dest_label = if cfg.target_raw.is_empty() && cfg.targets_raw.is_empty() {
        "默认号主自己的私聊（未填去处时自动选择）".to_string()
    } else {
        dests.iter().map(|t| t.key()).collect::<Vec<_>>().join("、")
    };
    let (fwd, missed) = {
        let t = store::tally();
        (t.forwarded, t.missed)
    };
    format!(
        "防撤回：{}\n转存去处：{}\n范围：{} ｜ 管理员撤回：{} ｜ 本人撤回：{} ｜ 合并转发记录：{}\n忽略名单：{} 人 ｜ 原文保留：{} 分钟\n本次运行：已转存 {} 条，未找到原文 {} 次",
        if cfg.enabled { "开启" } else { "关闭" },
        dest_label,
        if cfg.private {
            "群聊+私聊"
        } else {
            "仅群聊"
        },
        if cfg.operator_recalls {
            "存"
        } else {
            "不存"
        },
        if cfg.self_recalls {
            "存（机器人自发不存）"
        } else {
            "不存"
        },
        if cfg.forward_records {
            "连内容转存"
        } else {
            "只留文字记录"
        },
        cfg.ignore_users.len(),
        cfg.retention_minutes,
        fwd,
        missed
    )
}

async fn run_command(ctx: &PluginContext, cfg: &Cfg, args: &str, event: &EventEnvelope) -> String {
    let tokens: Vec<&str> = args.split_whitespace().collect();
    if tokens.is_empty() || matches!(tokens[0], "状态" | "status") {
        let d = cfg.destinations(&event.platform, &event.self_id, &event.login_id);
        let mut st = status_text(ctx, cfg).await;
        if cfg.target_raw.is_empty() && cfg.targets_raw.is_empty() && !d.is_empty() {
            st = st.replace(
                "默认号主自己的私聊（未填去处时自动选择）",
                &format!(
                    "默认去处（{}）",
                    d.iter().map(|t| t.masked()).collect::<Vec<_>>().join("、")
                ),
            );
        }
        return st;
    }
    match tokens[0] {
        "开启" | "enable" | "on" => {
            if cfg.enabled {
                return "防撤回已经是开启状态。".to_string();
            }
            match update_self_config(ctx, json!({"enabled": true})).await {
                Ok(_) => "防撤回已开启。".to_string(),
                Err(e) => format!("开启失败：{e}"),
            }
        }
        "关闭" | "disable" | "off" => {
            match update_self_config(ctx, json!({"enabled": false})).await {
                Ok(_) => {
                    "防撤回已关闭（插件进入休眠以省资源；重新开启可在控制台防撤回面板点开启）。"
                        .to_string()
                }
                Err(e) => format!("关闭失败：{e}"),
            }
        }
        "测试" | "test" => {
            let dests = cfg.destinations(&event.platform, &event.self_id, &event.login_id);
            let mut ok_n = 0usize;
            let mut errs = Vec::new();
            for t in &dests {
                let text = "🗑 防撤回试发\n有人撤回消息时，原文与图片会按现在的格式转存到这里。（这是一条测试消息）";
                match ctx
                    .send_to_explicit(
                        t,
                        text,
                        None,
                        &format!(
                            "ar:test:{}",
                            fnv_hex(&format!("{}|{}", t.key(), now_ms_nanos()))
                        ),
                    )
                    .await
                {
                    Ok(_) => ok_n += 1,
                    Err(e) => errs.push(format!("{}: {}", t.masked(), e.message)),
                }
            }
            if errs.is_empty() {
                format!("试发成功：已发送到 {} 个去处。", ok_n)
            } else {
                format!("试发完成：成功 {ok_n} 处，失败：{}", errs.join("；"))
            }
        }
        "目标" | "target" | "去处" => {
            if tokens.len() < 3 {
                return "用法：防撤回 目标 添加 <群号 / private:QQ号 / 平台:group:群号 / wechat:private:wxid_…>，或 防撤回 目标 删除 <目标>".to_string();
            }
            let mut cur: Vec<String> = cfg.targets_raw.clone();
            let raw_val = tokens[2..].join(" ");
            match tokens[1] {
                "添加" | "add" => {
                    let mut entries = model::split_entries(&raw_val);
                    if entries.is_empty() {
                        return "目标为空，未添加。".into();
                    }
                    for e in &mut entries {
                        if let Ok(t) = Target::parse(e, "red", "group") {
                            *e = t.key();
                        }
                    }
                    for e in &entries {
                        if !cur.iter().any(|x| {
                            x == e
                                || Target::parse(x, "red", "group")
                                    .ok()
                                    .is_some_and(|t| t.key() == *e)
                        }) {
                            cur.push(e.clone());
                        }
                    }
                    match set_targets_config(ctx, &cur).await {
                        Ok(_) => format!("已添加转存去处：{}", entries.join("、")),
                        Err(e) => format!("添加失败：{e}"),
                    }
                }
                "删除" | "remove" | "del" => {
                    let want = raw_val.trim();
                    let want_key = Target::parse(want, "red", "group")
                        .map(|t| t.key())
                        .unwrap_or_else(|_| want.to_string());
                    let before = cur.len();
                    cur.retain(|x| x != want && x != &want_key);
                    if cur.len() == before {
                        return format!("去处里本来就没有：{want}");
                    }
                    match set_targets_config(ctx, &cur).await {
                        Ok(_) => format!("已删除去处：{want}"),
                        Err(e) => format!("删除失败：{e}"),
                    }
                }
                _ => "用法：防撤回 目标 添加/删除 <目标>".to_string(),
            }
        }
        other => format!(
            "未知子命令「{other}」。可用：状态 | 开启 | 关闭 | 测试 | 目标 添加/删除 <目标>"
        ),
    }
}

struct AntiRecall;

#[async_trait::async_trait]
impl Plugin for AntiRecall {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("anti_recall manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        // 清理旧 2.0 版本留下的 KV settings 覆盖键：配置统一以 config.toml 为唯一真相
        let _ = ctx.kv_del("settings").await;
        let cfg = Cfg::from_value(&ctx.config());
        media::trim_media_force(&ctx.data_dir(), cfg.retention_minutes);
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = Cfg::from_value(&ctx.config());
        match event.topic.as_str() {
            "message.created" => {
                if let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) {
                    media::trim_media(&ctx.data_dir(), cfg.retention_minutes);
                    store::note_seen(group, &media::group_name_from_payload(&event.payload));
                }
                // 缓存原文（receive 观察，非指令一律 Continue 不消费，绝不影响其他插件）
                if cfg.enabled
                    && !cfg.is_destination_conversation(
                        &event.platform,
                        event.group_id.as_deref(),
                        &event.channel_id,
                    )
                {
                    if group_allows_cached(&cfg, &event) {
                        if let Some(kept) = kept_from_event(&event) {
                            let need_prefetch = kept.forward_id().is_some()
                                || kept.reply_id().is_some()
                                || kept.segments.iter().any(|s| {
                                    matches!(
                                        s.get("type").and_then(Value::as_str),
                                        Some("image" | "record" | "audio")
                                    )
                                });
                            if let Some(entry) = store::insert_kept(kept, cfg.retention_minutes) {
                                if need_prefetch {
                                    let pending = store::PENDING_PREFETCH.load(Ordering::Relaxed);
                                    if pending < store::MAX_PENDING_PREFETCH {
                                        store::PENDING_PREFETCH.fetch_add(1, Ordering::Relaxed);
                                        let key = store::conv_key(
                                            &entry.kept.login_id,
                                            &entry.kept.channel_id,
                                            &entry.kept.message_id,
                                        );
                                        if let Err(e) = ctx.submit_job("prefetch", json!({"key": key}), json!({"max_attempts": 1, "deadline_ms": 90_000, "priority": -5})).await {
                                            store::PENDING_PREFETCH.fetch_sub(1, Ordering::Relaxed);
                                            let _ = e;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // 指令「防撤回」由 command_owner 归属到本插件时 command 字段才有值
                if let Some(command) = event.command.as_ref() {
                    if command.name == "防撤回" {
                        let reply = run_command(ctx, &cfg, &command.args, &event).await;
                        let target = source_chat_target(&event);
                        let op_id = format!(
                            "ar:cmd:{}",
                            fnv_hex(&format!("{}|{}", event.message_id, event.event_id))
                        );
                        if let Err(e) = ctx.send_to_explicit(&target, &reply, None, &op_id).await {
                            ctx.log(
                                "warn",
                                &format!("anti_recall command reply failed: {}", e.message),
                            );
                        }
                        return EventResult {
                            action: EventAction::Consume,
                            rewrite_text: None,
                        };
                    }
                }
                EventResult::default()
            }
            "message.recalled" => {
                handle_recalled(ctx, &event, &cfg).await;
                EventResult::default()
            }
            _ => EventResult::default(),
        }
    }

    async fn on_job(&self, ctx: &PluginContext, job: JobEnvelope) -> Result<Value, ProtoError> {
        match job.kind.as_str() {
            "prefetch" => {
                store::PENDING_PREFETCH.fetch_sub(1, Ordering::Relaxed);
                let key = job.payload.get("key").and_then(Value::as_str).unwrap_or("");
                let entry = {
                    let found = store::get_entry_by_key(key);
                    found
                };
                if let Some(entry) = entry {
                    deliver::prefetch_entry(ctx, &entry).await;
                }
                Ok(json!({"ok": true}))
            }
            "recover" => {
                let args = recover_args_from_payload(&job.payload).await;
                recover_and_deliver(ctx, args).await;
                Ok(json!({"ok": true}))
            }
            "flush_batch" => {
                let dest_key = job
                    .payload
                    .get("dest_key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let batch_id = job
                    .payload
                    .get("batch_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !dest_key.is_empty() && !batch_id.is_empty() {
                    flush_batch_now(ctx, &dest_key, &batch_id).await;
                }
                Ok(json!({"ok": true}))
            }
            other => Err(ProtoError::new(
                "unsupported",
                format!("unknown anti_recall job kind {other}"),
            )),
        }
    }

    async fn on_config_changed(&self, _ctx: &PluginContext, _config: Value) {}

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "anti_recall_console" {
            return Ok(json!({}));
        }
        let cfg = Cfg::from_value(&ctx.config());
        let mut dest_list = Vec::new();
        if !cfg.target_raw.is_empty() || !cfg.targets_raw.is_empty() {
            for t in cfg.destinations("red", "", "") {
                let label = if t.kind == "group" {
                    format!("群 {}", t.channel_id)
                } else {
                    format!("私聊 {}", t.channel_id)
                };
                dest_list.push(json!({"key": t.key(), "kind": t.kind, "channel_id": t.channel_id, "platform": t.platform, "label": label}));
            }
        } else {
            let logins =
                tokio::time::timeout(Duration::from_secs(3), ctx.call("satori_logins", json!({})))
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or(Value::Null);
            let conns = logins
                .get("connections")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for conn in conns {
                let online = conn.get("online").and_then(Value::as_bool).unwrap_or(false)
                    || conn
                        .get("events_live")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                if !online {
                    continue;
                }
                let plat = conn
                    .get("platform")
                    .and_then(Value::as_str)
                    .unwrap_or("red");
                let sid = conn.get("self_id").and_then(Value::as_str).unwrap_or("");
                let lid = conn.get("login_id").and_then(Value::as_str).unwrap_or("");
                if sid.is_empty() {
                    continue;
                }
                for t in cfg.destinations(plat, sid, lid) {
                    let label = if t.kind == "group" {
                        format!("群 {}", t.channel_id)
                    } else if model::is_wechat_platform(plat) {
                        "微信「文件传输助手」".to_string()
                    } else {
                        format!("号主自己的私聊（QQ {}）", t.channel_id)
                    };
                    dest_list.push(json!({"key": t.key(), "kind": t.kind, "channel_id": t.channel_id, "platform": t.platform, "label": label}));
                }
            }
        }
        let recent = ctx
            .kv_get("recent_records")
            .await
            .ok()
            .flatten()
            .unwrap_or(json!([]));
        let tally_json = {
            let t = store::tally();
            json!({"forwarded": t.forwarded, "missed": t.missed, "batches": t.batches,
                "last_at": t.last_at, "last_headline": t.last_headline, "last_error": t.last_error})
        };
        Ok(json!({
            "panel": "anti_recall_console",
            "enabled": cfg.enabled,
            "destinations": dest_list,
            "uses_default_destination": cfg.target_raw.is_empty() && cfg.targets_raw.is_empty(),
            "default_note": "未指定去处时自动发到号主自己的私聊（QQ 与自己的会话，微信文件传输助手）",
            "private": cfg.private,
            "operator_recalls": cfg.operator_recalls,
            "self_recalls": cfg.self_recalls,
            "forward_records": cfg.forward_records,
            "ignore_users": cfg.ignore_users,
            "include_media": cfg.include_media,
            "retention_minutes": cfg.retention_minutes,
            "tally": tally_json,
            "recent": recent,
            "seen_groups": store::seen_group_list(),
            "recent_count": recent.as_array().map(Vec::len).unwrap_or(0),
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "anti_recall_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        let cfg = Cfg::from_value(&ctx.config());
        match action {
            "toggle_enabled" => {
                let next = !cfg.enabled;
                update_self_config(ctx, json!({"enabled": next}))
                    .await
                    .map_err(|e| ProtoError::new("config_failed", e))?;
                Ok(json!({"ok": true, "enabled": next}))
            }
            "add_target" => {
                let raw = params.get("target").and_then(Value::as_str).unwrap_or("");
                let entries = model::split_entries(raw);
                if entries.is_empty() {
                    return Ok(json!({"ok": false, "error": "请输入有效的群号或私聊目标"}));
                }
                let mut cur = cfg.targets_raw.clone();
                let mut added = Vec::new();
                for e in entries {
                    let key = Target::parse(&e, "red", "group")
                        .map(|t| t.key())
                        .unwrap_or(e.clone());
                    if !cur.contains(&key) {
                        cur.push(key.clone());
                        added.push(key);
                    }
                }
                set_targets_config(ctx, &cur)
                    .await
                    .map_err(|e| ProtoError::new("config_failed", e))?;
                Ok(json!({"ok": true, "added": added, "targets": cur}))
            }
            "remove_target" => {
                let raw = params
                    .get("target")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if raw.is_empty() {
                    return Ok(json!({"ok": false, "error": "缺少 target"}));
                }
                let key = Target::parse(raw, "red", "group")
                    .map(|t| t.key())
                    .unwrap_or_else(|_| raw.to_string());
                let mut cur = cfg.targets_raw.clone();
                cur.retain(|x| x != raw && x != &key);
                set_targets_config(ctx, &cur)
                    .await
                    .map_err(|e| ProtoError::new("config_failed", e))?;
                Ok(json!({"ok": true, "targets": cur}))
            }
            "test_send" => {
                let custom_target = params
                    .get("target")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let dests = if let Some(raw) = custom_target {
                    let t = Target::parse(raw, "red", "group")
                        .map_err(|e| ProtoError::new("bad_params", e))?;
                    vec![t]
                } else {
                    cfg.destinations("red", "", "")
                };
                if dests.is_empty() {
                    return Ok(json!({"ok": false, "error": "当前没有可用登录账号与去处"}));
                }
                let mut ok_n = 0usize;
                let mut errs = Vec::new();
                for t in &dests {
                    let text = "🗑 防撤回试发\n有人撤回消息时，原文与图片会按现在的格式转存到这里。（这是一条测试消息）";
                    match ctx
                        .send_to_explicit(
                            t,
                            text,
                            None,
                            &format!(
                                "ar:ptest:{}",
                                fnv_hex(&format!("{}|{}", t.key(), now_ms_nanos()))
                            ),
                        )
                        .await
                    {
                        Ok(_) => ok_n += 1,
                        Err(e) => errs.push(format!("{}: {}", t.masked(), e.message)),
                    }
                }
                Ok(
                    json!({"ok": errs.is_empty(), "sent": ok_n, "total": dests.len(), "errors": errs}),
                )
            }
            "clear_recent" => {
                ctx.kv_del("recent_records").await?;
                Ok(json!({"ok": true, "cleared": true}))
            }
            other => Err(ProtoError::new(
                "unknown_action",
                format!("unknown action {other}"),
            )),
        }
    }
}

fn group_allows_cached(cfg: &Cfg, event: &EventEnvelope) -> bool {
    if event.group_id.is_none() && !cfg.private {
        return false;
    }
    true
}

fn main() {
    acumen_sdk::run(AntiRecall);
}
