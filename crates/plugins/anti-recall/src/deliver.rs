use crate::media::{
    ensure_local, media_kind, media_label, safe_display_name, seg_ext, seg_mime,
    upload_url_for_local,
};
use crate::model::{CacheEntry, ForwardData, FwdNode, Kept, QuoteData, value_id};
use crate::store::PendingItem;
use acumen_sdk::{PluginContext, Target};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};

pub const FORWARD_CARD_NODES: usize = 40;
pub const FORWARD_TEXT_CHARS: usize = 600;

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn xml_attr(s: &str) -> String {
    xml_escape(s).replace('"', "&quot;")
}

fn clock_hms(at: i64) -> String {
    chrono::DateTime::from_timestamp(at.max(1), 0)
        .map(|dt| {
            dt.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                .format("%H:%M:%S")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn clip_chars(s: &str, max: usize) -> String {
    let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = t.chars().collect();
    if chars.len() <= max {
        return t;
    }
    let mut out: String = chars.into_iter().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub fn headline(kept: &Kept, operator: &str, recalled_at: i64) -> String {
    let place = match &kept.group {
        Some(g) if !kept.group_name.is_empty() => format!("「{}」（{g}）", kept.group_name),
        Some(g) => format!("群 {g}"),
        None => "私聊".to_string(),
    };
    let who = if kept.name.trim().is_empty() || kept.name == kept.user_id {
        kept.user_id.clone()
    } else {
        format!("{}（{}）", kept.name, kept.user_id)
    };
    let by = if operator.is_empty() {
        String::new()
    } else {
        format!("，由 {operator} 撤回")
    };
    let what = if kept
        .segments
        .iter()
        .any(|s| s.get("type").and_then(Value::as_str) == Some("forward"))
    {
        "一条合并转发"
    } else {
        "一条消息"
    };
    format!(
        "🗑 防撤回记录\n{who} 在{place}撤回了{what}{by}\n{} 发出 · {} 撤回",
        clock_hms(kept.at),
        clock_hms(recalled_at),
    )
}

pub fn quote_line(q: Option<&QuoteData>, has_reply: bool) -> Option<String> {
    if !has_reply {
        return None;
    }
    let Some(q) = q else {
        return Some("↪ 回复了一条消息（原文没取到）".to_string());
    };
    let who = match (q.name.trim(), q.user_id.trim()) {
        ("", "") => "某人".to_string(),
        ("", id) => id.to_string(),
        (name, "") => name.to_string(),
        (name, id) => format!("{name}（{id}）"),
    };
    let body = plain_summary(&q.segments, &q.text, false);
    let body = body.replace("[合并转发里的转发]", "[合并转发]");
    if body.trim().is_empty() {
        return Some(format!("↪ 回复 {who} 的一条消息"));
    }
    Some(format!("↪ 回复 {who}：{}", clip_chars(&body, 140)))
}

pub fn plain_summary(segments: &[Value], fallback_text: &str, include_media: bool) -> String {
    let mut out = String::new();
    for seg in segments {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("text");
        let data = seg.get("data").cloned().unwrap_or(Value::Null);
        match kind {
            "text" => out.push_str(data.get("text").and_then(Value::as_str).unwrap_or("")),
            "at" => {
                let name = data
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| data.get("id").and_then(Value::as_str))
                    .unwrap_or("某人");
                if data.get("type").and_then(Value::as_str) == Some("all") {
                    out.push_str("@全体成员 ");
                } else {
                    out.push_str(&format!("@{name} "));
                }
            }
            "image" => {
                let _ = include_media;
                out.push_str("[图片]");
            }
            "face" | "emoji" | "mface" => out.push_str("[表情]"),
            "record" | "audio" => out.push_str("[语音]"),
            "video" => out.push_str("[视频]"),
            "file" => {
                let name = data.get("name").and_then(Value::as_str).unwrap_or("");
                out.push_str(&if name.is_empty() {
                    "[文件]".into()
                } else {
                    format!("[文件：{name}]")
                });
            }
            "reply" | "quote" => {}
            "forward" => out.push_str("[合并转发]"),
            "json" | "lightapp" | "xml" | "ark" | "button" => out.push_str("[卡片消息]"),
            "poke" => out.push_str("[戳一戳]"),
            "dice" => out.push_str("[骰子]"),
            "rps" => out.push_str("[猜拳]"),
            other => {
                let t = data.get("text").and_then(Value::as_str).unwrap_or("");
                if t.is_empty() {
                    out.push_str(&format!("[{other}]"));
                } else {
                    out.push_str(t);
                }
            }
        }
    }
    if out.trim().is_empty() && !fallback_text.trim().is_empty() {
        out = fallback_text.to_string();
    }
    out
}

struct PreparedBody {
    /// 纯文本预览（纯文本正文时直接发它，回执与对账最干净）
    plain: String,
    /// 带内联图片的 XML（有内联图片时发 XML）
    xml: String,
    has_inline_image: bool,
    separate: Vec<(String, String, String, String)>, // (kind, rel, name, mime)
    forward_card_xml: Option<String>,
    forward_card_only_text: Option<String>,
}

async fn upload_local_image(
    ctx: &PluginContext,
    target: &Target,
    rel: &str,
    seg: &Value,
) -> Option<String> {
    let url = seg
        .pointer("/data/src")
        .and_then(Value::as_str)
        .unwrap_or("");
    let ext = seg_ext("image", url, seg);
    let mime = seg_mime("image", &ext);
    upload_url_for_local(ctx, target, rel, &mime).await
}

async fn fetch_forward_view(ctx: &PluginContext, kept: &Kept) -> Option<ForwardData> {
    let fid = kept.forward_id().unwrap_or_default();
    let mut params = json!({ "message_id": kept.message_id, "channel_id": kept.channel_id });
    if !fid.is_empty() {
        params["id"] = json!(fid);
    }
    let res = tokio::time::timeout(
        Duration::from_secs(10),
        ctx.call_timeout("forward_read", params, 9_000),
    )
    .await
    .ok()?
    .ok()?;
    let raw_nodes = res
        .get("nodes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if raw_nodes.is_empty() {
        return None;
    }
    let mut nodes = Vec::new();
    for n in raw_nodes.into_iter().take(120) {
        let u = n.get("user").cloned().unwrap_or(Value::Null);
        let user_id = u
            .get("id")
            .map(value_id)
            .filter(|s| !s.is_empty())
            .or_else(|| n.get("user_id").map(value_id).filter(|s| !s.is_empty()))
            .unwrap_or_else(|| "0".into());
        let name = u
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                u.get("nick")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(&user_id)
            .to_string();
        let segments = n
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let text = n
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let time = n.get("time").and_then(Value::as_i64).unwrap_or(0);
        nodes.push(FwdNode {
            user_id,
            name,
            time,
            text,
            segments,
        });
    }
    if nodes.is_empty() {
        None
    } else {
        Some(ForwardData {
            nodes,
            truncated: false,
        })
    }
}

async fn fetch_quote_data(ctx: &PluginContext, entry: &CacheEntry) -> Option<QuoteData> {
    let qid = entry.kept.reply_id()?;
    if let Some(c) =
        crate::store::find_cached_message(&entry.kept.login_id, &entry.kept.channel_id, &qid)
    {
        if c.message_id == qid && !c.text.is_empty() || c.segments.len() > 0 {
            return Some(QuoteData {
                user_id: c.user_id,
                name: c.name,
                text: c.text,
                segments: c.segments,
            });
        }
    }
    let res = tokio::time::timeout(
        Duration::from_millis(3500),
        ctx.call_timeout(
            "message_get",
            json!({ "message_id": qid, "channel_id": entry.kept.channel_id }),
            3200,
        ),
    )
    .await
    .ok()?
    .ok()?;
    let msg = res.get("message").cloned().unwrap_or(Value::Null);
    let text = res
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let segments = res
        .get("segments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if text.is_empty() && segments.is_empty() {
        return None;
    }
    let u = msg.get("user").cloned().unwrap_or(Value::Null);
    let user_id = u
        .get("id")
        .map(value_id)
        .filter(|s| !s.is_empty())
        .unwrap_or_default();
    let name = msg
        .pointer("/member/nick")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            u.get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .to_string();
    Some(QuoteData {
        user_id,
        name,
        text,
        segments,
    })
}

pub async fn prefetch_entry(ctx: &PluginContext, entry: &CacheEntry) {
    let kept = &entry.kept;
    // 图和语音后台落盘（并发受全局 prefetch 任务门控限制）
    let mut futs = Vec::new();
    for seg in &kept.segments {
        let k = seg.get("type").and_then(Value::as_str).unwrap_or("");
        if matches!(k, "image" | "record" | "audio") {
            futs.push(ensure_local(ctx, seg, 25_000));
        }
    }
    for f in futs {
        let _ = f.await;
    }
    if kept.forward_id().is_some() {
        let slot = &entry.forward;
        if !slot.initialized() {
            let view = fetch_forward_view(ctx, kept).await;
            if let Some(v) = &view {
                for node in &v.nodes {
                    for seg in &node.segments {
                        if seg.get("type").and_then(Value::as_str) == Some("image") {
                            let _ = ensure_local(ctx, seg, 20_000).await;
                        }
                    }
                }
            }
            let _ = slot.set(view);
        }
    }
    if kept.reply_id().is_some() && !entry.quote.initialized() {
        let q = fetch_quote_data(ctx, entry).await;
        let _ = entry.quote.set(q);
    }
}

fn flatten_node_text_and_imgs(node: &FwdNode, img_xml_by_idx: &[Option<String>]) -> String {
    let mut xml = String::new();
    let segs = if node.segments.is_empty() && !node.text.is_empty() {
        vec![json!({"type": "text", "data": {"text": node.text}})]
    } else {
        node.segments.clone()
    };
    let mut img_i = 0usize;
    for seg in &segs {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                let t = seg
                    .pointer("/data/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                xml.push_str(&xml_escape(t));
            }
            "image" => {
                if let Some(Some(tag)) = img_xml_by_idx.get(img_i) {
                    xml.push_str(tag);
                } else {
                    xml.push_str("[图片]");
                }
                img_i += 1;
            }
            "at" => {
                let data = seg.get("data").cloned().unwrap_or(Value::Null);
                let label = data
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| data.get("id").and_then(Value::as_str))
                    .unwrap_or("某人");
                xml.push_str(&xml_escape(&format!("@{label} ")));
            }
            "face" | "emoji" | "mface" => xml.push_str("[表情]"),
            "record" | "audio" => xml.push_str("[语音]"),
            "video" => xml.push_str("[视频]"),
            "file" => {
                let name = seg
                    .pointer("/data/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                xml.push_str(&xml_escape(&if name.is_empty() {
                    "[文件]".into()
                } else {
                    format!("[文件：{name}]")
                }));
            }
            "reply" | "quote" => xml.push_str("（回复了一条消息）"),
            "forward" | "node" => xml.push_str("[合并转发里的转发]"),
            "json" | "lightapp" | "xml" | "ark" => xml.push_str("[卡片消息]"),
            other => xml.push_str(&xml_escape(&format!("[{other}]"))),
        }
    }
    if xml.trim().is_empty() {
        xml.push_str(&xml_escape(if node.text.is_empty() {
            "[空消息]"
        } else {
            &node.text
        }));
    }
    xml
}

async fn build_forward_card(ctx: &PluginContext, target: &Target, view: &ForwardData) -> String {
    let mut out = String::from("<message forward=\"true\">");
    let total = view.nodes.len();
    let take = total.min(FORWARD_CARD_NODES);
    for node in view.nodes.iter().take(take) {
        let mut img_xmls: Vec<Option<String>> = Vec::new();
        for seg in &node.segments {
            if seg.get("type").and_then(Value::as_str) == Some("image") {
                let tag = match ensure_local(ctx, seg, 15_000).await {
                    Some(rel) => upload_local_image(ctx, target, &rel, seg)
                        .await
                        .map(|u| format!("<img src=\"{}\"/>", xml_attr(&u))),
                    None => None,
                };
                img_xmls.push(tag);
            }
        }
        // node.segments 为空但有 text 的情况前面已处理，图片计数对齐 node.segments
        let body = flatten_node_text_and_imgs(node, &img_xmls);
        let author_name = if node.name.is_empty() {
            &node.user_id
        } else {
            &node.name
        };
        out.push_str(&format!(
            "<message><author id=\"{}\" name=\"{}\"/>{}</message>",
            xml_attr(if node.user_id.is_empty() {
                "0"
            } else {
                &node.user_id
            }),
            xml_attr(author_name),
            body
        ));
    }
    if total > take {
        out.push_str(&format!(
            "<message><author id=\"0\" name=\"防撤回\"/>（还有 {} 条记录没有转存）</message>",
            total - take
        ));
    }
    out.push_str("</message>");
    out
}

fn forward_text(view: &ForwardData) -> String {
    if view.nodes.is_empty() {
        return "（合并转发的内容没取到）".to_string();
    }
    let mut lines = Vec::new();
    for (i, n) in view.nodes.iter().take(60).enumerate() {
        let who = if n.name.is_empty() {
            &n.user_id
        } else {
            &n.name
        };
        let text = plain_summary(&n.segments, &n.text, true);
        lines.push(format!("{}. {}: {}", i + 1, who, clip_chars(&text, 120)));
    }
    if view.nodes.len() > 60 {
        lines.push(format!("…（共 {} 条，其余略）", view.nodes.len()));
    }
    format!(
        "合并转发里的聊天记录：\n{}",
        clip_chars(&lines.join("\n"), FORWARD_TEXT_CHARS * 3)
    )
}

fn seg_field(data: &Value, keys: &[&str]) -> String {
    for key in keys {
        if let Some(v) = data.get(*key) {
            match v {
                Value::String(s) if !s.trim().is_empty() => return s.clone(),
                Value::Number(n) => return n.to_string(),
                _ => {}
            }
        }
    }
    String::new()
}

fn is_uncertain(error: &acumen_proto::ProtoError) -> bool {
    matches!(
        error.code.as_str(),
        "send_unknown" | "timeout" | "closed" | "cancelled" | "action_unknown" | "backpressure"
    )
}

async fn prepare(ctx: &PluginContext, target: &Target, item: &PendingItem) -> PreparedBody {
    let entry = &item.entry;
    let kept = &entry.kept;
    let mut head = headline(kept, &item.operator, item.recalled_at);
    if kept.reply_id().is_some() {
        let q = tokio::time::timeout(Duration::from_secs(3), async {
            if let Some(v) = entry.quote.get() {
                return v.clone();
            }
            let v = fetch_quote_data(ctx, entry).await;
            let _ = entry.quote.set(v.clone());
            v
        })
        .await
        .ok()
        .flatten();
        if let Some(line) = quote_line(q.as_ref(), true) {
            head.push('\n');
            head.push_str(&line);
        }
    }

    let view: Option<ForwardData> = if kept.forward_id().is_some() {
        tokio::time::timeout(Duration::from_secs(8), async {
            if let Some(v) = entry.forward.get() {
                return v.clone();
            }
            let v = fetch_forward_view(ctx, kept).await;
            let _ = entry.forward.set(v.clone());
            v
        })
        .await
        .ok()
        .flatten()
    } else {
        None
    };
    let has_fwd_view = view.as_ref().is_some_and(|v| !v.nodes.is_empty());

    let mut plain_body = format!("{head}\n");
    let mut xml_body = format!("{}\n", xml_escape(&head));
    let mut has_inline_image = false;
    let mut separate: Vec<(String, String, String, String)> = Vec::new();

    for seg in &kept.segments {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                let t = seg
                    .pointer("/data/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                plain_body.push_str(t);
                xml_body.push_str(&xml_escape(t));
            }
            "at" => {
                let data = seg.get("data").cloned().unwrap_or(Value::Null);
                let s = if data.get("type").and_then(Value::as_str) == Some("all") {
                    "@全体成员 ".to_string()
                } else {
                    let label = data
                        .get("name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .or_else(|| data.get("id").and_then(Value::as_str))
                        .unwrap_or("某人");
                    format!("@{label} ")
                };
                plain_body.push_str(&s);
                xml_body.push_str(&xml_escape(&s));
            }
            "face" | "emoji" => {
                let data = seg.get("data").cloned().unwrap_or(Value::Null);
                let id = seg_field(&data, &["id", "name"]);
                if !id.is_empty() {
                    xml_body.push_str(&format!("<face id=\"{}\"/>", xml_attr(&id)));
                } else {
                    xml_body.push_str("[表情]");
                }
                plain_body.push_str("[表情]");
            }
            "mface" => {
                let data = seg.get("data").cloned().unwrap_or(Value::Null);
                let emoji = seg_field(&data, &["emoji_id", "emoji-id", "emojiId", "id"]);
                let summary = seg_field(&data, &["summary", "face_name", "faceName"]);
                let label = if summary.is_empty() {
                    "[表情]".to_string()
                } else {
                    summary.clone()
                };
                if !emoji.is_empty() {
                    let pkg = seg_field(
                        &data,
                        &[
                            "emoji_package_id",
                            "emoji-package-id",
                            "emojiPackageId",
                            "package_id",
                        ],
                    );
                    let key = seg_field(&data, &["key"]);
                    let mut attrs = format!("emoji_id=\"{}\"", xml_attr(&emoji));
                    if !pkg.is_empty() {
                        attrs.push_str(&format!(" emoji_package_id=\"{}\"", xml_attr(&pkg)));
                    }
                    if !key.is_empty() {
                        attrs.push_str(&format!(" key=\"{}\"", xml_attr(&key)));
                    }
                    if !summary.is_empty() {
                        attrs.push_str(&format!(" summary=\"{}\"", xml_attr(&summary)));
                    }
                    xml_body.push_str(&format!("<mface {attrs}/>"));
                } else {
                    xml_body.push_str(&xml_escape(&label));
                }
                plain_body.push_str(&label);
            }
            "reply" | "quote" => {}
            "forward" => {
                if !has_fwd_view {
                    plain_body.push_str("[合并转发（内容没取到）]");
                    xml_body.push_str("[合并转发（内容没取到）]");
                }
            }
            "image" if item.include_media => match ensure_local(ctx, seg, 20_000).await {
                Some(rel) => {
                    if let Some(u) = upload_local_image(ctx, target, &rel, seg).await {
                        xml_body.push_str(&format!("<img src=\"{}\"/>", xml_attr(&u)));
                        plain_body.push_str("[图片]");
                        has_inline_image = true;
                    } else {
                        let ext = seg_ext("image", "", seg);
                        separate.push((
                            "image".into(),
                            rel,
                            format!("image.{ext}"),
                            seg_mime("image", &ext),
                        ));
                    }
                }
                None => {
                    plain_body.push_str("\n[图片（没取到）]");
                    xml_body.push_str("\n[图片（没取到）]");
                }
            },
            "record" | "audio" | "video" | "file" if item.include_media => {
                let mk = media_kind(kind).unwrap_or("file");
                match ensure_local(ctx, seg, 20_000).await {
                    Some(rel) => {
                        let name = safe_display_name(seg, mk, &rel);
                        let ext = seg_ext(mk, "", seg);
                        let mime = seg_mime(mk, &ext);
                        separate.push((mk.to_string(), rel, name, mime));
                    }
                    None => {
                        let note = format!("\n[{}（没取到）]", media_label(mk));
                        plain_body.push_str(&note);
                        xml_body.push_str(&xml_escape(&note));
                    }
                }
            }
            "image" | "record" | "audio" | "video" | "file" => {
                let mk = media_kind(kind).unwrap_or("file");
                let note = format!("[{}]", media_label(mk));
                plain_body.push_str(&note);
                xml_body.push_str(&xml_escape(&note));
            }
            "poke" => {
                plain_body.push_str("[戳一戳]");
                xml_body.push_str("[戳一戳]");
            }
            "dice" => {
                plain_body.push_str("[骰子]");
                xml_body.push_str("[骰子]");
            }
            "rps" => {
                plain_body.push_str("[猜拳]");
                xml_body.push_str("[猜拳]");
            }
            "json" | "lightapp" | "xml" | "ark" => {
                plain_body.push_str("[卡片消息]");
                xml_body.push_str("[卡片消息]");
            }
            other => {
                let s = format!("[{other}]");
                plain_body.push_str(&s);
                xml_body.push_str(&xml_escape(&s));
            }
        }
    }

    if plain_body.trim().is_empty() {
        plain_body = format!(
            "{}\n（无文字内容）",
            headline(kept, &item.operator, item.recalled_at)
        );
    }

    let mut forward_card_xml = None;
    let mut forward_card_only_text = None;
    if let Some(v) = view.filter(|v| !v.nodes.is_empty()) {
        if item.forward_records {
            forward_card_xml = Some(build_forward_card(ctx, target, &v).await);
            forward_card_only_text = Some(forward_text(&v));
        } else {
            let t = format!("\n{}", forward_text(&v));
            plain_body.push_str(&t);
            xml_body.push_str(&xml_escape(&t));
        }
    }

    PreparedBody {
        plain: plain_body.trim().to_string(),
        xml: xml_body.trim().to_string(),
        has_inline_image,
        separate,
        forward_card_xml,
        forward_card_only_text,
    }
}

fn target_message_params(target: &Target, content: &str, op_id: &str) -> Value {
    let mut m = Map::new();
    for (k, v) in target.params() {
        m.insert(k, v);
    }
    m.insert("content".into(), json!(content));
    m.insert("text".into(), json!(""));
    m.insert("op_id".into(), json!(op_id));
    m.insert("strict_http_failure".into(), json!(true));
    Value::Object(m)
}

async fn send_xml(
    ctx: &PluginContext,
    target: &Target,
    xml: &str,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    ctx.call_timeout(
        "send_message",
        target_message_params(target, xml, op_id),
        45_000,
    )
    .await
}

async fn send_file_item(
    ctx: &PluginContext,
    target: &Target,
    kind: &str,
    rel: &str,
    name: &str,
    mime: &str,
    op_id: &str,
) -> Result<Value, acumen_proto::ProtoError> {
    let mut m = Map::new();
    for (k, v) in target.params() {
        m.insert(k, v);
    }
    m.insert("path".into(), json!(rel));
    m.insert("name".into(), json!(name));
    m.insert("mime".into(), json!(mime));
    m.insert("op_id".into(), json!(op_id));
    m.insert("strict_http_failure".into(), json!(true));
    match kind {
        "image" => {
            m.insert("image".into(), json!(true));
        }
        "video" => {
            m.insert("video".into(), json!(true));
        }
        "record" => {
            m.insert("audio".into(), json!(true));
        }
        _ => {}
    }
    ctx.call_timeout("send_file", Value::Object(m), 60_000)
        .await
}

fn fnv_hex(input: &str) -> String {
    let mut h: u64 = 1469598103934665603;
    for b in input.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    format!("{h:016x}")
}

pub async fn deliver_batch(ctx: &PluginContext, target: &Target, batch: &[PendingItem]) {
    if batch.is_empty() {
        return;
    }
    let count = batch.len() as u64;
    let first_place = batch[0]
        .entry
        .kept
        .group
        .clone()
        .unwrap_or_else(|| "私聊".into());
    let last_line = batch
        .last()
        .map(|it| {
            headline(&it.entry.kept, &it.operator, it.recalled_at)
                .lines()
                .nth(1)
                .unwrap_or("")
                .to_string()
        })
        .unwrap_or_default();
    let started = Instant::now();

    let result: Result<bool, String> = if batch.len() == 1 {
        deliver_one(ctx, target, &batch[0], &first_place).await
    } else {
        deliver_many(ctx, target, batch).await
    };

    match result {
        Ok(degraded) => {
            {
                let mut t = crate::store::tally();
                t.forwarded += count;
                t.batches += 1;
                t.last_at = crate::now_secs();
                t.last_headline = last_line;
                if degraded {
                    t.last_error = format!(
                        "{} 部分媒体已降级（{} 个去处之一，耗时 {}ms）",
                        crate::now_secs(),
                        first_place,
                        started.elapsed().as_millis()
                    );
                }
            }
            crate::append_recent(
                ctx,
                batch
                    .iter()
                    .map(|it| {
                        json!({
                            "timestamp": crate::now_secs(),
                            "message_id": it.entry.kept.message_id,
                            "sender": it.entry.kept.user_id,
                            "name": it.entry.kept.name,
                            "group_id": it.entry.kept.group,
                            "group_name": it.entry.kept.group_name,
                            "headline": headline(&it.entry.kept, &it.operator, it.recalled_at),
                            "text": it.entry.kept.text,
                            "to": target.key(),
                            "ok": true,
                            "degraded": degraded,
                        })
                    })
                    .collect::<Vec<_>>(),
            )
            .await;
        }
        Err(err) => {
            {
                let mut t = crate::store::tally();
                t.batches += 1;
                t.last_error = err.clone();
                t.last_at = crate::now_secs();
            }
            ctx.log(
                "warn",
                &format!("anti_recall deliver to {} failed: {err}", target.masked()),
            );
            crate::append_recent(
                ctx,
                batch
                    .iter()
                    .take(5)
                    .map(|it| {
                        json!({
                            "timestamp": crate::now_secs(),
                            "message_id": it.entry.kept.message_id,
                            "sender": it.entry.kept.user_id,
                            "name": it.entry.kept.name,
                            "group_id": it.entry.kept.group,
                            "headline": headline(&it.entry.kept, &it.operator, it.recalled_at),
                            "text": it.entry.kept.text,
                            "to": target.key(),
                            "ok": false,
                            "error": err,
                        })
                    })
                    .collect::<Vec<_>>(),
            )
            .await;
        }
    }
}

async fn deliver_one(
    ctx: &PluginContext,
    target: &Target,
    item: &PendingItem,
    _place: &str,
) -> Result<bool, String> {
    let seed = format!(
        "{}|{}|{}",
        target.key(),
        item.entry.kept.message_id,
        item.recalled_at
    );
    let base_op = format!("ar:{}", fnv_hex(&seed));
    let prepared = prepare(ctx, target, item).await;
    let mut degraded = false;

    // 1) 正文（有内联图走 XML，纯文本走纯文本）
    let body_res = if prepared.has_inline_image {
        send_xml(ctx, target, &prepared.xml, &format!("{base_op}:body")).await
    } else {
        ctx.send_to_explicit(target, &prepared.plain, None, &format!("{base_op}:body"))
            .await
    };
    if let Err(e) = body_res {
        if is_uncertain(&e) {
            // 结果不明（含 RPC 超时/管道断流）：宿主发送任务仍可能完成，绝不盲目补发整条。
            return Err(format!("正文发送结果不明（不重发避免重复）：{}", e.message));
        }
        // 富媒体正文被拒：退一步发纯文本兜底（含合并转发文字记录）
        let fallback = format!("{}\n（富媒体原样转存未成功，已改发文字）", prepared.plain);
        ctx.send_to_explicit(
            target,
            &fallback.chars().take(3800).collect::<String>(),
            None,
            &format!("{base_op}:plain_fallback"),
        )
        .await
        .map_err(|e2| {
            format!(
                "原样转存失败({})；纯文本兜底也失败({})",
                e.message, e2.message
            )
        })?;
        return Ok(true);
    }

    // 2) 合并转发还原卡（如果被撤回的原消息本身是合并转发且开启 forward_records）
    if let Some(card_xml) = &prepared.forward_card_xml {
        if let Err(e) = send_xml(ctx, target, card_xml, &format!("{base_op}:fwd")).await {
            if !is_uncertain(&e) {
                if let Some(text_fallback) = &prepared.forward_card_only_text {
                    if let Err(e2) = ctx
                        .send_to_explicit(
                            target,
                            &text_fallback.chars().take(3800).collect::<String>(),
                            None,
                            &format!("{base_op}:fwd_text"),
                        )
                        .await
                    {
                        ctx.log(
                            "warn",
                            &format!("forward transcript fallback failed: {}", e2.message),
                        );
                    }
                }
                degraded = true;
            } else {
                ctx.log(
                    "warn",
                    &format!(
                        "forward card send outcome unknown, skip resend: {}",
                        e.message
                    ),
                );
            }
        }
    }

    // 3) 语音、视频、文件单独发
    for (idx, (kind, rel, name, mime)) in prepared.separate.iter().enumerate() {
        if let Err(e) = send_file_item(
            ctx,
            target,
            kind,
            rel,
            name,
            mime,
            &format!("{base_op}:m{idx}"),
        )
        .await
        {
            ctx.log(
                "warn",
                &format!("separate media {} send failed: {}", kind, e.message),
            );
            degraded = true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Ok(degraded)
}

async fn deliver_many(
    ctx: &PluginContext,
    target: &Target,
    batch: &[PendingItem],
) -> Result<bool, String> {
    let mut xml = String::from("<message forward=\"true\">");
    xml.push_str(&format!(
        "<message><author id=\"0\" name=\"防撤回\"/>{}</message>",
        xml_escape(&format!("一口气撤回了 {} 条消息", batch.len()))
    ));
    let mut plain_lines = Vec::new();
    for item in batch {
        let kept = &item.entry.kept;
        let mut node_plain = headline(kept, &item.operator, item.recalled_at);
        let sum = plain_summary(&kept.segments, &kept.text, true);
        if !sum.trim().is_empty() {
            node_plain.push('\n');
            node_plain.push_str(&sum);
        }
        if let Some(q) = entry_quote_get(&item.entry) {
            if let Some(line) = quote_line(Some(&q), true) {
                node_plain.push('\n');
                node_plain.push_str(&line);
            }
        }
        // 批内合并不嵌套合并转发：直接附文字版聊天记录
        if let Some(v) = item
            .entry
            .forward
            .get()
            .and_then(|v| v.as_ref())
            .filter(|v| !v.nodes.is_empty())
        {
            node_plain.push('\n');
            node_plain.push_str(&forward_text(v));
        }
        let author_name = if kept.name.is_empty() {
            &kept.user_id
        } else {
            &kept.name
        };
        xml.push_str(&format!(
            "<message><author id=\"{}\" name=\"{}\"/>{}</message>",
            xml_attr(if kept.user_id.is_empty() {
                "0"
            } else {
                &kept.user_id
            }),
            xml_attr(author_name),
            xml_escape(&node_plain)
        ));
        plain_lines.push(node_plain);
    }
    xml.push_str("</message>");
    let op = format!(
        "ar:batch:{}",
        fnv_hex(&format!("{}|{}", target.key(), crate::now_ms_nanos()))
    );
    match send_xml(ctx, target, &xml, &format!("{op}:card")).await {
        Ok(_) => Ok(false),
        Err(e) if is_uncertain(&e) => Err(format!("批量合并转发结果不明（不补发）：{}", e.message)),
        Err(_) => {
            let joined = plain_lines.join("\n\n");
            let chunks = chunk_text(&joined, 3400);
            for (i, ch) in chunks.iter().enumerate() {
                ctx.send_to_explicit(target, ch, None, &format!("{op}:t{i}"))
                    .await
                    .map_err(|e2| format!("批量合并转发与文字分片都失败：{}", e2.message))?;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            Ok(true)
        }
    }
}

fn entry_quote_get(entry: &CacheEntry) -> Option<QuoteData> {
    entry.quote.get().cloned().flatten()
}

fn chunk_text(text: &str, max_chars: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for para in text.split("\n\n") {
        if cur.chars().count() + para.chars().count() + 2 > max_chars && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if para.chars().count() > max_chars {
            let chars: Vec<char> = para.chars().collect();
            for c in chars.chunks(max_chars) {
                out.push(c.iter().collect());
            }
        } else {
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(para);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    if out.is_empty() {
        out.push(text.chars().take(max_chars).collect());
    }
    out
}
