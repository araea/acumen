use crate::{Config, book_lock, gate, match_rule, model, render};
use acumen_sdk::{EventEnvelope, PluginContext};
use serde_json::Value;

fn at_bot(event: &EventEnvelope) -> bool {
    if event.self_id.is_empty() {
        return false;
    }
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            if seg.get("type").and_then(Value::as_str) == Some("at") {
                let id = seg
                    .pointer("/data/id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if id == event.self_id {
                    return true;
                }
            }
        }
    }
    event.text.contains(&format!("@{}", event.self_id))
}

fn command_prefix(ctx: &PluginContext, text: &str) -> Option<String> {
    let trimmed = text.trim_start();
    let prefixes = ctx
        .instance_info()
        .get("prefixes")
        .and_then(Value::as_array)?;
    for p in prefixes {
        let Some(p) = p.as_str() else {
            continue;
        };
        if !p.is_empty() && trimmed.starts_with(p) {
            return Some(p.to_string());
        }
    }
    None
}

pub async fn answer(ctx: &PluginContext, event: &EventEnvelope, cfg: &Config) -> bool {
    if !cfg.enabled {
        return false;
    }
    // 与 V1 一致：机器人代发回声不回；号主亲手发的（manual_self 或 qq-client 前缀）按 owner_triggers 决定。
    if !event.self_id.is_empty() && event.user_id == event.self_id {
        let manual_self = event
            .payload
            .pointer("/satori_qq/manual_self")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || event
                .payload
                .pointer("/user/id")
                .and_then(Value::as_str)
                .is_some_and(|s| s.starts_with("qq-client:"));
        if !manual_self || !cfg.owner_triggers {
            return false;
        }
    }
    let text = event.text.as_str();
    if text.trim().is_empty() || event.user_id.is_empty() {
        return false;
    }
    if cfg.ignore_users.iter().any(|u| u == &event.user_id) {
        return false;
    }
    let group = event.group_id.as_deref().filter(|g| !g.is_empty());
    let prefix = command_prefix(ctx, text);
    let asked = match_rule::Asked::new(text, at_bot(event), group, prefix.as_deref());
    let found = {
        let _guard = book_lock().lock().await;
        let book = model::load_book(ctx);
        match_rule::best(&book.rules, &asked, cfg.limits.contains_max_chars)
            .map(|(rule, kw)| (rule.clone(), kw))
    };
    let Some((rule, keyword)) = found else {
        return false;
    };
    let place = match group {
        Some(g) => g.to_string(),
        None => format!("private:{}", event.user_id),
    };
    {
        let mut g = gate::gate();
        if let Some(why) = g.hold(&place, &event.user_id, &rule, cfg) {
            ctx.log("info", &format!("autoreply held: {why}"));
            return false;
        }
        g.pass(&place, &event.user_id, &rule, cfg);
    }
    if rule.replies.is_empty() {
        return false;
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0);
    let chosen = &rule.replies[nanos % rule.replies.len()];
    let name = event
        .payload
        .pointer("/member/user/name")
        .and_then(Value::as_str)
        .or_else(|| event.payload.pointer("/user/name").and_then(Value::as_str))
        .or_else(|| {
            event
                .payload
                .pointer("/sender/name")
                .and_then(Value::as_str)
        })
        .unwrap_or(&event.user_id)
        .to_string();
    let bot_name = event
        .payload
        .pointer("/self/name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("知微");
    let asker = render::Asker {
        user_id: &event.user_id,
        name: &name,
        group,
        keyword: &keyword,
        bot_id: &event.self_id,
        bot_name,
    };
    let quote = if cfg.quote && !event.message_id.is_empty() {
        Some(event.message_id.as_str())
    } else {
        None
    };
    let sent = render::send_reply(ctx, &rule, chosen, &asker, quote).await;
    if sent {
        let _guard = book_lock().lock().await;
        let mut book = model::load_book(ctx);
        if let Some(r) = book.rules.iter_mut().find(|r| r.id == rule.id) {
            r.hits += 1;
            r.last_hit = model::now_secs();
        }
        if let Err(error) = model::save_book(ctx, &book) {
            ctx.log("warn", &format!("save hits failed: {error}"));
        }
        ctx.log(
            "info",
            &format!("autoreply rule #{} matched for {}", rule.id, event.user_id),
        );
    }
    sent
}
