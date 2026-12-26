//! GLES 控制台面板数据、校验与动作（面板只负责读与校验，配置写入走宿主 console/ctl 通道）。
use crate::config::{Config, Group, Subscription, parse_clock};
use crate::state::*;
use crate::util::*;
use acumen_sdk::PluginContext;
use serde_json::{Value, json};
use std::time::Duration;

pub const VIEWS: [&str; 5] = ["本班", "白班", "夜班", "周期", "上周期"];
const BASE_SUPPLIERS: [&str; 3] = ["美辰", "物产", "乔路铭"];
const BASE_PARTS: [&str; 6] = [
    "雾灯",
    "前轮眉前段",
    "前轮眉后段",
    "后轮眉前段",
    "后轮眉后段",
    "门下装饰板",
];

pub async fn overview(ctx: &PluginContext, cfg: &Config) -> Value {
    let routes = cfg.all_routes();
    if !routes.is_empty() {
        if let Err(error) = ensure_state(&ctx.data_dir(), cfg, &routes).await {
            eprintln!("[gles] warn: 控制台读取投递状态失败：{error}");
        }
    }
    let mut suppliers: Vec<String> = BASE_SUPPLIERS.iter().map(ToString::to_string).collect();
    let mut parts: Vec<String> = BASE_PARTS.iter().map(ToString::to_string).collect();
    let mut stats_by_id = std::collections::HashMap::new();
    for route in &routes {
        let key = route.key();
        let stats = peek(&key, |s| {
            let last_report = s.reports.values().filter(|mark| mark.sent_at > 0).map(|mark| mark.sent_at).max().unwrap_or(0);
            json!({
                "sent_at": s.sent_at.unwrap_or(0),
                "latency": s.latency.unwrap_or(0),
                "handoff": s.handoff,
                "last_report_at": s.last_report_at.max(last_report),
                "seen": s.seen.len(),
                "waiting": s.waiting.len(),
                "pending_pdfs": s.pdfs.len(),
                "files": s.files.len(),
                "pending_packs": usize::from(
                    cfg.print_pack && route.print_pack
                        && (!s.pending_pack.name.is_empty() || s.pending_pack.dirty || s.pending_pack.needs_send())
                ),
            })
        })
        .await
        .unwrap_or(Value::Null);
        let observed = peek(&key, |s| {
            (s.observed_suppliers.clone(), s.observed_parts.clone())
        })
        .await
        .unwrap_or_default();
        for name in observed.0 {
            if !suppliers.contains(&name) {
                suppliers.push(name);
            }
        }
        for part in observed.1 {
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
        stats_by_id.insert(route.target.clone(), stats);
    }
    let subs: Vec<Value> = cfg
        .groups()
        .iter()
        .filter(|group| !group.recipients.is_empty())
        .map(|group| {
            let mut value = json!(group);
            for (item, person) in value["recipients"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .zip(&group.recipients)
            {
                item["stats"] = stats_by_id.remove(&person.target).unwrap_or_default();
            }
            value
        })
        .collect();
    let generated = now();
    let period = cfg.enabled
        && cfg.period_report_enabled
        && routes
            .iter()
            .any(|r| r.enabled && r.period_report && r.shift == crate::config::Shift::All);
    let next = crate::report::next_reports(
        if period { &cfg.period_times } else { &[] },
        generated,
        |boundary| {
            cfg.enabled
                && cfg.shift_report_enabled
                && routes
                    .iter()
                    .any(|r| r.enabled && r.shift_report && r.shift.active(boundary - 1))
        },
    );
    let claims = crate::directory::list(ctx).await;
    json!({
        "panel": "gles_console",
        "enabled": cfg.enabled,
        "site_url": cfg.site_url,
        "token_set": cfg.has_token(),
        "reminders_enabled": cfg.reminders_enabled,
        "shift_report_enabled": cfg.shift_report_enabled,
        "period_report_enabled": cfg.period_report_enabled,
        "period_times": cfg.period_times,
        "report_gap_minutes": cfg.report_gap_minutes,
        "pdf_attachments": cfg.pdf_attachments,
        "pdf_keep_days": cfg.pdf_keep_days,
        "print_pack": cfg.print_pack,
        "print_pack_push": cfg.print_pack_push,
        "print_copies": cfg.print_copies,
        "print_single_page_two": cfg.print_single_page_two,
        "print_pack_delay": cfg.print_pack_delay,
        "phone_notifications": cfg.phone_notifications,
        "push_format": cfg.push_format,
        "report_format": cfg.report_format,
        "summary_image": cfg.summary_image,
        "summary_theme": cfg.summary_theme,
        "summary_scale": cfg.summary_scale,
        "command_scope": cfg.command_scope,
        "poll_seconds": cfg.poll_seconds.clamp(5, 600),
        "prefix": ctx.instance_info().get("prefixes").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("!").to_string(),
        "subscriptions": subs,
        "suggestions": { "suppliers": suppliers, "parts": parts },
        "runtime": { "generated": generated, "routes": routes.len() },
        "next": next,
        "views": VIEWS,
        "claims": claims,
        "defaults": {
            "period_times": ["07:06"],
            "report_gap_minutes": 3,
            "print_copies": 1,
            "print_single_page_two": true,
            "print_pack_delay": 15,
            "push_format": "image",
            "report_format": "image",
            "summary_theme": "auto",
            "summary_scale": 2.5,
            "poll_seconds": 10,
        },
        "config": {
            "enabled": cfg.enabled,
            "site_url": cfg.site_url,
            "token_set": cfg.has_token(),
            "subscriptions": subs,
        },
    })
}

pub async fn health(ctx: &PluginContext, cfg: &Config) -> Value {
    if !cfg.has_token() {
        return json!({
            "ok": false,
            "label": "未设置令牌",
            "detail": "远天排序台需要机器人只读令牌：在「站点与推送 → 只读令牌」填写站点的 api_token 后保存。",
            "checked": now(),
        });
    }
    match tokio::time::timeout(
        Duration::from_secs(8),
        crate::site::read::<crate::site::Status>(ctx, cfg, "api/status", &[]),
    )
    .await
    {
        Ok(Ok(status)) => json!({
            "ok": status.alive,
            "label": if status.alive { "采集在线" } else { "采集待机" },
            "detail": status.through.filter(|t| *t > 0).map_or_else(
                || "尚未成功采集".to_string(),
                |through| format!("数据确认 {}", clock(through))
            ),
            "lag_text": age_text(status.lag.unwrap_or(0).max(0)).trim_end_matches('前').to_string(),
            "alive": status.alive,
            "through": status.through,
            "lag": status.lag,
            "source": status.source,
            "checked": now(),
        }),
        Ok(Err(error)) => {
            json!({"ok": false, "label": "站点未响应", "detail": format!("{error}；核对站点地址、只读令牌与网络，或稍后再试。"), "checked": now()})
        }
        Err(_) => {
            json!({"ok": false, "label": "站点超时", "detail": "8 秒内没有回应；站点可能正忙，稍后再试。", "checked": now()})
        }
    }
}

pub fn normalize_draft(body: &Value) -> Result<Value, String> {
    let mut draft = body.get("config").cloned().unwrap_or_else(|| body.clone());
    let obj = draft.as_object_mut().ok_or("配置格式无效")?;
    let site = obj
        .get("site_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if site.is_empty() {
        return Err("远天排序台地址不能留空".into());
    }
    let times: Vec<String> = obj
        .get("period_times")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if times.len() > 8 {
        return Err("周期报告时刻最多 8 个".into());
    }
    for time in &times {
        let Some(seconds) = parse_clock(time) else {
            return Err(format!("周期报告时刻「{time}」不是有效的 HH:MM"));
        };
        if !crate::report::period_time_allowed(seconds) {
            return Err(format!(
                "周期报告只发已结束的周期：{time} 不在 07:00–12:00，19 点这类时刻会和白班交班重复"
            ));
        }
    }
    let gap = obj
        .get("report_gap_minutes")
        .and_then(Value::as_i64)
        .unwrap_or(3);
    if !(0..=60).contains(&gap) {
        return Err("两次报告之间至少隔 0 到 60 分钟".into());
    }
    let scale = obj
        .get("summary_scale")
        .and_then(Value::as_f64)
        .unwrap_or(2.5);
    if !(1.0..=4.0).contains(&scale) {
        return Err("卡片倍率要在 1 到 4 之间".into());
    }
    let copies = obj.get("print_copies").and_then(Value::as_i64).unwrap_or(1);
    if !(1..=i64::from(crate::merge_pdf::MAX_COPIES)).contains(&copies) {
        return Err(format!(
            "打印份数要在 1 到 {} 之间",
            crate::merge_pdf::MAX_COPIES
        ));
    }
    let single_page_two = obj
        .get("print_single_page_two")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    obj.insert("print_single_page_two".into(), json!(single_page_two));
    let delay = obj
        .get("print_pack_delay")
        .and_then(Value::as_i64)
        .unwrap_or(15);
    if !(0..=600).contains(&delay) {
        return Err("打印包归拢等待要在 0 到 600 秒之间".into());
    }
    let poll = obj
        .get("poll_seconds")
        .and_then(Value::as_i64)
        .unwrap_or(10);
    if !(5..=600).contains(&poll) {
        return Err("轮询秒数要在 5 到 600 之间".into());
    }
    let mut subs: Vec<Group> = obj
        .get("subscriptions")
        .cloned()
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| format!("订阅格式无效：{error}"))?
        .unwrap_or_default();
    for group in &mut subs {
        group.normalize();
        if group.recipients.is_empty() {
            return Err("每组至少选择一个接收人".into());
        }
    }
    obj.insert("subscriptions".into(), json!(subs));
    // 只读令牌是 secret：留空表示沿用宿主已保存的令牌，绝不把空串写回去；
    // 填写新令牌时先归一空白再做统一校验（只校验本次提交的草稿，不把旧令牌回传给页面）。
    let token = obj
        .get("access_token")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if token.is_empty() {
        obj.remove("access_token");
    } else {
        obj.insert("access_token".into(), json!(token));
    }
    // 组装成完整配置做一次统一校验。
    let probe: Config =
        serde_json::from_value(draft.clone()).map_err(|error| format!("配置格式无效：{error}"))?;
    probe.check()?;
    Ok(draft)
}

pub async fn action(
    ctx: &PluginContext,
    panel: &str,
    action: &str,
    params: Value,
    cfg: &Config,
) -> Result<Value, acumen_proto::ProtoError> {
    if panel != "gles_console" {
        return Err(acumen_proto::ProtoError::new("not_found", "unknown panel"));
    }
    let platform = cfg.platform_hint();
    let platform = platform.as_deref();
    match action {
        "overview" => Ok(overview(ctx, cfg).await),
        "health" => Ok(health(ctx, cfg).await),
        "preview" => Ok(preview(ctx, cfg, &params).await),
        "poll_now" => Ok(poll_now(ctx, cfg).await),
        "test_send" => Ok(test_send(ctx, cfg, &params).await),
        "claim_create" => {
            let fresh = params.get("fresh").and_then(Value::as_bool).unwrap_or(true);
            match crate::directory::issue(ctx, fresh).await {
                Ok(claim) => Ok(json!({
                    "ok": true,
                    "code": claim.get("code").cloned().unwrap_or(Value::Null),
                    "ttl": 900,
                    "claim": claim,
                    "claims": crate::directory::list(ctx).await,
                })),
                Err(error) => Ok(json!({"ok": false, "error": error})),
            }
        }
        "claims" => Ok(crate::directory::list(ctx).await),
        "claim_cancel" => {
            let code = params.get("code").and_then(Value::as_str).unwrap_or("");
            Ok(crate::directory::cancel(ctx, code).await)
        }
        "directory" => {
            let query = params
                .get("q")
                .or_else(|| params.get("query"))
                .and_then(Value::as_str)
                .unwrap_or("");
            match crate::directory::search(ctx, query, platform).await {
                Ok(value) => Ok(value),
                Err(error) => Ok(json!({"items": [], "note": error})),
            }
        }
        "recent" => match crate::directory::recent(ctx, platform).await {
            Ok(value) => Ok(value),
            Err(error) => Ok(json!({"items": [], "note": error})),
        },
        "members" => {
            let group = params.get("group").and_then(Value::as_str).unwrap_or("");
            let query = params.get("q").and_then(Value::as_str).unwrap_or("");
            match crate::directory::members(ctx, group, query, platform).await {
                Ok(value) => Ok(value),
                Err(error) => Ok(json!({"items": [], "note": error})),
            }
        }
        "save" => match normalize_draft(&params) {
            Ok(config) => Ok(json!({"ok": true, "config": config})),
            Err(error) => Ok(json!({"ok": false, "error": error})),
        },
        other => Err(acumen_proto::ProtoError::new(
            "unknown_action",
            format!("unknown action {other}"),
        )),
    }
}

async fn poll_now(ctx: &PluginContext, cfg: &Config) -> Value {
    match crate::engine::poll_inbox(ctx, cfg, true).await {
        Ok(report) => report,
        Err(error) => json!({"ok": false, "events": 0, "handoffs": 0, "errors": [error]}),
    }
}

async fn preview(ctx: &PluginContext, cfg: &Config, params: &Value) -> Value {
    let view = params
        .get("view")
        .and_then(Value::as_str)
        .filter(|v| VIEWS.contains(v))
        .unwrap_or("本班");
    let route = Subscription {
        suppliers: str_vec(params.get("suppliers")),
        parts: str_vec(params.get("parts")),
        kinds: str_vec(params.get("kinds")),
        ..Default::default()
    };
    let mut query: Vec<(&str, String)> = vec![("view", view.to_string())];
    query.extend(route.summary_query());
    let summary = match tokio::time::timeout(
        Duration::from_secs(20),
        crate::site::read::<crate::site::Summary>(ctx, cfg, "api/summary", &query),
    )
    .await
    {
        Ok(Ok(summary)) => summary,
        Ok(Err(error)) => {
            return json!({"ok": false, "view": view, "error": format!("站点统计取不到：{error}")});
        }
        Err(_) => return json!({"ok": false, "view": view, "error": "站点 20 秒没有回应"}),
    };
    let mut out = json!({
        "ok": true,
        "text": summary.text,
        "has_card": summary.card.is_some(),
        "view": view,
        "note": "",
    });
    let Some(card_data) = summary.card else {
        out["note"] = json!("站点还没有返回卡片投影，只能看文字版");
        return out;
    };
    if !card_data.has_orders() {
        out["note"] = json!(if summary.incomplete {
            "采集异常，暂时无法确认单量。"
        } else {
            "筛选后没有排序单或配送单，推送时会自动跳过。"
        });
        return out;
    }
    let theme = crate::card::resolve_theme(
        params
            .get("theme")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&cfg.summary_theme),
    );
    let scale = params
        .get("scale")
        .and_then(Value::as_f64)
        .filter(|s| (1.0..=4.0).contains(s))
        .unwrap_or(cfg.summary_scale);
    let page = crate::card::html(&card_data, theme);
    match tokio::time::timeout(
        Duration::from_secs(35),
        crate::card::capture(ctx, &page, scale),
    )
    .await
    {
        Ok(Ok(image)) => {
            use base64::Engine as _;
            out["image"] = json!(base64::engine::general_purpose::STANDARD.encode(&image));
            out["note"] = json!("按当前筛选现出一张，仅回给控制台，没有发到微信");
        }
        Ok(Err(error)) => {
            eprintln!("[gles] warn: 控制台预览出图失败：{error}");
            out["note"] = json!(format!("出图失败（{error}），下面是站点文字版"));
        }
        Err(_) => {
            out["note"] = json!("出图超时，下面是站点文字版");
        }
    }
    out
}

fn str_vec(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

async fn test_send(ctx: &PluginContext, cfg: &Config, params: &Value) -> Value {
    let target = params
        .get("target")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let view = params
        .get("view")
        .and_then(Value::as_str)
        .filter(|v| VIEWS.contains(v))
        .unwrap_or("本班");
    if !target.is_empty() {
        if !crate::directory::target_ok(&target) {
            return json!({"ok": false, "message": "请填写显式推送目标，例如 wechat:group:… 或 wechat:private:…"});
        }
        let mut route = cfg
            .routes()
            .into_iter()
            .find(|r| r.target == target)
            .unwrap_or_else(|| Subscription {
                target: target.clone(),
                ..Default::default()
            });
        route.suppliers = str_vec(params.get("suppliers"));
        route.parts = str_vec(params.get("parts"));
        route.kinds = str_vec(params.get("kinds"));
        if let Some(theme) = params
            .get("theme")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            route.theme = theme.to_string();
        }
        if let Some(format) = params
            .get("format")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            route.format = format.to_string();
        }
        route.normalize();
        let op_seed = format!("test:{}:{}:{}", target, view, now_ms());
        let outcome =
            crate::report::deliver(ctx, cfg, &route, view, false, None, &mut None, &op_seed).await;
        return match outcome {
            crate::report::Outcome::Empty => {
                json!({"ok": true, "sent": false, "message": format!("{view}筛选后没有排序单或配送单，已跳过试发。")})
            }
            crate::report::Outcome::Accepted => {
                json!({"ok": true, "sent": true, "message": format!("已把 {view} 统计发到 {}。", route.label())})
            }
            crate::report::Outcome::Uncertain(message) => {
                json!({"ok": true, "sent": false, "message": format!("{message}；回执不明确，不再自动重发。")})
            }
            crate::report::Outcome::Retry(message) => {
                json!({"ok": false, "sent": false, "message": message})
            }
        };
    }
    let targets = cfg.routes();
    let mut sent = 0usize;
    let mut errors = Vec::new();
    if targets.is_empty() {
        errors.push("没有可用的推送目标".to_string());
    }
    for route in &targets {
        let mut probe = route.clone();
        probe.suppliers = str_vec(params.get("suppliers"));
        probe.parts = str_vec(params.get("parts"));
        probe.kinds = str_vec(params.get("kinds"));
        let op_seed = format!("test:{}:{}:{}", route.target, view, now_ms());
        match crate::report::deliver(ctx, cfg, &probe, view, false, None, &mut None, &op_seed).await
        {
            crate::report::Outcome::Accepted => sent += 1,
            crate::report::Outcome::Empty => {}
            crate::report::Outcome::Uncertain(message) | crate::report::Outcome::Retry(message) => {
                errors.push(format!("{}: {message}", route.label()))
            }
        }
    }
    json!({"ok": errors.is_empty(), "sent": sent, "targets": targets.len(), "view": view, "errors": errors})
}

#[cfg(test)]
mod tests {
    use super::normalize_draft;
    use serde_json::json;

    #[test]
    fn normalize_draft_preserves_empty_token_for_host_merge() {
        let draft = json!({
            "enabled": true,
            "site_url": "https://example.test/yuantian/",
            "period_times": ["07:06"],
            "subscriptions": [],
            "access_token": "  "
        });
        let normalized = normalize_draft(&draft).unwrap();
        assert!(normalized.get("access_token").is_none());
        let with_token = json!({
            "enabled": true,
            "site_url": "https://example.test/yuantian/",
            "period_times": ["07:06"],
            "subscriptions": [],
            "access_token": "  abc_DEF-123  "
        });
        let normalized = normalize_draft(&with_token).unwrap();
        assert_eq!(normalized["access_token"], "abc_DEF-123");
        let bad = json!({
            "enabled": true,
            "site_url": "https://example.test/yuantian/",
            "period_times": ["07:06"],
            "subscriptions": [],
            "access_token": "bad token"
        });
        assert!(normalize_draft(&bad).unwrap_err().contains("只读令牌"));
    }
}
