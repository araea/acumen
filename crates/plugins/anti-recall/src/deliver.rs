use crate::media::{
    ensure_local, media_kind, media_label, safe_display_name, upload_url_for_local,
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

#[derive(Clone, Debug)]
struct MediaPart {
    kind: String,
    rel: String,
    name: String,
    mime: String,
}

#[derive(Clone, Copy)]
struct RenderOpts {
    include_media: bool,
    /// When an attachment has to travel as its own message (or its inline upload failed),
    /// keep a readable placeholder in the surrounding text/card.
    placeholder_for_separate: bool,
    forward_available: bool,
    nested_forward: bool,
}

struct RenderedContent {
    plain: String,
    xml: String,
    has_rich_xml: bool,
    inline_media: Vec<MediaPart>,
    separate: Vec<MediaPart>,
    degraded: bool,
}

async fn render_segments(
    ctx: &PluginContext,
    target: &Target,
    segments: &[Value],
    fallback_text: &str,
    opts: RenderOpts,
) -> RenderedContent {
    let mut plain = String::new();
    let mut xml = String::new();
    let mut has_rich_xml = false;
    let mut inline_media = Vec::new();
    let mut separate = Vec::new();
    let mut degraded = false;

    let push_text = |plain: &mut String, xml: &mut String, text: &str| {
        plain.push_str(text);
        xml.push_str(&xml_escape(text));
    };

    for seg in segments {
        let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
        match kind {
            "text" => {
                let t = seg
                    .pointer("/data/text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                push_text(&mut plain, &mut xml, t);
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
                push_text(&mut plain, &mut xml, &s);
            }
            "face" | "emoji" => {
                let data = seg.get("data").cloned().unwrap_or(Value::Null);
                let id = seg_field(&data, &["id", "name"]);
                if !id.is_empty() {
                    xml.push_str(&format!("<face id=\"{}\"/>", xml_attr(&id)));
                    has_rich_xml = true;
                } else {
                    xml.push_str("[表情]");
                }
                plain.push_str("[表情]");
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
                    xml.push_str(&format!("<mface {attrs}/>"));
                    has_rich_xml = true;
                } else {
                    xml.push_str(&xml_escape(&label));
                }
                plain.push_str(&label);
            }
            "reply" | "quote" => {}
            "forward" | "node" => {
                if opts.nested_forward {
                    push_text(&mut plain, &mut xml, "[合并转发里的转发]");
                } else if !opts.forward_available {
                    push_text(&mut plain, &mut xml, "[合并转发（内容没取到）]");
                }
            }
            "image" if opts.include_media => match ensure_local(ctx, seg, 20_000).await {
                Some(local) => {
                    let part = MediaPart {
                        kind: "image".into(),
                        name: safe_display_name(seg, "image", &local.rel),
                        rel: local.rel.clone(),
                        mime: local.mime.clone(),
                    };
                    if let Some(u) = upload_local_image(ctx, target, &local, seg).await {
                        let data = seg.get("data").cloned().unwrap_or(Value::Null);
                        let sub_type = seg_field(&data, &["sub_type", "subType"]);
                        let summary = seg_field(&data, &["summary"]);
                        let mut attrs = format!("src=\"{}\"", xml_attr(&u));
                        if !seg_field(&data, &["name"]).is_empty() {
                            attrs.push_str(&format!(" name=\"{}\"", xml_attr(&part.name)));
                        }
                        if !sub_type.is_empty() && sub_type != "0" {
                            attrs.push_str(&format!(" sub-type=\"{}\"", xml_attr(&sub_type)));
                        }
                        if !summary.is_empty() {
                            attrs.push_str(&format!(" summary=\"{}\"", xml_attr(&summary)));
                        }
                        xml.push_str(&format!("<img {attrs}/>"));
                        plain.push_str("[图片]");
                        has_rich_xml = true;
                        inline_media.push(part);
                    } else {
                        // Local copy exists; send it as its own image message instead of losing it.
                        separate.push(part);
                        if opts.placeholder_for_separate {
                            push_text(&mut plain, &mut xml, "[图片]");
                        }
                    }
                }
                None => {
                    push_text(&mut plain, &mut xml, "[图片（没取到）]");
                    degraded = true;
                }
            },
            "record" | "audio" | "video" | "file" if opts.include_media => {
                let mk = media_kind(kind).unwrap_or("file");
                match ensure_local(ctx, seg, 20_000).await {
                    Some(local) => {
                        let part = MediaPart {
                            kind: mk.to_string(),
                            name: safe_display_name(seg, mk, &local.rel),
                            rel: local.rel,
                            mime: local.mime,
                        };
                        separate.push(part);
                        if opts.placeholder_for_separate {
                            let label = if mk == "file" {
                                let name = seg
                                    .pointer("/data/name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                if name.is_empty() {
                                    "[文件]".to_string()
                                } else {
                                    format!("[文件：{name}]")
                                }
                            } else {
                                format!("[{}]", media_label(mk))
                            };
                            push_text(&mut plain, &mut xml, &label);
                        }
                    }
                    None => {
                        let note = format!("[{}（没取到）]", media_label(mk));
                        push_text(&mut plain, &mut xml, &note);
                        degraded = true;
                    }
                }
            }
            "image" | "record" | "audio" | "video" | "file" => {
                let mk = media_kind(kind).unwrap_or("file");
                let note = if mk == "file" {
                    let name = seg
                        .pointer("/data/name")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if name.is_empty() {
                        "[文件]".to_string()
                    } else {
                        format!("[文件：{name}]")
                    }
                } else {
                    format!("[{}]", media_label(mk))
                };
                push_text(&mut plain, &mut xml, &note);
            }
            "poke" => push_text(&mut plain, &mut xml, "[戳一戳]"),
            "dice" => push_text(&mut plain, &mut xml, "[骰子]"),
            "rps" => push_text(&mut plain, &mut xml, "[猜拳]"),
            "json" | "lightapp" | "xml" | "ark" => {
                push_text(&mut plain, &mut xml, "[卡片消息]");
            }
            other => {
                let data = seg.get("data").cloned().unwrap_or(Value::Null);
                let t = data.get("text").and_then(Value::as_str).unwrap_or("");
                let note = if t.is_empty() {
                    format!("[{other}]")
                } else {
                    t.to_string()
                };
                push_text(&mut plain, &mut xml, &note);
            }
        }
    }
    if plain.trim().is_empty() && !fallback_text.trim().is_empty() {
        plain = fallback_text.to_string();
        xml = xml_escape(fallback_text);
        has_rich_xml = false;
    }
    RenderedContent {
        plain,
        xml,
        has_rich_xml,
        inline_media,
        separate,
        degraded,
    }
}

struct PreparedBody {
    plain: String,
    xml: String,
    use_xml: bool,
    inline_media: Vec<MediaPart>,
    separate: Vec<MediaPart>,
    degraded: bool,
    forward_card_xml: Option<String>,
    forward_card_only_text: Option<String>,
}

async fn prepare_head_and_view(
    ctx: &PluginContext,
    item: &PendingItem,
) -> (String, Option<ForwardData>) {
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
    (head, view)
}

async fn prepare(ctx: &PluginContext, target: &Target, item: &PendingItem) -> PreparedBody {
    let entry = &item.entry;
    let kept = &entry.kept;
    let (head, view) = prepare_head_and_view(ctx, item).await;
    let has_fwd_view = view.as_ref().is_some_and(|v| !v.nodes.is_empty());

    let rendered = render_segments(
        ctx,
        target,
        &kept.segments,
        &kept.text,
        RenderOpts {
            include_media: item.include_media,
            placeholder_for_separate: false,
            forward_available: has_fwd_view,
            nested_forward: false,
        },
    )
    .await;
    let mut plain_body = head.clone();
    if !rendered.plain.is_empty() {
        plain_body.push('\n');
        plain_body.push_str(&rendered.plain);
    }
    let mut xml_body = xml_escape(&head);
    if !rendered.xml.is_empty() {
        xml_body.push('\n');
        xml_body.push_str(&rendered.xml);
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
        use_xml: rendered.has_rich_xml,
        inline_media: rendered.inline_media,
        separate: rendered.separate,
        degraded: rendered.degraded,
        forward_card_xml,
        forward_card_only_text,
    }
}

async fn upload_local_image(
    ctx: &PluginContext,
    target: &Target,
    local: &crate::media::LocalMedia,
    _seg: &Value,
) -> Option<String> {
    upload_url_for_local(ctx, target, &local.rel, &local.mime).await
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

async fn build_forward_card(ctx: &PluginContext, target: &Target, view: &ForwardData) -> String {
    let mut out = String::from("<message forward=\"true\">");
    let total = view.nodes.len();
    let take = total.min(FORWARD_CARD_NODES);
    for node in view.nodes.iter().take(take) {
        let rendered = render_segments(
            ctx,
            target,
            &node.segments,
            &node.text,
            RenderOpts {
                include_media: true,
                placeholder_for_separate: true,
                forward_available: true,
                nested_forward: true,
            },
        )
        .await;
        let mut body = rendered.xml;
        if body.trim().is_empty() {
            body = xml_escape(if node.text.is_empty() {
                "[空消息]"
            } else {
                &node.text
            });
        }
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
                t.last_headline = last_line.clone();
                if degraded {
                    t.last_error = format!(
                        "{} 部分媒体已降级（{}，耗时 {}ms）",
                        last_line,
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
    let mut degraded = prepared.degraded;

    // 1) 正文（有图片/face/mface 等富元素走 XML，纯文本走纯文本）
    let body_res = if prepared.use_xml {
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
        // 富媒体正文被拒（例如元素/图片超出适配器单条上限）：退成文字说明 + 逐条发送真实媒体，
        // 而不是只留一排 [图片] 占位。结果明确失败，未发出任何正文，可安全分条补发。
        let fallback = format!(
            "{}\n（富媒体原样转存未成功，已改为文字与单独媒体）",
            prepared.plain
        );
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
        let mut all_media = prepared.inline_media.clone();
        all_media.extend(prepared.separate.clone());
        for (idx, m) in all_media.iter().enumerate() {
            if let Err(e) = send_file_item(
                ctx,
                target,
                &m.kind,
                &m.rel,
                &m.name,
                &m.mime,
                &format!("{base_op}:fm{idx}"),
            )
            .await
            {
                ctx.log(
                    "warn",
                    &format!("fallback media {} send failed: {}", m.kind, e.message),
                );
            }
            tokio::time::sleep(Duration::from_millis(180)).await;
        }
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

    // 3) 语音、视频、文件，以及上传失败的单图单独发
    for (idx, m) in prepared.separate.iter().enumerate() {
        if let Err(e) = send_file_item(
            ctx,
            target,
            &m.kind,
            &m.rel,
            &m.name,
            &m.mime,
            &format!("{base_op}:m{idx}"),
        )
        .await
        {
            ctx.log(
                "warn",
                &format!("separate media {} send failed: {}", m.kind, e.message),
            );
            degraded = true;
        }
        tokio::time::sleep(Duration::from_millis(180)).await;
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
    let mut separate: Vec<(usize, MediaPart)> = Vec::new();
    let mut degraded = false;
    for (item_idx, item) in batch.iter().enumerate() {
        let kept = &item.entry.kept;
        let (head, view) = prepare_head_and_view(ctx, item).await;
        let has_fwd_view = view.as_ref().is_some_and(|v| !v.nodes.is_empty());
        let rendered = render_segments(
            ctx,
            target,
            &kept.segments,
            &kept.text,
            RenderOpts {
                include_media: item.include_media,
                placeholder_for_separate: true,
                forward_available: has_fwd_view,
                nested_forward: false,
            },
        )
        .await;
        degraded |= rendered.degraded;
        let mut node_plain = head.clone();
        let mut node_xml = xml_escape(&head);
        if !rendered.plain.is_empty() {
            node_plain.push('\n');
            node_plain.push_str(&rendered.plain);
        }
        if !rendered.xml.is_empty() {
            node_xml.push('\n');
            node_xml.push_str(&rendered.xml);
        }
        // 批内合并不嵌套合并转发：直接附文字版聊天记录
        if let Some(v) = view.as_ref().filter(|v| !v.nodes.is_empty()) {
            let transcript = forward_text(v);
            node_plain.push('\n');
            node_plain.push_str(&transcript);
            node_xml.push('\n');
            node_xml.push_str(&xml_escape(&transcript));
        }
        if node_xml.trim().is_empty() {
            node_xml = xml_escape("[空消息]");
        }
        for m in rendered.separate {
            separate.push((item_idx, m));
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
            node_xml
        ));
    }
    xml.push_str("</message>");
    let op = format!(
        "ar:batch:{}",
        fnv_hex(&format!("{}|{}", target.key(), crate::now_ms_nanos()))
    );
    match send_xml(ctx, target, &xml, &format!("{op}:card")).await {
        Ok(_) => {
            for (idx, (_, m)) in separate.iter().enumerate() {
                if let Err(e) = send_file_item(
                    ctx,
                    target,
                    &m.kind,
                    &m.rel,
                    &m.name,
                    &m.mime,
                    &format!("{op}:m{idx}"),
                )
                .await
                {
                    ctx.log(
                        "warn",
                        &format!("batch separate media {} send failed: {}", m.kind, e.message),
                    );
                    degraded = true;
                }
                tokio::time::sleep(Duration::from_millis(180)).await;
            }
            Ok(degraded)
        }
        Err(e) if is_uncertain(&e) => Err(format!("批量合并转发结果不明（不补发）：{}", e.message)),
        Err(e) => {
            ctx.log(
                "warn",
                &format!(
                    "batch forward card failed ({}), retrying per-item rich delivery",
                    e.message
                ),
            );
            let mut any_ok = false;
            let mut last_err = String::new();
            for item in batch {
                match deliver_one(ctx, target, item, "").await {
                    Ok(_) => any_ok = true,
                    Err(err) => last_err = err,
                }
            }
            if any_ok {
                Ok(true)
            } else {
                Err(format!(
                    "批量合并转发失败({})；逐条转存也失败({})",
                    e.message, last_err
                ))
            }
        }
    }
}
