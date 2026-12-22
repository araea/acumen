use acumen_proto::Manifest;
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Item {
    title: String,
    link: String,
    summary: String,
    key: String,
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
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\u{22}").replace("&#39;", "\u{27}");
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

fn parse_items(xml: &str) -> Vec<Item> {
    let mut items = Vec::new();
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
        let key = if link.is_empty() { title.clone() } else { link.clone() };
        if items.iter().all(|it: &Item| it.key != key) {
            items.push(Item { title, link, summary, key });
        }
    }
    items
}

fn parse_target(raw: &str) -> (String, Option<String>) {
    if let Some(rest) = raw.strip_prefix("user:") {
        (rest.to_string(), None)
    } else if let Some(rest) = raw.strip_prefix("group:") {
        (rest.to_string(), Some(rest.to_string()))
    } else {
        (raw.to_string(), Some(raw.to_string()))
    }
}

struct AiNews;

#[async_trait::async_trait]
impl Plugin for AiNews {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("ai_news manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), acumen_proto::ProtoError> {
        let cfg = ctx.config();
        if !cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
            return Ok(());
        }
        let every = cfg.get("interval_seconds").and_then(Value::as_u64).unwrap_or(3600).max(5);
        let targets: Vec<String> = cfg.get("targets").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        let feeds: Vec<String> = cfg.get("feeds").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        for (slot, raw) in targets.iter().enumerate() {
            let (channel, group) = parse_target(raw);
            if channel.is_empty() {
                continue;
            }
            if let Err(error) = ctx.schedule_set_for(&format!("digest-{slot}"), every, &channel, group.as_deref(), json!({"target": raw, "slot": slot})).await {
                ctx.log("error", &format!("schedule failed for {raw}: {error}"));
            }
        }
        if feeds.is_empty() {
            ctx.log("warn", "ai_news feeds is empty; digest will not send");
        }
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        if event.topic != "schedule.tick" {
            return EventResult::default();
        }
        let cfg = ctx.config();
        if !cfg.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
            return EventResult::default();
        }
        let feeds: Vec<String> = cfg.get("feeds").and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        if feeds.is_empty() {
            return EventResult::default();
        }
        let mut items: Vec<Item> = Vec::new();
        for feed in &feeds {
            match ctx.http_get(feed, 512 * 1024).await {
                Ok(value) => {
                    let status = value.get("status").and_then(Value::as_u64).unwrap_or(0);
                    let body = value.get("body").and_then(Value::as_str).unwrap_or("");
                    if status == 200 {
                        items.extend(parse_items(body));
                    } else {
                        ctx.log("warn", &format!("feed {feed} returned HTTP {status}"));
                    }
                }
                Err(error) => ctx.log("warn", &format!("feed {feed} fetch failed: {error}")),
            }
        }
        if items.is_empty() {
            ctx.log("info", "no feed items fetched");
            return EventResult::default();
        }
        let seen_value = ctx.kv_get("seen").await.ok().flatten().unwrap_or_else(|| json!({}));
        let mut seen = seen_value.as_object().cloned().unwrap_or_default();
        let cutoff = now_secs() - 7 * 86400;
        seen.retain(|_, v| v.as_i64().unwrap_or(0) >= cutoff);
        let fresh: Vec<Item> = items.into_iter().filter(|it| !seen.contains_key(&it.key)).collect();
        let max_items = cfg.get("max_items").and_then(Value::as_u64).unwrap_or(5).clamp(1, 20) as usize;
        let chosen: Vec<Item> = fresh.into_iter().take(max_items).collect();
        if chosen.is_empty() {
            ctx.log("info", "no new items");
            return EventResult::default();
        }
        let title = cfg.get("title").and_then(Value::as_str).unwrap_or("AI 资讯");
        let include_summary = cfg.get("include_summary").and_then(Value::as_bool).unwrap_or(true);
        let mut text = format!("{title}\n");
        for (i, item) in chosen.iter().enumerate() {
            text.push_str(&format!("{}. {}\n", i + 1, item.title));
            if include_summary && !item.summary.is_empty() {
                text.push_str(&format!("{}\n", item.summary));
            }
            if !item.link.is_empty() {
                text.push_str(&format!("{}\n", item.link));
            }
        }
        match ctx.send_text(text.trim()).await {
            Ok(receipt) => {
                let now = now_secs();
                for item in &chosen {
                    seen.insert(item.key.clone(), json!(now));
                }
                let _ = ctx.kv_set("seen", Value::Object(seen)).await;
                ctx.log("info", &format!("digest sent {} items via {}", chosen.len(), receipt.message_ids.join(",")));
            }
            Err(error) => ctx.log("error", &format!("digest send failed: {error}")),
        }
        EventResult { action: EventAction::Continue, rewrite_text: None }
    }
}

fn main() {
    acumen_sdk::run(AiNews);
}
