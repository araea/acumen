//! GLES 控制台面板：把「谁能收到什么」从 TOML 里搬到网页上。
//!
//! 通用配置表单画不出 `[[gles.subscriptions]]`：它是数组里的表，旧版还把空数组
//! 从配置里省掉，页面干脆看不见这一项。这里给 GLES 一块自己的面板：
//!
//! - **每组共享一份设置**：名字、微信 ID、供应商 / 部位筛选、收哪几类内容、
//!   打印包开关、新单与报告的形式，都在同一张纸上改；右上角可以一键「全开」。
//!   打印包还可以在成员卡里按个人覆盖（跟随本组 / 推送 / 不推送也不合并）。
//! - **站点与报告**：站点地址、只读令牌、周期报告时刻、交班与周期开关、卡片主题
//!   与倍率，改完一次保存，走 `ctl::change` 的同一套校验与原子落盘。
//! - **先看再发**：按当前草稿的筛选现出一张统计卡，只回给控制台；「试发」才真往
//!   微信发一条，发送前页面上有确认。
//!
//! 面板不另存一份配置：读写都以 `[gles]` 为准，群里 `/ctl` 改的也是同一处。

use super::{Config, Group, Subscription, Summary, card, ensure_state, peek, read, report};
use crate::event::Context;
use crate::plugins::get_config_or_default;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::timeout;
use toml::Value as Toml;

/// 面板里可以选的口径。站点只认这几个；写别的会被 `api/summary` 当成「本班」。
const VIEWS: [&str; 5] = ["本班", "白班", "夜班", "周期", "上周期"];

/// 收件箱里见过的供应商 / 部位之外，再给几个现场常用值，第一次打开面板就有东西可选。
const BASE_SUPPLIERS: [&str; 3] = ["美辰", "物产", "乔路铭"];
const BASE_PARTS: [&str; 6] = [
    "雾灯",
    "前轮眉前段",
    "前轮眉后段",
    "后轮眉前段",
    "后轮眉后段",
    "门下装饰板",
];

pub async fn overview(ctx: &Context) -> Value {
    let c = get_config_or_default::<Config>(ctx);
    let routes = c.all_routes();
    if !routes.is_empty()
        && let Err(error) = ensure_state(&c, &routes).await
    {
        crate::warn!(target: "Plugin/GLES", "控制台读取投递状态失败：{error}");
    }
    let mut suppliers: Vec<String> = BASE_SUPPLIERS.iter().map(ToString::to_string).collect();
    let mut parts: Vec<String> = BASE_PARTS.iter().map(ToString::to_string).collect();
    let mut stats_by_id = std::collections::HashMap::new();
    for route in &routes {
        let key = route.key();
        let stats = peek(&key, |s| {
            let last_report = s
                .reports
                .values()
                .filter(|mark| mark.sent_at > 0)
                .map(|mark| mark.sent_at)
                .max()
                .unwrap_or(0);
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
                    c.print_pack
                        && route.print_pack
                        && (!s.pending_pack.name.is_empty()
                            || s.pending_pack.dirty
                            || s.pending_pack.needs_send()),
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
        stats_by_id.insert(route.target.as_str(), stats);
    }
    let subs: Vec<_> = c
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
                item["stats"] = stats_by_id
                    .remove(person.target.as_str())
                    .unwrap_or_default();
            }
            value
        })
        .collect();
    let wechat = crate::adapters::satori::logins()
        .into_iter()
        .find(|(bot, writer)| bot.platform == "wechat" && writer.events_live())
        .map(|(bot, _)| {
            let user = bot.login_user.get();
            json!({
                "id": user.id,
                "name": user.name.clone().unwrap_or_default(),
                "nick": user.nick.clone().unwrap_or_default(),
            })
        })
        .unwrap_or(Value::Null);
    let generated = crate::clock::beijing_now().timestamp();
    let period = c.enabled
        && c.period_report_enabled
        && routes
            .iter()
            .any(|r| r.enabled && r.period_report && r.shift == super::Shift::All);
    let next = report::next_reports(
        if period { &c.period_times } else { &[] },
        generated,
        |boundary| {
            c.enabled
                && c.shift_report_enabled
                && routes
                    .iter()
                    .any(|r| r.enabled && r.shift_report && r.shift.active(boundary - 1))
        },
    );
    let issue = super::ISSUE
        .try_lock()
        .map(|text| text.clone())
        .unwrap_or_default();
    json!({
        "enabled": c.enabled,
        "site_url": c.site_url,
        "token_set": !c.access_token.is_empty(),
        "reminders_enabled": c.reminders_enabled,
        "shift_report_enabled": c.shift_report_enabled,
        "period_report_enabled": c.period_report_enabled,
        "period_times": c.period_times,
        "report_gap_minutes": c.report_gap_minutes,
        "pdf_attachments": c.pdf_attachments,
        "pdf_keep_days": c.pdf_keep_days,
        "print_pack": c.print_pack,
        "print_pack_push": c.print_pack_push,
        "print_copies": c.print_copies,
        "print_sort_guides": c.print_sort_guides,
        "print_pack_delay": c.print_pack_delay,
        "phone_notifications": c.phone_notifications,
        "push_format": c.push_format,
        "report_format": c.report_format,
        "summary_image": c.summary_image,
        "summary_theme": c.summary_theme,
        "summary_scale": c.summary_scale,
        "command_scope": c.command_scope,
        "prefix": ctx.config.read().unwrap().command_prefix.first().cloned().unwrap_or_default(),
        "wechat": wechat,
        "subscriptions": subs,
        "suggestions": { "suppliers": suppliers, "parts": parts },
        "runtime": { "issue": issue, "generated": generated, "routes": routes.len() },
        "next": next,
        "views": VIEWS,
        "defaults": {
            "period_times": ["07:06"],
            "report_gap_minutes": 3,
            "print_copies": 1,
            "print_sort_guides": true,
            "print_pack_delay": 15,
            "push_format": "image",
            "report_format": "image",
            "summary_theme": "auto",
            "summary_scale": 2.5,
        },
    })
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Save {
    /// 插件总开关。`None` 表示这次不动它（旧客户端不带这一项时不至于把推送关掉）。
    pub enabled: Option<bool>,
    pub site_url: String,
    /// 留空表示不改；面板不回显已保存的令牌。
    pub access_token: String,
    pub reminders_enabled: bool,
    pub shift_report_enabled: bool,
    pub period_report_enabled: bool,
    pub period_times: Vec<String>,
    pub report_gap_minutes: i64,
    pub pdf_attachments: bool,
    pub pdf_keep_days: i64,
    pub print_pack: bool,
    pub print_pack_push: bool,
    pub print_copies: i64,
    pub print_sort_guides: Option<bool>,
    pub print_pack_delay: i64,
    pub phone_notifications: bool,
    pub push_format: String,
    pub report_format: String,
    pub summary_image: bool,
    pub summary_theme: String,
    pub summary_scale: f64,
    pub command_scope: String,
    subscriptions: Vec<Group>,
}

fn clock_array(times: &[String]) -> Toml {
    Toml::Array(times.iter().cloned().map(Toml::String).collect())
}

pub async fn save(ctx: &Context, body: Save) -> Result<Value, String> {
    let site = body.site_url.trim();
    if site.is_empty() {
        return Err("远天排序台地址不能留空".into());
    }
    if body.period_times.len() > 8 {
        return Err("周期报告时刻最多 8 个".into());
    }
    for time in &body.period_times {
        let Some(seconds) = super::parse_clock(time) else {
            return Err(format!("周期报告时刻「{time}」不是有效的 HH:MM"));
        };
        if !report::period_time_allowed(seconds) {
            return Err(format!(
                "周期报告只发已结束的周期：{time} 不在 07:00–12:00，19 点这类时刻会和白班交班重复"
            ));
        }
    }
    if !(0..=60).contains(&body.report_gap_minutes) {
        return Err("两次报告之间至少隔 0 到 60 分钟".into());
    }
    if !(1.0..=4.0).contains(&body.summary_scale) {
        return Err("卡片倍率要在 1 到 4 之间".into());
    }
    // 0 当作「这次不动它」：旧版页面还没有这个字段，保存时不该把份数改成非法值。
    if body.print_copies != 0
        && !(1..=i64::from(super::merge::MAX_COPIES)).contains(&body.print_copies)
    {
        return Err(format!(
            "打印份数要在 1 到 {} 之间",
            super::merge::MAX_COPIES
        ));
    }
    if !(0..=600).contains(&body.print_pack_delay) {
        return Err("打印包归拢等待要在 0 到 600 秒之间".into());
    }
    let mut routes = body.subscriptions;
    for group in &mut routes {
        group.normalize();
        if group.recipients.is_empty() {
            return Err("每组至少选择一个接收人".into());
        }
    }
    // ctl::change 在同一个事务内调用 Config::check 校验组内与跨组重复。
    let mut items = Vec::with_capacity(routes.len());
    for route in &routes {
        items.push(Toml::try_from(route).map_err(|error| format!("订阅写成 TOML 失败：{error}"))?);
    }
    let subs = Toml::Array(items);
    let token = body.access_token.trim().to_string();
    let message = crate::plugins::ctl::change(&crate::plugins::ctl::maintainer(ctx), |cfg| {
        let plugins = &mut cfg.plugins;
        let value = plugins
            .entry("gles".into())
            .or_insert_with(|| crate::config::build_config(Config::default()));
        let table = value
            .as_table_mut()
            .ok_or("GLES 配置不是一张表，先修好 config.toml")?;
        if let Some(enabled) = body.enabled {
            table.insert("enabled".into(), Toml::Boolean(enabled));
        }
        table.insert("site_url".into(), Toml::String(site.to_string()));
        if !token.is_empty() {
            table.insert("access_token".into(), Toml::String(token.clone()));
        }
        table.insert(
            "reminders_enabled".into(),
            Toml::Boolean(body.reminders_enabled),
        );
        table.insert(
            "shift_report_enabled".into(),
            Toml::Boolean(body.shift_report_enabled),
        );
        table.insert(
            "period_report_enabled".into(),
            Toml::Boolean(body.period_report_enabled),
        );
        table.insert("period_times".into(), clock_array(&body.period_times));
        table.insert(
            "report_gap_minutes".into(),
            Toml::Integer(body.report_gap_minutes),
        );
        table.insert(
            "pdf_attachments".into(),
            Toml::Boolean(body.pdf_attachments),
        );
        table.insert("pdf_keep_days".into(), Toml::Integer(body.pdf_keep_days));
        table.insert("print_pack".into(), Toml::Boolean(body.print_pack));
        table.insert(
            "print_pack_push".into(),
            Toml::Boolean(body.print_pack_push),
        );
        if let Some(enabled) = body.print_sort_guides {
            table.insert("print_sort_guides".into(), Toml::Boolean(enabled));
        }
        if body.print_copies != 0 {
            table.insert("print_copies".into(), Toml::Integer(body.print_copies));
        }
        table.insert(
            "print_pack_delay".into(),
            Toml::Integer(body.print_pack_delay),
        );
        table.insert(
            "phone_notifications".into(),
            Toml::Boolean(body.phone_notifications),
        );
        table.insert("push_format".into(), Toml::String(body.push_format.clone()));
        table.insert(
            "report_format".into(),
            Toml::String(body.report_format.clone()),
        );
        table.insert("summary_image".into(), Toml::Boolean(body.summary_image));
        table.insert(
            "summary_theme".into(),
            Toml::String(body.summary_theme.clone()),
        );
        table.insert("summary_scale".into(), Toml::Float(body.summary_scale));
        table.insert(
            "command_scope".into(),
            Toml::String(body.command_scope.clone()),
        );
        // 旧版单目标已经折进上面的订阅表；留一个空串而不是删键——ctl 会拿默认配置的
        // 形状逐键核对，删掉一个注册表认识的键会被当成「缺少配置键」拒收。
        // 空串在 all_routes 里等于没有旧目标，删空订阅后不会再按旧目标继续发。
        table.insert("target".into(), Toml::String(String::new()));
        if matches!(&subs, Toml::Array(items) if items.is_empty()) {
            table.remove("subscriptions");
        } else {
            table.insert("subscriptions".into(), subs.clone());
        }
        Ok("GLES 推送设置已保存".into())
    })
    .await?;
    let _ = message;
    Ok(overview(ctx).await)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Preview {
    pub view: String,
    pub suppliers: Vec<String>,
    pub parts: Vec<String>,
    pub kinds: Vec<String>,
    pub theme: String,
    pub scale: f64,
}

pub async fn preview(ctx: &Context, body: Preview) -> Result<Value, String> {
    let c = get_config_or_default::<Config>(ctx);
    let view = if VIEWS.contains(&body.view.as_str()) {
        body.view
    } else {
        "本班".into()
    };
    let route = Subscription {
        suppliers: body.suppliers,
        parts: body.parts,
        kinds: body.kinds,
        ..Default::default()
    };
    let query = route.summary_query();
    let mut params: Vec<(&str, &str)> = vec![("view", view.as_str())];
    params.extend(query.iter().map(|(key, value)| (*key, value.as_str())));
    let summary = timeout(
        Duration::from_secs(20),
        read::<Summary>(&c, "api/summary", &params),
    )
    .await
    .map_err(|_| "站点 20 秒没有回应".to_string())?
    .map_err(|error| format!("站点统计取不到：{error}"))?;
    let mut out = json!({
        "text": summary.text,
        "has_card": summary.card.is_some(),
        "view": view,
        "note": "",
    });
    let Some(card_data) = summary.card else {
        out["note"] = Value::String("站点还没有返回卡片投影，只能看文字版".into());
        return Ok(out);
    };
    if !card_data.has_orders() {
        out["note"] = Value::String(if summary.incomplete {
            "采集异常，暂时无法确认单量。".into()
        } else {
            "筛选后没有排序单或配送单，推送时会自动跳过。".into()
        });
        return Ok(out);
    }
    let theme = card::resolve_theme(if body.theme.trim().is_empty() {
        &c.summary_theme
    } else {
        &body.theme
    });
    let scale = if (1.0..=4.0).contains(&body.scale) {
        body.scale
    } else {
        c.summary_scale
    };
    let page = card::html(&card_data, theme);
    match timeout(Duration::from_secs(35), card::capture(&page, scale)).await {
        Ok(Ok(image)) => {
            use base64::{Engine as _, engine::general_purpose::STANDARD};
            out["image"] = Value::String(STANDARD.encode(image));
            out["note"] = Value::String("按当前筛选现出一张，仅回给控制台，没有发到微信".into());
        }
        Ok(Err(error)) => {
            crate::warn!(target: "Plugin/GLES", "控制台预览出图失败：{error}");
            out["note"] = Value::String(format!("出图失败（{error}），下面是站点文字版"));
        }
        Err(_) => {
            out["note"] = Value::String("出图超时，下面是站点文字版".into());
        }
    }
    Ok(out)
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Trial {
    pub target: String,
    pub view: String,
    pub suppliers: Vec<String>,
    pub parts: Vec<String>,
    pub kinds: Vec<String>,
    pub theme: String,
    pub format: String,
}

pub async fn test_send(ctx: &Context, body: Trial) -> Result<Value, String> {
    let target = body.target.trim();
    if !super::directory::target_ok(target) {
        return Err("请选择有效的好友或群 ID".into());
    }
    let c = get_config_or_default::<Config>(ctx);
    let mut route = c
        .routes()
        .into_iter()
        .find(|route| route.target == target)
        .unwrap_or_else(|| Subscription {
            target: target.to_string(),
            ..Default::default()
        });
    // 试发按面板上此刻的筛选与主题走，不必先保存；发件记录仍不受影响。
    route.suppliers = body.suppliers;
    route.parts = body.parts;
    route.kinds = body.kinds;
    if !body.theme.trim().is_empty() {
        route.theme = body.theme;
    }
    if !body.format.trim().is_empty() {
        route.format = body.format;
    }
    route.normalize();
    let view = if VIEWS.contains(&body.view.as_str()) {
        body.view.as_str()
    } else {
        "本班"
    };
    let outcome = report::deliver(&c, &route, view, false, None, &mut None).await;
    match outcome {
        report::Outcome::Empty => Ok(json!({
            "message": format!("{view}筛选后没有排序单或配送单，已跳过试发。"),
            "sent": false,
        })),
        report::Outcome::Accepted => Ok(json!({
            "message": format!("已把 {view} 统计发到 {}。", route.label()),
            "sent": true,
        })),
        report::Outcome::Uncertain(message) => Ok(json!({
            "message": format!("{}；回执不明确，不再自动重发。", message),
            "sent": false,
        })),
        report::Outcome::Retry(message) => Err(message),
    }
}

/// 站点自检：面板打开时只读一次 `api/status`，用来把「站点正常」从猜测变成读数。
///
/// 不拖单据、不改任何状态；站点慢或不可达时也只回一句可读的原因，
/// 面板照常可以改配置、找接收人。
pub async fn health(ctx: &Context) -> Value {
    let c = get_config_or_default::<Config>(ctx);
    if c.access_token.trim().is_empty() {
        return json!({
            "ok": false,
            "label": "未设置令牌",
            "detail": "填上站点只读令牌后才能核对采集状态。",
            "checked": crate::clock::beijing_now().timestamp(),
        });
    }
    match timeout(
        Duration::from_secs(8),
        read::<super::Status>(&c, "api/status", &[]),
    )
    .await
    {
        Ok(Ok(status)) => json!({
            "ok": status.alive,
            "label": if status.alive { "采集在线" } else { "采集待机" },
            "detail": status.through.filter(|t| *t > 0).map_or_else(
                || "尚未成功采集".to_string(),
                |through| format!("数据确认 {}", super::clock(through)),
            ),
            "lag_text": super::age_text(status.lag.unwrap_or(0).max(0))
                .trim_end_matches('前')
                .to_string(),
            "alive": status.alive,
            "through": status.through,
            "lag": status.lag,
            "source": status.source,
            "checked": crate::clock::beijing_now().timestamp(),
        }),
        Ok(Err(error)) => json!({
            "ok": false,
            "label": "站点未响应",
            "detail": format!("{error}；核对地址与令牌，或稍后再试。"),
            "checked": crate::clock::beijing_now().timestamp(),
        }),
        Err(_) => json!({
            "ok": false,
            "label": "站点超时",
            "detail": "8 秒内没有回应；站点可能正忙，稍后再试。",
            "checked": crate::clock::beijing_now().timestamp(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{Save, VIEWS, clock_array};
    use crate::plugins::PluginConfig;

    #[test]
    fn save_payload_defaults_are_friendly() {
        let save: Save = serde_json::from_str("{}").expect("空面板草稿能解析");
        assert!(save.period_times.is_empty());
        assert!(!save.reminders_enabled);
        assert!(VIEWS.contains(&"周期"));
        assert_eq!(
            clock_array(&["07:06".into()]),
            toml::Value::Array(vec![toml::Value::String("07:06".into())])
        );
    }

    #[test]
    fn save_payload_keeps_member_print_pack_override() {
        let save: Save = serde_json::from_str(
            r#"{
              "subscriptions": [{
                "print_pack": true,
                "recipients": [
                  {"target": "wxid_a", "name": "甲", "enabled": true},
                  {"target": "wxid_b", "name": "乙", "enabled": true, "print_pack": false}
                ]
              }]
            }"#,
        )
        .expect("面板草稿能解析成员打印包设置");
        let group = &save.subscriptions[0];
        assert!(group.rule.print_pack);
        assert_eq!(group.recipients[0].print_pack, None);
        assert_eq!(group.recipients[1].print_pack, Some(false));
        assert_eq!(
            serde_json::to_value(group).unwrap()["recipients"][0].get("print_pack"),
            None
        );
        assert_eq!(
            serde_json::to_value(group).unwrap()["recipients"][1]["print_pack"],
            false
        );
    }

    #[test]
    fn default_config_has_period_reports_offset_from_shift() {
        let config = super::super::Config::default();
        assert!(config.period_report_enabled);
        assert_eq!(config.period_times, ["07:06"]);
        assert_eq!(config.report_gap_minutes, 3);
        assert_eq!(config.print_pack_delay, 15);
        config.check().expect("默认配置可用");
    }
}
