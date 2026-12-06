//! GLES 排序台：采集、明细补齐和微信投递各自调度，互不等待。
mod report;
mod store;
mod transport;
mod warehouse;
mod wechat;
use crate::{
    adapters::satori::{LockedWriter, send_text_chunks},
    command::{extract_text_arg, match_command},
    event::Context,
    plugins::{PluginConfig, PluginError, get_config_or_default},
};
use anyhow::{Result, anyhow};
use chrono::Utc;
use futures_util::{StreamExt, future::BoxFuture, stream};
use sea_orm::{ConnectionTrait, TransactionTrait};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    target: String,
    /// 仅在这个 Wi-Fi 上使用内网 HTTP；已配置的公网 HTTPS 不受此限制。
    wifi_ssid: String,
    poll_seconds: u64,
    reminders_enabled: bool,
    shift_report_enabled: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            target: String::new(),
            wifi_ssid: "Grandtin".into(),
            poll_seconds: 10,
            reminders_enabled: true,
            shift_report_enabled: true,
        }
    }
}
impl PluginConfig for Config {
    const NAME: &'static str = "gles";
    fn check(&self) -> Result<(), String> {
        if !(5..=300).contains(&self.poll_seconds) {
            return Err("轮询间隔须为 5–300 秒".into());
        }
        if self.target.len() > 128
            || !self
                .target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@-_.".contains(&b))
        {
            return Err("请填写微信会话 ID（群号以 @chatroom 结尾），或留空".into());
        }
        if self.wifi_ssid.chars().count() > 64 || self.wifi_ssid.chars().any(char::is_control) {
            return Err("仓库 Wi-Fi 名称不能超过 64 个字符，也不能含控制字符".into());
        }
        Ok(())
    }
}
fn path(name: &str) -> Result<PathBuf> {
    Ok(crate::storage::data_path("gles")?.join(name))
}
fn now() -> i64 {
    Utc::now().timestamp()
}
static ISSUES: LazyLock<Mutex<BTreeMap<&'static str, String>>> = LazyLock::new(Default::default);
fn note(k: &'static str, result: Result<()>) {
    let mut issues = ISSUES.lock().unwrap();
    match result {
        Ok(()) => {
            issues.remove(k);
        }
        Err(e) => {
            let reason = e.to_string();
            if issues.get(k) != Some(&reason) {
                crate::warn!(target:"Plugin/GLES","{k}：{reason}");
                issues.insert(k, reason);
            }
        }
    }
}
/// 没有公网通道时保留 Wi-Fi 待机；有公网通道时此状态只限制内网 HTTP。
#[derive(Clone)]
struct WifiState {
    at: i64,
    required: String,
    ssid: Option<String>,
    connected: bool,
    unknown: bool,
}
static WIFI: AsyncMutex<Option<WifiState>> = AsyncMutex::const_new(None);
const WIFI_PROBE_SECONDS: i64 = 30;
const WIFI_ONLINE_SECONDS: i64 = 60;

fn wifi_connected(ssid: Option<&str>, required: &str) -> bool {
    ssid.is_some_and(|shown| shown.trim().eq_ignore_ascii_case(required.trim()))
}

/// 读当前 Wi-Fi 名称。Termux:API 不在、命令超时或输出看不懂时按「已连接」放行：
/// 宁可多试一次，也不要在别的设备上把插件永久停成待机。
async fn wifi_state(required: &str) -> WifiState {
    let required = required.trim().to_owned();
    let t = now();
    let mut slot = WIFI.lock().await;
    let ttl = if slot
        .as_ref()
        .is_some_and(|s| s.required == required && s.connected)
    {
        WIFI_ONLINE_SECONDS
    } else {
        WIFI_PROBE_SECONDS
    };
    if let Some(cached) = slot.as_ref()
        && cached.required == required
        && t - cached.at < ttl
    {
        return cached.clone();
    }
    let state = if required.is_empty() {
        WifiState {
            at: t,
            required,
            ssid: None,
            connected: true,
            unknown: false,
        }
    } else {
        let mut command = tokio::process::Command::new("termux-wifi-connectioninfo");
        command.kill_on_drop(true);
        match tokio::time::timeout(Duration::from_secs(4), command.output()).await {
            Ok(Ok(output)) if output.status.success() => {
                let ssid = serde_json::from_slice::<Value>(&output.stdout)
                    .ok()
                    .and_then(|v| v.get("ssid").and_then(Value::as_str).map(str::to_owned))
                    .filter(|s| !s.trim().is_empty());
                WifiState {
                    at: t,
                    required: required.clone(),
                    connected: wifi_connected(ssid.as_deref(), &required),
                    ssid,
                    unknown: false,
                }
            }
            _ => WifiState {
                at: t,
                required: required.clone(),
                ssid: None,
                connected: true,
                unknown: true,
            },
        }
    };
    *slot = Some(state.clone());
    state
}

fn wifi_json(state: &WifiState, outside_enabled: bool) -> Value {
    json!({
        "required": state.required,
        "ssid": state.ssid,
        "connected": state.connected,
        "unknown": state.unknown,
        "outside_enabled": outside_enabled,
    })
}

struct Poll {
    next: i64,
    full: i64,
    start: i64,
}
static POLL: AsyncMutex<Poll> = AsyncMutex::const_new(Poll {
    next: 0,
    full: 0,
    start: 0,
});
async fn collect(c: &Config, allow_lan: bool) -> Result<()> {
    let mut p = POLL.lock().await;
    let t = now();
    if p.start == 0 {
        p.start = t;
    }
    if t < p.next {
        return Ok(());
    }
    p.next = t + c.poll_seconds.clamp(5, 300) as i64;
    let through = store::mark("through").await?;
    let full = p.full <= t || through.is_none();
    let from = if full {
        // 上一完整周期的自然日序号还需要该日零点至 07:00 的单头。
        (t - 48 * 3600).min(report::cycle(t) - 31 * 3600)
    } else {
        through.unwrap_or(t).max(t - 48 * 3600) - 120
    };
    let heads = match warehouse::heads(from, t, allow_lan).await {
        Ok(v) => v,
        Err(e) => {
            p.next = t + 5;
            return Err(e);
        }
    };
    let since = store::mark("since").await?.unwrap_or(p.start);
    store::save(
        heads,
        t,
        from,
        full,
        if c.reminders_enabled { &c.target } else { "" },
        since,
    )
    .await?;
    if full {
        p.full = t + 300;
    }
    Ok(())
}
async fn details(allow_lan: bool) -> Result<()> {
    let t = now();
    let jobs = store::detail_jobs(t).await?;
    if jobs.is_empty() {
        return Ok(());
    }
    let c = warehouse::client(allow_lan).await?;
    let results = stream::iter(jobs)
        .map(|h| {
            let c = c.clone();
            async move {
                let lines = warehouse::lines(&c, &h).await;
                (h, lines)
            }
        })
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
    let mut error = None;
    for (h, r) in results {
        let lines = match r {
            Ok(v) => Some(v),
            Err(e) => {
                error = Some(e);
                None
            }
        };
        store::save_board(&h.id, lines, t, h.created).await?;
    }
    if let Some(e) = error {
        return Err(e);
    }
    Ok(())
}
async fn notify(ctx: &Context, c: &Config) -> Result<()> {
    let db = store::db().await?;
    let t = now();
    let rows=db.query_all_raw(store::sql("SELECT head,board,delivery FROM orders WHERE target=? AND created>=? AND ((delivery='ready' AND (board IS NOT NULL OR created<=?)) OR (delivery='headline' AND board IS NOT NULL AND board<>'[]')) ORDER BY created,id LIMIT 8",vec![c.target.clone().into(),(t-86400).into(),(t-20).into()])).await?;
    if rows.is_empty() {
        return Ok(());
    }
    let route = wechat::Route::resolve(&c.target)?;
    let mut parts = Vec::new();
    let mut ids = Vec::new();
    let mut oldest_new = None;
    // 同一看板可能被仓库拆成两张单分别回来；先合并再生成消息，避免同一块板提醒两遍。
    let mut entries = Vec::with_capacity(rows.len());
    let mut before = BTreeMap::new();
    for r in rows {
        let h = store::read_head(&r)?;
        let lines = store::read_board(&r)?;
        let state: String = r.try_get("", "delivery")?;
        before.insert(h.id.clone(), state);
        entries.push((h, lines));
    }
    for group in report::group(entries) {
        let kind = group.kind_label();
        let members = group.members;
        let mut h = group.head;
        let lines = group.lines;
        let any_headline = members
            .iter()
            .any(|id| before.get(id).is_some_and(|state| state == "headline"));
        let any_ready = members
            .iter()
            .any(|id| before.get(id).is_some_and(|state| state == "ready"));
        h.kind = kind;
        let mut sheet = report::sheet(&h, lines.as_deref());
        if any_headline && !any_ready && lines.as_ref().is_some_and(|v| !v.is_empty()) {
            sheet[0] = sheet[0].replacen("新排序单", "明细已补齐", 1);
        } else if any_ready {
            oldest_new = Some(oldest_new.unwrap_or(h.created).min(h.created));
        }
        parts.extend(sheet);
        let after = if lines.as_ref().is_none_or(|v| v.is_empty()) {
            "headline"
        } else {
            "sent"
        };
        for id in members {
            let state = before.get(&id).cloned().unwrap_or_default();
            ids.push((id, state, after));
        }
    }
    let current = get_config_or_default::<Config>(ctx);
    if !current.enabled || !current.reminders_enabled || current.target != c.target {
        return Ok(());
    }
    let txn = db.begin().await?;
    for (id, state, _) in &ids {
        let changed = txn
            .execute_raw(store::sql(
                "UPDATE orders SET delivery='claimed' WHERE id=? AND delivery=?",
                vec![id.clone().into(), state.clone().into()],
            ))
            .await?;
        if changed.rows_affected() != 1 {
            return Err(anyhow!("提醒状态已变化"));
        }
    }
    txn.commit().await?;
    let sent = route.send(&parts).await;
    let txn = db.begin().await?;
    for (id, before, after) in ids {
        let state = match sent {
            wechat::Sent::Accepted => after,
            wechat::Sent::Retry => &before,
            wechat::Sent::Uncertain => "uncertain",
        };
        txn.execute_raw(store::sql(
            "UPDATE orders SET delivery=? WHERE id=?",
            vec![state.into(), id.into()],
        ))
        .await?;
    }
    if let (wechat::Sent::Accepted, Some(created)) = (&sent, oldest_new) {
        let at = now();
        txn.execute_raw(store::sql(
            "INSERT OR REPLACE INTO marker VALUES ('sent_at',?),('latency',?)",
            vec![at.into(), (at - created).max(0).into()],
        ))
        .await?;
    }
    txn.commit().await?;
    match sent {
        wechat::Sent::Accepted => Ok(()),
        wechat::Sent::Retry => Err(anyhow!("微信未接受消息，稍后重试")),
        wechat::Sent::Uncertain => Err(anyhow!("微信回执不明确，本批不重复投递")),
    }
}
async fn handoff(ctx: &Context, c: &Config) -> Result<()> {
    let t = now();
    let boundary = report::cycle(t)
        + if (t - report::cycle(t)) >= 43200 {
            43200
        } else {
            0
        };
    if t - boundary >= 300
        || store::mark("since").await?.is_none_or(|x| x >= boundary)
        || store::mark("handoff").await? == Some(boundary)
    {
        return Ok(());
    }
    if store::mark("through").await?.is_none_or(|x| x < boundary) {
        return Ok(());
    }
    let route = wechat::Route::resolve(&c.target)?;
    let report = report::snapshot(boundary - 1).await?;
    let view = if report.start + 86400 == boundary {
        "周期"
    } else {
        "白班"
    };
    let text = report.text(view);
    let current = get_config_or_default::<Config>(ctx);
    if !current.enabled || !current.shift_report_enabled || current.target != c.target {
        return Ok(());
    }
    store::db()
        .await?
        .execute_raw(store::sql(
            "INSERT OR REPLACE INTO marker VALUES('handoff',?)",
            vec![boundary.into()],
        ))
        .await?;
    match route.send(&[text]).await {
        wechat::Sent::Accepted => Ok(()),
        wechat::Sent::Uncertain => Err(anyhow!("班报回执不明确")),
        wechat::Sent::Retry => {
            store::db()
                .await?
                .execute_unprepared("DELETE FROM marker WHERE k='handoff'")
                .await?;
            Err(anyhow!("班报未被接受"))
        }
    }
}
static STARTED: AtomicBool = AtomicBool::new(false);
pub fn on_init(ctx: Context) -> BoxFuture<'static, Result<(), PluginError>> {
    Box::pin(async move {
        if !STARTED.swap(true, Ordering::SeqCst) {
            for (name, secs) in [("仓库", 1), ("明细", 2), ("提醒", 2), ("交班", 5)] {
                let ctx = ctx.clone();
                ctx.scheduler
                    .clone()
                    .add_interval(Duration::from_secs(secs), move || {
                        let ctx = ctx.clone();
                        async move {
                            let c = get_config_or_default::<Config>(&ctx);
                            if !c.enabled {
                                return;
                            }
                            let allow_lan = wifi_state(&c.wifi_ssid).await.connected;
                            if !allow_lan && !transport::outside_enabled().await {
                                return;
                            }
                            match name {
                                "仓库" => {
                                    if POLL.lock().await.next <= now() {
                                        note(name, collect(&c, allow_lan).await)
                                    }
                                }
                                "明细" => note(name, details(allow_lan).await),
                                "提醒" if c.reminders_enabled && !c.target.is_empty() => {
                                    note(name, notify(&ctx, &c).await)
                                }
                                "交班" if c.shift_report_enabled && !c.target.is_empty() => {
                                    note(name, handoff(&ctx, &c).await)
                                }
                                _ => {}
                            }
                        }
                    });
            }
        }
        Ok(())
    })
}
pub(crate) async fn panel(ctx: &Context, previous: bool) -> Result<Value> {
    let r = report::snapshot(if previous {
        report::cycle(now()) - 1
    } else {
        now()
    })
    .await?;
    let issues = ISSUES.lock().unwrap().clone();
    let sent_at = store::mark("sent_at").await?;
    let latency = store::mark("latency").await?;
    let config = get_config_or_default::<Config>(ctx);
    let wifi = wifi_json(
        &wifi_state(&config.wifi_ssid).await,
        transport::outside_enabled().await,
    );
    Ok(json!({"report":r,"issues":issues,"sent_at":sent_at,"latency":latency,"wifi":wifi}))
}
pub(crate) async fn detail(id: &str) -> Result<Value> {
    Ok(json!({"lines":store::detail(id).await?}))
}
pub fn handle(
    ctx: Context,
    writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async move {
        let Some(cmd) = match_command(&ctx, "排序统计") else {
            return Ok(Some(ctx));
        };
        let Some(msg) = ctx.as_message() else {
            return Ok(Some(ctx));
        };
        let c = get_config_or_default::<Config>(&ctx);
        if ctx.bot.platform != "wechat"
            || c.target.is_empty()
            || msg.group_id().unwrap_or(msg.user_id()) != c.target
        {
            return Ok(Some(ctx));
        }
        let view = extract_text_arg(&cmd.args);
        let mut text = match view.trim() {
            "" | "本班" | "白班" | "夜班" | "周期" | "上周期" => {
                let prev = view.trim() == "上周期";
                match report::snapshot(if prev {
                    report::cycle(now()) - 1
                } else {
                    now()
                })
                .await
                {
                    Ok(r) => r.text(if prev {
                        "周期"
                    } else if view.trim().is_empty() {
                        "本班"
                    } else {
                        view.trim()
                    }),
                    Err(_) => "排序台账暂时不可用".into(),
                }
            }
            _ => "用法：排序统计 [本班 / 白班 / 夜班 / 周期 / 上周期]".into(),
        };
        if !wifi_state(&c.wifi_ssid).await.connected && !transport::outside_enabled().await {
            if text.starts_with("排序统计｜") {
                text.push_str("\n仓库 Wi-Fi 待机，仅显示已采集的快照。");
            } else if text.starts_with("尚未成功采集仓库") {
                text.push_str("\n仓库 Wi-Fi 待机，暂无可展示的快照；连上后自动恢复采集。");
            }
        }
        send_text_chunks(&ctx, writer, msg.group_id(), Some(msg.user_id()), &text).await?;
        Ok(None)
    })
}
