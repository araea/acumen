use acumen_proto::ProtoError;
use acumen_sdk::{EventEnvelope, PluginContext, Target};
use chrono::Timelike;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::aihot::{self, BoardTable, HotTopicView, Item, Report, ResetEventView};
use crate::cfg::{self, card_max_items, card_scale, cfg_bool, cfg_u64, summary_max_chars};

const DESIGN_CSS: &str = concat!(
    include_str!("../res/cards/tokens.css"),
    "\n",
    include_str!("../res/cards/m3e.css"),
    "\n",
    include_str!("../res/cards/news.css")
);

static SEQ: AtomicU64 = AtomicU64::new(1);

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn theme_class(cfg: &Value) -> &'static str {
    let mode = cfg
        .get("card_theme")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    match mode {
        "light" => "",
        "dark" => "dark",
        _ => {
            let h = cfg::beijing_now().hour();
            if (7..=18).contains(&h) { "" } else { "dark" }
        }
    }
}

fn stamp() -> String {
    cfg::beijing_now().format("%Y-%m-%d %H:%M").to_string()
}

fn accent_seed(kind: &str) -> (&'static str, &'static str, &'static str) {
    match kind {
        "hot" => ("热点榜", "AI HOTLIST", "seed-hot"),
        "daily" | "weekly" | "monthly" => ("AI 报告", "AI REPORT", "seed-daily"),
        "models" => ("模型榜", "AI MODELS", "seed-models"),
        "prices" => ("价格榜", "PRICE BOARD", "seed-price"),
        "reset" => ("额度重置", "RATE LIMITS", "seed-reset"),
        _ => ("AI 资讯", "AI NEWS", "seed-brief"),
    }
}

fn clip_text(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() <= max_chars {
        return cleaned;
    }
    let min = max_chars * 6 / 10;
    for i in (min..max_chars).rev() {
        if matches!(chars[i], '。' | '！' | '？' | '.' | '!' | '?') {
            return chars[..=i].iter().collect();
        }
    }
    let upper = ((max_chars as f64 * 1.35) as usize).min(chars.len().saturating_sub(1));
    for i in max_chars..upper {
        if matches!(chars[i], '。' | '！' | '？') {
            return chars[..=i].iter().collect();
        }
    }
    for i in (min..max_chars).rev() {
        if matches!(chars[i], '，' | ',' | '；' | ';') {
            let mut s: String = chars[..i].iter().collect();
            s.push('…');
            return s;
        }
    }
    let mut s: String = chars[..max_chars].iter().collect();
    s.push('…');
    s
}

fn fmt_time(ts: i64) -> Option<String> {
    if ts <= 0 {
        return None;
    }
    let dt = chrono::DateTime::from_timestamp(ts, 0)?;
    let local = dt.with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap());
    Some(local.format("%m-%d %H:%M").to_string())
}

fn shell(
    seed: &str,
    theme: &str,
    kicker: &str,
    kicker_en: &str,
    title: &str,
    subtitle: &str,
    badge: &str,
    body: &str,
    foot_note: &str,
    src_label: &str,
) -> String {
    let title_size = if title.chars().count() > 12 {
        "headline-medium"
    } else {
        "display-small"
    };
    let subtitle_html = if subtitle.is_empty() {
        String::new()
    } else {
        format!(
            "<div class=\"subtitle md-subtitle md-type-title-small\">{}</div>",
            esc(subtitle)
        )
    };
    let badge_html = if badge.is_empty() {
        String::new()
    } else {
        format!("<span class=\"page-badge\">{}</span>", esc(badge))
    };
    format!(
        r#"<!DOCTYPE html><html lang="zh-CN"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><style>{css}</style></head>
<body class="scheme-news md-text {seed} {theme}"><div class="shot"><div class="card md-card">
<div class="md-eyebrow"><div class="md-kicker"><span class="md-dot"></span>{label}<span class="md-kicker-en">{label_en}</span></div><div class="ey-right">{badge_html}<span class="md-stamp">{stamp}</span></div></div>
<div class="title md-title md-type-{title_size} md-balance">{title_html}</div>{subtitle_html}
<hr class="rule md-rule">
{body}
<div class="foot md-foot md-foot-row"><div class="src"><span class="mark"></span>{src_label}</div><div>{foot_note}</div></div>
</div></div></body></html>"#,
        css = DESIGN_CSS,
        seed = seed,
        theme = theme,
        label = esc(kicker),
        label_en = esc(kicker_en),
        badge_html = badge_html,
        stamp = stamp(),
        title_html = esc(title),
        title_size = title_size,
        subtitle_html = subtitle_html,
        body = body,
        src_label = esc(src_label),
        foot_note = esc(foot_note),
    )
}

async fn capture_html_page(
    ctx: &PluginContext,
    html: &str,
    rel: &str,
    scale: f64,
) -> Result<(), String> {
    let shot = ctx
        .screenshot_html_full(html, 608, 1, 20_000, scale, "png", 96, rel, 20_000)
        .await
        .map_err(|e| e.to_string())?;
    if shot.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err("screenshot failed".into());
    }
    let raw = shot.get("raw_path").and_then(Value::as_str).unwrap_or("");
    if raw.is_empty() {
        return Err("screenshot returned no path".into());
    }
    let base = ctx.data_dir();
    let bytes = std::fs::read(base.join(raw)).map_err(|e| format!("read screenshot: {e}"))?;
    let _ = std::fs::remove_file(base.join(raw));
    if bytes.len() < 100 {
        return Err("screenshot file empty".into());
    }
    let dest = base.join(rel);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create dir: {e}"))?;
    }
    std::fs::write(&dest, &bytes).map_err(|e| format!("write screenshot: {e}"))?;
    Ok(())
}

fn prune_card_files(ctx: &PluginContext) {
    let dir = ctx.data_dir().join("out/cards");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("png"))
        .map(|e| {
            let mt = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            (mt, e.path())
        })
        .collect();
    if files.len() <= 20 {
        return;
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let remove_n = files.len() - 20;
    for (_, path) in files.into_iter().take(remove_n) {
        let _ = std::fs::remove_file(path);
    }
}

fn item_row(no: usize, item: &Item, cfg: &Value) -> String {
    let include_summary = cfg_bool(cfg, "include_summary", true);
    let show_reason = cfg_bool(cfg, "show_reason", false);
    let sum_max = summary_max_chars(cfg);
    let mut ey = vec![format!("<span class=\"no\">{no:02}</span>")];
    if !item.category.trim().is_empty() {
        ey.push(format!(
            "<span class=\"cat\">{}</span>",
            esc(aihot::category_label(item.category.trim()))
        ));
    }
    if !item.source.trim().is_empty() {
        ey.push(format!("<span>{}</span>", esc(item.source.trim())));
    }
    if let Some(t) = fmt_time(item.published_at) {
        ey.push(format!("<span>{}</span>", esc(&t)));
    }
    if let Some(score) = item.score.filter(|s| *s > 0.0) {
        ey.push(format!("<span class=\"sc\">评分 {score:.0}</span>"));
    }
    let mut html = format!(
        "<div class=\"row\"><div class=\"ey\">{}</div><div class=\"h\">{}</div>",
        ey.concat(),
        esc(item.title.trim())
    );
    if include_summary && !item.summary.trim().is_empty() {
        html.push_str(&format!(
            "<div class=\"sum\">{}</div>",
            esc(&clip_text(item.summary.trim(), sum_max))
        ));
    }
    if show_reason && !item.reason.trim().is_empty() && item.reason.trim() != item.summary.trim() {
        html.push_str(&format!(
            "<div class=\"reason\">推荐理由 · {}</div>",
            esc(&clip_text(item.reason.trim(), sum_max))
        ));
    }
    if item.alt_sources > 0 {
        html.push_str(&format!(
            "<div class=\"also\"><b>另有 {} 家信源报道</b></div>",
            item.alt_sources
        ));
    }
    html.push_str("</div>");
    html
}

#[derive(Debug, Default)]
pub struct DeliveryOutcome {
    pub message_ids: Vec<String>,
    pub pages_sent: usize,
    pub complete: bool,
}

impl DeliveryOutcome {
    pub fn sent(&self) -> bool {
        !self.message_ids.is_empty()
    }
}

pub async fn send_text_target(
    ctx: &PluginContext,
    target: &Target,
    text: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let value = ctx.send_to_explicit(target, text, reply_to, op_id).await?;
    if value.get("status").and_then(Value::as_str) == Some("failed") {
        return Err(ProtoError::new("send_failed", "发送回执标记为失败"));
    }
    Ok(value)
}

pub async fn send_forward_target(
    ctx: &PluginContext,
    target: &Target,
    xml: &str,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<Value, ProtoError> {
    let mut params = Value::Object(target.params());
    if let Some(obj) = params.as_object_mut() {
        obj.insert("content".into(), json!(xml));
        obj.insert("text".into(), json!(""));
        if let Some(r) = reply_to {
            obj.insert("reply_to".into(), json!(r));
        }
        if !op_id.is_empty() {
            obj.insert("op_id".into(), json!(op_id));
        }
    }
    let value = ctx.call_timeout("send_message", params, 25_000).await?;
    if value.get("status").and_then(Value::as_str) == Some("failed") {
        return Err(ProtoError::new("send_failed", "合并转发回执标记为失败"));
    }
    Ok(value)
}

fn receipt_ids(receipt: &Value) -> Vec<String> {
    let mut ids: Vec<String> = receipt
        .get("message_ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if ids.is_empty() {
        if let Some(id) = receipt
            .get("message_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            ids.push(id.to_string());
        }
    }
    ids
}

fn card_item_json(no: usize, title: &str, summary: &str, link: &str, original: &str) -> Value {
    json!({"no": no, "title": title, "summary": summary, "link": link, "original": original})
}

fn item_to_card_json(no: usize, item: &Item, fallback_link: &str) -> Value {
    let link = if item.link.is_empty() {
        fallback_link
    } else {
        item.link.as_str()
    };
    card_item_json(no, &item.title, &item.summary, link, &item.original)
}

struct CardRegistrar {
    cards: BTreeMap<String, Value>,
    batches: BTreeMap<String, Value>,
    all_items: Vec<Value>,
    page: usize,
    target: Target,
    title: String,
    batch_key: String,
    total_pages: usize,
    now: i64,
}

impl CardRegistrar {
    async fn new(
        ctx: &PluginContext,
        target: &Target,
        title: &str,
        batch_key: &str,
        total_pages: usize,
    ) -> Self {
        let mut cards: BTreeMap<String, Value> = ctx
            .kv_get("cards")
            .await
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let mut batches: BTreeMap<String, Value> = ctx
            .kv_get("card_batches")
            .await
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let now = cfg::now_secs();
        cards.retain(|_, v| v.get("at").and_then(Value::as_i64).unwrap_or(0) >= now - 30 * 86400);
        while cards.len() > 300 {
            let oldest = cards
                .iter()
                .min_by_key(|(_, v)| v.get("at").and_then(Value::as_i64).unwrap_or(0))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    cards.remove(&k);
                }
                None => break,
            }
        }
        batches.retain(|_, v| v.get("at").and_then(Value::as_i64).unwrap_or(0) >= now - 7 * 86400);
        while batches.len() > 30 {
            let oldest = batches
                .iter()
                .min_by_key(|(_, v)| v.get("at").and_then(Value::as_i64).unwrap_or(0))
                .map(|(k, _)| k.clone());
            match oldest {
                Some(k) => {
                    batches.remove(&k);
                }
                None => break,
            }
        }
        Self {
            cards,
            batches,
            all_items: Vec::new(),
            page: 0,
            target: target.clone(),
            title: title.to_string(),
            batch_key: batch_key.to_string(),
            total_pages,
            now,
        }
    }

    async fn record(&mut self, ctx: &PluginContext, ids: &[String], items: Vec<Value>) {
        self.page += 1;
        self.all_items.extend(items.iter().cloned());
        for id in ids {
            let ns_key = if self.target.login_id.is_empty() {
                format!("{}:{}:{}", self.target.platform, self.target.channel_id, id)
            } else {
                format!(
                    "{}:{}:{}:{}",
                    self.target.platform, self.target.login_id, self.target.channel_id, id
                )
            };
            self.cards.insert(ns_key, json!({
                "at": self.now, "message_id": id, "channel_id": self.target.channel_id,
                "platform": self.target.platform, "login_id": self.target.login_id,
                "group_id": if self.target.kind == "group" { Some(self.target.channel_id.as_str()) } else { None },
                "title": self.title, "batch": self.batch_key, "page": self.page, "pages": self.total_pages,
                "items": items,
            }));
        }
        self.batches.insert(
            self.batch_key.clone(),
            json!({
                "at": self.now, "title": self.title, "platform": self.target.platform,
                "channel_id": self.target.channel_id, "items": self.all_items,
            }),
        );
        let _ = ctx.kv_set("cards", json!(self.cards)).await;
        let _ = ctx.kv_set("card_batches", json!(self.batches)).await;
    }
}

async fn push_png_page(
    ctx: &PluginContext,
    cfg: &Value,
    html: &str,
    file_prefix: &str,
    send_name: &str,
    target: &Target,
    reply_to: Option<&str>,
    page_op: &str,
) -> Result<Vec<String>, ProtoError> {
    let ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let rel = format!("out/cards/{file_prefix}-{ns}-{seq}.png");
    capture_html_page(ctx, html, &rel, card_scale(cfg))
        .await
        .map_err(|e| ProtoError::new("screenshot_failed", e))?;
    let receipt = ctx
        .send_file_explicit(
            target,
            &rel,
            send_name,
            "image/png",
            true,
            reply_to,
            page_op,
        )
        .await?;
    let ids = receipt_ids(&receipt);
    if ids.is_empty() {
        return Err(ProtoError::new("send_no_id", "图片发送回执没有 message id"));
    }
    Ok(ids)
}

fn batch_key_from_op(op_id: &str) -> String {
    format!("batch-{op_id}")
}

// ===================== items 类卡片（实时/资讯/速递/RSS） =====================

pub async fn send_items_card_pages(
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
) -> Result<DeliveryOutcome, ProtoError> {
    if items.is_empty() {
        return Err(ProtoError::new("bad_params", "no items"));
    }
    let per_page = card_max_items(cfg);
    let total_pages = (items.len() + per_page - 1) / per_page;
    let theme = theme_class(cfg);
    let (_, _, seed) = accent_seed("brief");
    let mut outcome = DeliveryOutcome {
        message_ids: Vec::new(),
        pages_sent: 0,
        complete: true,
    };
    let mut reg =
        CardRegistrar::new(ctx, target, title, &batch_key_from_op(op_id), total_pages).await;
    for (p, chunk) in items.chunks(per_page).enumerate() {
        let body: String = chunk
            .iter()
            .enumerate()
            .map(|(i, it)| item_row(p * per_page + i + 1, it, cfg))
            .collect();
        let subtitle = format!("共 {} 条 · 本页 {} 条", items.len(), chunk.len());
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let foot_note = "回复序号取链接 · 0 取全部链接";
        let html = shell(
            seed, theme, kicker, kicker_en, title, &subtitle, &badge, &body, foot_note, src_label,
        );
        let page_op = format!("{op_id}:p{p}");
        let res = push_png_page(
            ctx,
            cfg,
            &html,
            "card",
            "ai-news.png",
            target,
            if p == 0 { reply_to } else { None },
            &page_op,
        )
        .await;
        match res {
            Ok(ids) => {
                outcome.message_ids.extend(ids.iter().cloned());
                outcome.pages_sent += 1;
                let start_no = p * per_page + 1;
                let items_json: Vec<Value> = chunk
                    .iter()
                    .enumerate()
                    .map(|(i, it)| item_to_card_json(start_no + i, it, ""))
                    .collect();
                reg.record(ctx, &ids, items_json).await;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!("news card page {} failed: {}", p + 1, e.code),
                );
                outcome.complete = false;
                break;
            }
        }
    }
    prune_card_files(ctx);
    if outcome.message_ids.is_empty() {
        return Err(ProtoError::new("card_failed", "all card pages failed"));
    }
    Ok(outcome)
}

// ===================== 报告卡片 =====================

pub async fn send_report_cards(
    ctx: &PluginContext,
    cfg: &Value,
    report: &Report,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let budget = if report.kind == "daily" {
        cfg_u64(cfg, "daily_max_blocks", 12).clamp(1, 60) as usize
    } else {
        cfg_u64(cfg, "period_max_items", 18).clamp(1, 80) as usize
    };
    let (groups, total_all) = aihot::report_selection(report, budget);
    struct Entry {
        sec_idx: usize,
        label: String,
        summary: String,
        no: usize,
        item: Item,
        is_flash: bool,
        first_of_sec: bool,
    }
    let mut flat: Vec<Entry> = Vec::new();
    for (si, (label, summary, rows)) in groups.into_iter().enumerate() {
        for (ri, (no, item, is_flash)) in rows.into_iter().enumerate() {
            flat.push(Entry {
                sec_idx: si,
                label: label.clone(),
                summary: summary.clone(),
                no,
                item,
                is_flash,
                first_of_sec: ri == 0,
            });
        }
    }
    if flat.is_empty() {
        return Err(ProtoError::new("bad_params", "empty report"));
    }
    let per_page = card_max_items(cfg);
    let total_pages = (flat.len() + per_page - 1) / per_page;
    let kicker = match report.kind.as_str() {
        "weekly" => "AI 周报",
        "monthly" => "AI 月报",
        _ => "AI 日报",
    };
    let kicker_en = report.kicker_en.as_str();
    let card_title = if !report.headline.trim().is_empty() {
        clip_text(&report.headline, 44)
    } else {
        format!("{kicker} {}", report.subtitle)
    };
    let mut subtitle = report.subtitle.clone();
    if flat.len() < total_all {
        subtitle.push_str(&format!(" · 精选 {} / 全期 {} 条", flat.len(), total_all));
    } else {
        subtitle.push_str(&format!(" · 共 {} 条", flat.len()));
    }

    let theme = theme_class(cfg);
    let mut outcome = DeliveryOutcome {
        message_ids: Vec::new(),
        pages_sent: 0,
        complete: true,
    };
    let mut reg =
        CardRegistrar::new(ctx, target, kicker, &batch_key_from_op(op_id), total_pages).await;
    let per_page_iter: Vec<(usize, &[Entry])> = flat.chunks(per_page).enumerate().collect();
    for (p, chunk) in per_page_iter {
        let mut body = String::new();
        if p == 0 && !report.lead.trim().is_empty() {
            body.push_str(&format!(
                "<div class=\"lead\"><p class=\"para\">{}</p></div>",
                esc(&clip_text(&report.lead, 360))
            ));
        }
        let mut cur_sec: Option<usize> = None;
        let mut page_items_json = Vec::new();
        for (ci, e) in chunk.iter().enumerate() {
            let _ = ci;
            if cur_sec != Some(e.sec_idx) {
                if cur_sec.is_some() {
                    body.push_str("</div>");
                }
                let sec_title = if e.first_of_sec {
                    e.label.clone()
                } else {
                    format!("{}（续）", e.label)
                };
                body.push_str(&format!("<div class=\"sec-group\"><div class=\"sec-h\"><span class=\"bar\"></span>{}</div>", esc(&sec_title)));
                if e.first_of_sec && !e.summary.trim().is_empty() {
                    body.push_str(&format!(
                        "<div class=\"sec-sub\">{}</div>",
                        esc(&clip_text(&e.summary, 120))
                    ));
                }
                cur_sec = Some(e.sec_idx);
            }
            if e.is_flash {
                body.push_str(&format!(
                    "<div class=\"li\"><span class=\"n\">{}</span><div class=\"lt\">{}</div></div>",
                    e.no,
                    esc(&e.item.title)
                ));
            } else {
                body.push_str(&item_row(e.no, &e.item, cfg));
            }
            page_items_json.push(item_to_card_json(e.no, &e.item, &report.link));
        }
        if cur_sec.is_some() {
            body.push_str("</div>");
        }
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let foot_note = if flat.len() > chunk.len() || total_pages > 1 {
            "回复序号取链接 · 0 取整组链接"
        } else {
            "回复序号取链接 · 0 取全部链接"
        };
        let html = shell(
            "seed-daily",
            theme,
            kicker,
            kicker_en,
            &card_title,
            &subtitle,
            &badge,
            &body,
            foot_note,
            "AIHOT · aihot.news",
        );
        let page_op = format!("{op_id}:p{p}");
        match push_png_page(
            ctx,
            cfg,
            &html,
            "doc",
            "ai-news-doc.png",
            target,
            if p == 0 { reply_to } else { None },
            &page_op,
        )
        .await
        {
            Ok(ids) => {
                outcome.message_ids.extend(ids.iter().cloned());
                outcome.pages_sent += 1;
                reg.record(ctx, &ids, page_items_json).await;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!("report card page {} failed: {}", p + 1, e.code),
                );
                outcome.complete = false;
                break;
            }
        }
    }
    prune_card_files(ctx);
    if outcome.message_ids.is_empty() {
        return Err(ProtoError::new("card_failed", "report card failed"));
    }
    Ok(outcome)
}

// ===================== 热点榜与热点详情 =====================

pub async fn send_hot_cards(
    ctx: &PluginContext,
    cfg: &Value,
    topics: &[HotTopicView],
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let shown: Vec<&HotTopicView> = topics.iter().take(20).collect();
    if shown.is_empty() {
        return Err(ProtoError::new("bad_params", "empty hot topics"));
    }
    let per_page = card_max_items(cfg);
    let total_pages = (shown.len() + per_page - 1) / per_page;
    let theme = theme_class(cfg);
    let sum_max = summary_max_chars(cfg);
    let mut outcome = DeliveryOutcome {
        message_ids: Vec::new(),
        pages_sent: 0,
        complete: true,
    };
    let mut reg = CardRegistrar::new(
        ctx,
        target,
        "AIHOT 热点榜",
        &batch_key_from_op(op_id),
        total_pages,
    )
    .await;
    for (p, chunk) in shown.chunks(per_page).enumerate() {
        let mut body = String::new();
        let mut items_json = Vec::new();
        for (i, t) in chunk.iter().enumerate() {
            let no = p * per_page + i + 1;
            let top_cls = if t.rank <= 3 { "no top" } else { "no" };
            let mut html = format!(
                "<div class=\"row\"><div class=\"ey\"><span class=\"{top_cls}\">{}</span>",
                t.rank
            );
            if let Some(ts) = fmt_time(t.latest_at) {
                html.push_str(&format!("<span>更新 {ts}</span>"));
            }
            html.push_str(&format!("</div><div class=\"h\">{}</div>", esc(&t.title)));
            if !t.summary.trim().is_empty() {
                html.push_str(&format!(
                    "<div class=\"sum\">{}</div>",
                    esc(&clip_text(&t.summary, sum_max))
                ));
            }
            let mut heat_parts: Vec<String> = Vec::new();
            if t.source_count > 0 {
                heat_parts.push(format!("{} 家信源", t.source_count));
            }
            if t.participant_count > 0 {
                heat_parts.push(format!("{} 人讨论", t.participant_count));
            }
            if t.signal_count > 0 && t.participant_count == 0 {
                heat_parts.push(format!("{} 条信号", t.signal_count));
            }
            if !heat_parts.is_empty() {
                html.push_str(&format!(
                    "<div class=\"heat\"><span class=\"heat-tag\">热度</span>{}</div>",
                    esc(&heat_parts.join(" · "))
                ));
            }
            if !t.source_names.is_empty() {
                html.push_str(&format!(
                    "<div class=\"srcs\">来源：{}</div>",
                    esc(&t.source_names.join(" · "))
                ));
            }
            html.push_str("</div>");
            body.push_str(&html);
            let summary = if !t.summary.is_empty() {
                t.summary.clone()
            } else {
                heat_parts.join(" · ")
            };
            items_json.push(card_item_json(no, &t.title, &summary, &t.link, &t.original));
        }
        let title = format!("AIHOT 热点榜 Top {}", shown.len());
        let subtitle = if total_pages > 1 {
            format!(
                "当前热议事件 · 第 {}–{} 名",
                chunk[0].rank,
                chunk[chunk.len() - 1].rank
            )
        } else {
            format!("共 {} 条热点事件", shown.len())
        };
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let html = shell(
            "seed-hot",
            theme,
            "热点榜",
            "AI HOTLIST",
            &title,
            &subtitle,
            &badge,
            &body,
            "回复名次取链接 · 0 取全部链接",
            "AIHOT · 热点榜",
        );
        let page_op = format!("{op_id}:p{p}");
        match push_png_page(
            ctx,
            cfg,
            &html,
            "card",
            "ai-news.png",
            target,
            if p == 0 { reply_to } else { None },
            &page_op,
        )
        .await
        {
            Ok(ids) => {
                outcome.message_ids.extend(ids.iter().cloned());
                outcome.pages_sent += 1;
                reg.record(ctx, &ids, items_json).await;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!("hot card page {} failed: {}", p + 1, e.code),
                );
                outcome.complete = false;
                break;
            }
        }
    }
    prune_card_files(ctx);
    if outcome.message_ids.is_empty() {
        return Err(ProtoError::new("card_failed", "hot card failed"));
    }
    Ok(outcome)
}

pub fn hot_blocks(topics: &[HotTopicView]) -> Vec<String> {
    topics
        .iter()
        .take(20)
        .map(|t| {
            let mut s = format!("#{} {}", t.rank, t.title);
            if t.source_count > 0 || t.participant_count > 0 {
                let mut heat = Vec::new();
                if t.source_count > 0 {
                    heat.push(format!("{} 家信源", t.source_count));
                }
                if t.participant_count > 0 {
                    heat.push(format!("{} 人讨论", t.participant_count));
                }
                s.push_str(&format!("\n{}", heat.join(" · ")));
            }
            if !t.summary.is_empty() {
                s.push_str(&format!("\n{}", clip_text(&t.summary, 140)));
            }
            if !t.link.is_empty() {
                s.push_str(&format!("\n{}", t.link));
            }
            s
        })
        .collect()
}

pub async fn send_story_card(
    ctx: &PluginContext,
    cfg: &Value,
    rank: u64,
    topic: &HotTopicView,
    story_value: Option<&Value>,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    let story = story_value.map(|v| v.get("story").unwrap_or(v));
    let title = story
        .map(|s| aihot::pick_str(s, &["title"]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| topic.title.clone());
    let digest = story
        .map(|s| aihot::pick_str(s, &["digest"]))
        .unwrap_or_default();
    let latest = story
        .map(|s| aihot::pick_str(s, &["latest"]))
        .unwrap_or_default();
    let source_count = story
        .and_then(|s| s.get("sourceCount"))
        .and_then(Value::as_u64)
        .unwrap_or(topic.source_count);
    let report_count = story
        .and_then(|s| s.get("reportCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let link = story
        .map(|s| aihot::pick_str(s.get("links").unwrap_or(&Value::Null), &["aihot"]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| topic.link.clone());
    let original = story
        .map(|s| aihot::pick_str(s.get("links").unwrap_or(&Value::Null), &["original"]))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| topic.original.clone());

    let mut chips = vec![format!("热点第 {rank} 名")];
    if source_count > 0 {
        chips.push(format!("{source_count} 家信源"));
    }
    if report_count > 0 {
        chips.push(format!("{report_count} 篇报道"));
    }
    if topic.participant_count > 0 {
        chips.push(format!("{} 人讨论", topic.participant_count));
    }
    let chips_html: String = chips
        .iter()
        .map(|c| format!("<span class=\"stat-chip\">{}</span>", esc(c)))
        .collect();
    let mut body = format!("<div class=\"story-stats\">{chips_html}</div>");

    let paras: Vec<&str> = digest
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .take(4)
        .collect();
    if !paras.is_empty() {
        let inner: String = paras
            .iter()
            .map(|p| format!("<p class=\"story-p\">{}</p>", esc(&clip_text(p, 280))))
            .collect();
        body.push_str(&format!("<div class=\"story-body\">{inner}</div>"));
    } else if !topic.summary.is_empty() {
        body.push_str(&format!(
            "<div class=\"story-body\"><p class=\"story-p\">{}</p></div>",
            esc(&clip_text(&topic.summary, 300))
        ));
    }
    if !latest.trim().is_empty() {
        body.push_str(&format!(
            "<div class=\"latest-box\"><div class=\"lb-t\">最新进展</div>{}</div>",
            esc(&clip_text(&latest, 200))
        ));
    }
    if !topic.source_names.is_empty() {
        body.push_str(&format!(
            "<div class=\"srcs\" style=\"margin-top:12px\">主要信源：{}</div>",
            esc(&topic.source_names.join(" · "))
        ));
    }
    let first_summary = paras
        .first()
        .map(|s| clip_text(s, 200))
        .unwrap_or_else(|| clip_text(&latest, 200));
    let subtitle = "AIHOT 热点事件详情".to_string();
    let html = shell(
        "seed-hot",
        theme_class(cfg),
        "热点详情",
        "STORY BRIEF",
        &clip_text(&title, 44),
        &subtitle,
        "",
        &body,
        "回复 1 取事件链接",
        "AIHOT · 热点事件",
    );
    let rel_op = format!("{op_id}:p0");
    let ids = push_png_page(
        ctx,
        cfg,
        &html,
        "doc",
        "ai-news-doc.png",
        target,
        reply_to,
        &rel_op,
    )
    .await?;
    prune_card_files(ctx);
    let mut reg = CardRegistrar::new(ctx, target, &title, &batch_key_from_op(op_id), 1).await;
    reg.record(
        ctx,
        &ids,
        vec![card_item_json(1, &title, &first_summary, &link, &original)],
    )
    .await;
    Ok(DeliveryOutcome {
        message_ids: ids,
        pages_sent: 1,
        complete: true,
    })
}

// ===================== 榜单表格卡 =====================

pub async fn send_board_card(
    ctx: &PluginContext,
    cfg: &Value,
    table: &BoardTable,
    title: &str,
    kicker: &str,
    seed: &str,
    src_label: &str,
    fallback_link: &str,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    if table.rows.is_empty() {
        return Err(ProtoError::new("bad_params", "empty board"));
    }
    let ncols = table.cols.len();
    let (model_w, extra_w): (u32, Vec<u32>) = match ncols {
        0 => (90, vec![]),
        1 => (56, vec![34]),
        2 => (46, vec![22, 22]),
        _ => (38, vec![18, 17, 17]),
    };
    let mut colgroup = format!("<col style=\"width:10%\"><col style=\"width:{model_w}%\">");
    for (i, w) in extra_w.iter().enumerate() {
        if i >= ncols {
            break;
        }
        colgroup.push_str(&format!("<col style=\"width:{w}%\">"));
    }
    let mut thead = String::from("<thead><tr><th class=\"c-rk\">名次</th><th>模型</th>");
    for c in &table.cols {
        let cls = if c.numeric { " class=\"num\"" } else { "" };
        thead.push_str(&format!("<th{cls}>{}</th>", esc(&c.label)));
    }
    thead.push_str("</tr></thead>");

    let mut tbody = String::from("<tbody>");
    let mut items_json = Vec::new();
    for (i, r) in table.rows.iter().enumerate() {
        let no = i + 1;
        let top_cls = if r.rank <= 3 { "rk top" } else { "rk" };
        tbody.push_str(&format!("<tr><td class=\"rk-cell\"><span class=\"{top_cls}\">{}</span></td><td><div class=\"mname\">{}</div>", r.rank, esc(&r.name)));
        if !r.provider.is_empty() {
            tbody.push_str(&format!("<div class=\"msub\">{}</div>", esc(&r.provider)));
        }
        tbody.push_str("</td>");
        let mut summary_parts = Vec::new();
        for (ci, cell) in r.cells.iter().enumerate() {
            let col = table.cols.get(ci);
            let numeric = col.map(|c| c.numeric).unwrap_or(false);
            let kind = col.map(|c| c.kind.as_str()).unwrap_or("");
            let val = if cell.is_empty() {
                "—"
            } else {
                cell.as_str()
            };
            if kind == "score" {
                tbody.push_str(&format!(
                    "<td class=\"num\"><span class=\"sc-val\">{}</span></td>",
                    esc(val)
                ));
            } else if numeric {
                tbody.push_str(&format!("<td class=\"num\">{}</td>", esc(val)));
            } else {
                tbody.push_str(&format!("<td>{}</td>", esc(val)));
            }
            if let Some(c) = col {
                if cell.is_empty() || cell != "—" {
                    summary_parts.push(format!("{} {}", c.label, val));
                }
            }
        }
        tbody.push_str("</tr>");
        let title_ex = if r.provider.is_empty() {
            r.name.clone()
        } else {
            format!("{}（{}）", r.name, r.provider)
        };
        let link = if r.link.is_empty() {
            fallback_link.to_string()
        } else {
            r.link.clone()
        };
        items_json.push(card_item_json(
            no,
            &title_ex,
            &summary_parts.join(" · "),
            &link,
            "",
        ));
    }
    tbody.push_str("</tbody>");
    let table_html = format!(
        "<div class=\"tbl-wrap\"><table class=\"tbl\"><colgroup>{colgroup}</colgroup>{thead}{tbody}</table></div>"
    );
    let note = if table.updated_at.is_empty() {
        "AIHOT 榜单整理".to_string()
    } else {
        format!("榜单更新：{}", table.updated_at)
    };
    let caption = if seed == "seed-price" {
        format!("{note} · 每百万 Token 人民币标价（略去括号内美元原价）")
    } else {
        format!("{note} · AIHOT 综合多家第三方实测评分")
    };
    let body = format!(
        "{table_html}<div class=\"tbl-note\">{}</div>",
        esc(&caption)
    );
    let subtitle = format!("共展示 {} 个模型", table.rows.len());
    let kicker_en = if seed == "seed-models" {
        "AI MODELS"
    } else {
        "PRICE BOARD"
    };
    let html = shell(
        seed,
        theme_class(cfg),
        kicker,
        kicker_en,
        title,
        &subtitle,
        "",
        &body,
        "回复序号取模型链接 · 0 取全部",
        src_label,
    );
    let page_op = format!("{op_id}:p0");
    let ids = push_png_page(
        ctx,
        cfg,
        &html,
        "doc",
        "ai-news-doc.png",
        target,
        reply_to,
        &page_op,
    )
    .await?;
    prune_card_files(ctx);
    let mut reg = CardRegistrar::new(ctx, target, title, &batch_key_from_op(op_id), 1).await;
    reg.record(ctx, &ids, items_json).await;
    Ok(DeliveryOutcome {
        message_ids: ids,
        pages_sent: 1,
        complete: true,
    })
}

// ===================== 额度重置卡片 =====================

pub async fn send_reset_cards(
    ctx: &PluginContext,
    cfg: &Value,
    sections: &[(String, Vec<ResetEventView>, String)],
    title: &str,
    target: &Target,
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<DeliveryOutcome, ProtoError> {
    struct Row {
        sec_idx: usize,
        provider: String,
        first: bool,
        ev: ResetEventView,
        no: usize,
    }
    let mut rows: Vec<Row> = Vec::new();
    let mut no = 0usize;
    for (si, (provider, events, _)) in sections.iter().enumerate() {
        for (ei, ev) in events.iter().enumerate() {
            no += 1;
            rows.push(Row {
                sec_idx: si,
                provider: provider.clone(),
                first: ei == 0,
                ev: ev.clone(),
                no,
            });
        }
    }
    if rows.is_empty() {
        return Err(ProtoError::new("bad_params", "empty resets"));
    }
    let per_page = card_max_items(cfg);
    let total_pages = (rows.len() + per_page - 1) / per_page;
    let sum_max = summary_max_chars(cfg).max(80);
    let mut outcome = DeliveryOutcome {
        message_ids: Vec::new(),
        pages_sent: 0,
        complete: true,
    };
    let mut reg =
        CardRegistrar::new(ctx, target, title, &batch_key_from_op(op_id), total_pages).await;
    for (p, chunk) in rows.chunks(per_page).enumerate() {
        let mut body = String::from("<div class=\"doc\">");
        let mut cur_sec: Option<usize> = None;
        let mut items_json = Vec::new();
        for r in chunk {
            if cur_sec != Some(r.sec_idx) {
                if cur_sec.is_some() {
                    body.push_str("</div>");
                }
                let label = if r.first {
                    r.provider.clone()
                } else {
                    format!("{}（续）", r.provider)
                };
                body.push_str(&format!("<div class=\"sec-group\"><div class=\"sec-h\"><span class=\"bar\"></span>{}</div>", esc(&label)));
                cur_sec = Some(r.sec_idx);
            }
            let ev = &r.ev;
            body.push_str(&format!("<div class=\"row\"><div class=\"ey\"><span class=\"no\">{:02}</span><span class=\"sc\"><span class=\"st {}\">{}</span></span></div><div class=\"h\">{}</div>",
                r.no, ev.status_class, esc(&ev.status_zh), esc(&ev.title)));
            if !ev.schedule_label.is_empty() {
                body.push_str(&format!(
                    "<div class=\"reset-meta\">{}</div>",
                    esc(&ev.schedule_label)
                ));
            }
            if !ev.condition.is_empty() {
                body.push_str(&format!(
                    "<div class=\"srcs\">范围：{}</div>",
                    esc(&clip_text(&ev.condition, 80))
                ));
            }
            if !ev.post_text.is_empty() {
                body.push_str(&format!(
                    "<div class=\"reset-post\">{}</div>",
                    esc(&clip_text(&ev.post_text, sum_max + 40))
                ));
            }
            body.push_str("</div>");
            let provider_home = sections.get(r.sec_idx).map(|s| s.2.as_str()).unwrap_or("");
            let link = if ev.link.is_empty() {
                provider_home
            } else {
                ev.link.as_str()
            };
            let summary = if !ev.post_text.is_empty() {
                ev.post_text.clone()
            } else {
                ev.schedule_label.clone()
            };
            items_json.push(card_item_json(
                r.no,
                &format!("{} · {}", r.provider, ev.title),
                &summary,
                link,
                &ev.post_url,
            ));
        }
        body.push_str("</div>");
        let badge = if total_pages > 1 {
            format!("{}/{} 页", p + 1, total_pages)
        } else {
            String::new()
        };
        let subtitle = format!("最近 7 天动态 · 共 {} 条事件", rows.len());
        let html = shell(
            "seed-reset",
            theme_class(cfg),
            "额度重置",
            "RATE LIMITS",
            title,
            &subtitle,
            &badge,
            &body,
            "回复序号取事件链接 · 0 取全部链接",
            "AIHOT · 额度重置",
        );
        let page_op = format!("{op_id}:p{p}");
        match push_png_page(
            ctx,
            cfg,
            &html,
            "doc",
            "ai-news-doc.png",
            target,
            if p == 0 { reply_to } else { None },
            &page_op,
        )
        .await
        {
            Ok(ids) => {
                outcome.message_ids.extend(ids.iter().cloned());
                outcome.pages_sent += 1;
                reg.record(ctx, &ids, items_json).await;
            }
            Err(e) => {
                ctx.log(
                    "warn",
                    &format!("reset card page {} failed: {}", p + 1, e.code),
                );
                outcome.complete = false;
                break;
            }
        }
    }
    prune_card_files(ctx);
    if outcome.message_ids.is_empty() {
        return Err(ProtoError::new("card_failed", "reset card failed"));
    }
    Ok(outcome)
}

// ===================== 引用提取 =====================

fn parse_request(text: &str) -> Option<Vec<usize>> {
    let trimmed = text.trim();
    let mut cleaned = trimmed;
    if let Some(rest) = trimmed.strip_prefix('@') {
        if let Some((_, tail)) = rest.split_once(char::is_whitespace) {
            cleaned = tail.trim();
        }
    }
    if cleaned.is_empty() {
        return None;
    }
    let mut out: Vec<usize> = Vec::new();
    for part in cleaned.split(|c| c == ',' || c == '，' || c == '、' || c == ' ') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part == "0" {
            return Some(vec![0]);
        }
        if let Some((a, b)) = part.split_once('-') {
            let (Ok(a), Ok(b)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) else {
                return None;
            };
            if a == 0 || b < a || b > 500 {
                return None;
            }
            out.extend(a..=b);
        } else {
            let n = part.parse::<usize>().ok()?;
            if n == 0 || n > 500 {
                return None;
            }
            out.push(n);
        }
    }
    out.dedup();
    if out.is_empty() { None } else { Some(out) }
}

fn pack_blocks_to_chunks(header: &str, blocks: &[String], max_chars: usize) -> Vec<String> {
    let budget = max_chars
        .saturating_sub(header.chars().count() + 14)
        .max(200);
    let mut groups: Vec<String> = Vec::new();
    let mut cur = String::new();
    for block in blocks {
        let parts = if block.chars().count() > budget {
            split_chars(block, budget)
        } else {
            vec![block.clone()]
        };
        for part in parts {
            if !cur.is_empty() && cur.chars().count() + part.chars().count() + 2 > budget {
                groups.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(&part);
        }
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    let total = groups.len();
    groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| {
            if total == 1 {
                format!("{header}\n\n{g}")
            } else {
                format!("{header}（{}/{}）\n\n{g}", i + 1, total)
            }
        })
        .collect()
}

fn split_chars(s: &str, size: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        cur.push(ch);
        if cur.chars().count() >= size {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn item_link(item: &Value, show_original: bool) -> String {
    let link = item.get("link").and_then(Value::as_str).unwrap_or("");
    let original = item.get("original").and_then(Value::as_str).unwrap_or("");
    if !link.is_empty() {
        link.to_string()
    } else if show_original {
        original.to_string()
    } else {
        String::new()
    }
}

pub async fn extract_reply(
    ctx: &PluginContext,
    cfg: &Value,
    event: &EventEnvelope,
    text: &str,
) -> Option<Vec<String>> {
    let reply_id = event.reply_to.as_deref().filter(|s| !s.is_empty())?;
    let requests = parse_request(text)?;
    let cards: BTreeMap<String, Value> = ctx
        .kv_get("cards")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let bare_ch = cfg::strip_peer(&event.channel_id);
    let mut matched: Option<&Value> = None;
    for v in cards.values() {
        if v.get("message_id").and_then(Value::as_str) == Some(reply_id) {
            if matched.is_none() {
                matched = Some(v);
            }
            let ch = v.get("channel_id").and_then(Value::as_str).unwrap_or("");
            if ch == event.channel_id
                || ch == bare_ch
                || v.get("group_id").and_then(Value::as_str) == event.group_id.as_deref()
            {
                matched = Some(v);
                break;
            }
        }
    }
    let Some(entry) = matched else {
        return None;
    };
    let show_original = cfg_bool(cfg, "show_original_link", true);
    let title = entry
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("AI 资讯");
    let batches: BTreeMap<String, Value> = ctx
        .kv_get("card_batches")
        .await
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    let group_items: Vec<Value> = entry
        .get("batch")
        .and_then(Value::as_str)
        .and_then(|bk| batches.get(bk))
        .and_then(|b| b.get("items").and_then(Value::as_array).cloned())
        .unwrap_or_else(|| {
            entry
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        });
    if group_items.is_empty() {
        return Some(vec!["这张卡片没有可提取的条目。".into()]);
    }
    let sorted_by_no = |items: &mut Vec<Value>| {
        items.sort_by_key(|v| v.get("no").and_then(Value::as_u64).unwrap_or(0))
    };

    if requests == vec![0] {
        let mut all = group_items.clone();
        sorted_by_no(&mut all);
        let max_no = all
            .iter()
            .filter_map(|v| v.get("no").and_then(Value::as_u64))
            .max()
            .unwrap_or(all.len() as u64);
        let mut lines = Vec::new();
        for (i, it) in all.iter().enumerate() {
            let no = it
                .get("no")
                .and_then(Value::as_u64)
                .unwrap_or((i + 1) as u64);
            let t = it.get("title").and_then(Value::as_str).unwrap_or("");
            let link = item_link(it, show_original);
            if link.is_empty() {
                continue;
            }
            let mut line = format!("{no:02}. {}\n{link}", clip_text(t, 34));
            let original = it.get("original").and_then(Value::as_str).unwrap_or("");
            if show_original && !original.is_empty() && original != link {
                line.push_str(&format!("\n原文：{original}"));
            }
            lines.push(line);
        }
        let _ = max_no;
        let blocks: Vec<String> = lines;
        let chunks = pack_blocks_to_chunks(&format!("{title} · 全部链接"), &blocks, 2800);
        return Some(chunks);
    }

    let mut picked: Vec<Value> = Vec::new();
    let mut max_no = 0usize;
    for (i, it) in group_items.iter().enumerate() {
        let n = it
            .get("no")
            .and_then(Value::as_u64)
            .map(|x| x as usize)
            .unwrap_or(i + 1);
        if n > max_no {
            max_no = n;
        }
    }
    for n in requests {
        let found = group_items.iter().enumerate().find(|(i, it)| {
            it.get("no")
                .and_then(Value::as_u64)
                .map(|x| x as usize)
                .unwrap_or(i + 1)
                == n
        });
        if let Some((_, it)) = found {
            if !picked
                .iter()
                .any(|p| p.get("title") == it.get("title") && p.get("no") == it.get("no"))
            {
                picked.push(it.clone());
            }
        }
    }
    if picked.is_empty() {
        return Some(vec![format!(
            "这张卡片有效序号为 1–{max_no}，回复 0 可取全部链接。"
        )]);
    }
    picked.sort_by_key(|it| it.get("no").and_then(Value::as_u64).unwrap_or(0));
    let blocks: Vec<String> = picked
        .iter()
        .map(|it| {
            let n = it.get("no").and_then(Value::as_u64).unwrap_or(0);
            let t = it.get("title").and_then(Value::as_str).unwrap_or("");
            let mut s = format!("{n:02}. {t}");
            let link = it.get("link").and_then(Value::as_str).unwrap_or("");
            if !link.is_empty() {
                s.push_str(&format!("\n🔗 AIHOT：{link}"));
            }
            let original = it.get("original").and_then(Value::as_str).unwrap_or("");
            if show_original && !original.is_empty() && original != link {
                s.push_str(&format!("\n📄 原文：{original}"));
            }
            let summary = it.get("summary").and_then(Value::as_str).unwrap_or("");
            if !summary.is_empty() {
                s.push_str(&format!("\n{}", clip_text(summary, 160)));
            }
            s
        })
        .collect();
    Some(pack_blocks_to_chunks(title, &blocks, 2800))
}

// ===================== 纯文本/合并转发兜底 =====================

fn build_forward_xml(nodes: &[String], title: &str) -> String {
    let mut out = String::from("<message forward='true'>");
    let name = xml_escape(&clip_text(title, 20));
    for n in nodes {
        out.push_str(&format!(
            "<message><author id=\"acumen\" name=\"{}\"/>{}</message>",
            name,
            xml_escape(n)
        ));
    }
    out.push_str("</message>");
    out
}

pub async fn send_fallback(
    ctx: &PluginContext,
    cfg: &Value,
    target: &Target,
    title: &str,
    blocks: &[String],
    reply_to: Option<&str>,
    op_id: &str,
) -> Result<(), ProtoError> {
    if blocks.is_empty() {
        return Err(ProtoError::new("bad_params", "empty fallback"));
    }
    let full_text = format!(
        "{title}\n\n{}\n\n共 {} 条 · 知微 AI 资讯",
        blocks.join("\n\n"),
        blocks.len()
    );
    let threshold = cfg_u64(cfg, "forward_threshold_chars", 500) as usize;
    if threshold > 0 && full_text.chars().count() > threshold {
        let node_max = cfg_u64(cfg, "forward_node_chars", 300).clamp(80, 2000) as usize;
        let mut nodes: Vec<String> = Vec::new();
        let mut cur = String::new();
        for block in blocks {
            if block.chars().count() > node_max {
                if !cur.is_empty() {
                    nodes.push(std::mem::take(&mut cur));
                }
                for part in split_chars(block, node_max) {
                    nodes.push(part);
                }
                continue;
            }
            if !cur.is_empty() && cur.chars().count() + block.chars().count() + 2 > node_max {
                nodes.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push_str("\n\n");
            }
            cur.push_str(block);
        }
        if !cur.is_empty() {
            nodes.push(cur);
        }
        let xml = build_forward_xml(&nodes, title);
        if xml.chars().count() <= 19_000 {
            let fwd_op = format!("{op_id}:fwd");
            match send_forward_target(ctx, target, &xml, reply_to, &fwd_op).await {
                Ok(_) => return Ok(()),
                Err(e) => {
                    if e.code == "send_unknown" {
                        return Err(e);
                    }
                    ctx.log(
                        "warn",
                        &format!("forward send failed ({}), falling back to segments", e.code),
                    );
                }
            }
        }
    }
    let chunks = pack_blocks_to_chunks(title, blocks, 2800);
    for (i, chunk) in chunks.iter().enumerate() {
        send_text_target(
            ctx,
            target,
            chunk,
            if i == 0 { reply_to } else { None },
            &format!("{op_id}:seg{i}"),
        )
        .await?;
    }
    Ok(())
}

pub fn items_fallback_blocks(items: &[Item], cfg: &Value) -> Vec<String> {
    items
        .iter()
        .enumerate()
        .map(|(i, it)| aihot::item_block(i + 1, it, cfg, true))
        .collect()
}
