//! 微信消息面。只读远天站点的消息投影；这里不访问 WMS，也不重算序号或统计。
mod wechat;
use crate::{
    adapters::satori::{LockedWriter, send_text_chunks},
    command::{extract_text_arg, match_command},
    event::Context,
    plugins::{PluginConfig, PluginError, get_config_or_default},
};
use anyhow::{Result, anyhow, ensure};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Mutex;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    target: String,
    site_url: String,
    access_token: String,
    reminders_enabled: bool,
    shift_report_enabled: bool,
    /// 新单送到微信后，同时向运行知微的手机发一条短通知。
    phone_notifications: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            target: String::new(),
            site_url: "https://120.26.241.127/yuantian/".into(),
            access_token: String::new(),
            reminders_enabled: true,
            shift_report_enabled: true,
            phone_notifications: false,
        }
    }
}
impl PluginConfig for Config {
    const NAME: &'static str = "gles";
    fn check(&self) -> Result<(), String> {
        if self.target.len() > 128
            || !self
                .target
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@-_.".contains(&b))
        {
            return Err("微信会话 ID 无效".into());
        }
        base(&self.site_url)
            .map_err(|_| "站点须为 HTTPS 地址，不含账号、查询串或片段".to_owned())?;
        Ok(())
    }
}
fn base(s: &str) -> Result<reqwest::Url> {
    let u = reqwest::Url::parse(&format!("{}/", s.trim_end_matches('/')))?;
    ensure!(
        u.scheme() == "https"
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none(),
        "站点地址无效"
    );
    Ok(u)
}
static HTTP: LazyLock<Result<reqwest::Client, reqwest::Error>> = LazyLock::new(|| {
    crate::http::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
});
async fn read<T: DeserializeOwned>(c: &Config, path: &str, params: &[(&str, &str)]) -> Result<T> {
    ensure!(!c.access_token.is_empty(), "尚未配置只读令牌");
    let mut url = base(&c.site_url)?.join(path)?;
    if !params.is_empty() {
        url.query_pairs_mut().extend_pairs(params);
    }
    let r = HTTP
        .as_ref()
        .map_err(|_| anyhow!("HTTPS 客户端未就绪"))?
        .get(url)
        .bearer_auth(&c.access_token)
        .send()
        .await
        .map_err(|_| anyhow!("排序站点连接失败"))?;
    ensure!(
        r.status().is_success(),
        "排序站点 HTTP {}",
        r.status().as_u16()
    );
    r.json().await.map_err(|_| anyhow!("排序站点响应不可读"))
}
#[derive(Deserialize)]
struct Event {
    key: String,
    created: i64,
    ready: bool,
    sequences: Vec<String>,
}
#[derive(Deserialize)]
struct Handoff {
    boundary: i64,
    text: String,
}
#[derive(Deserialize)]
struct Inbox {
    events: Vec<Event>,
    handoff: Option<Handoff>,
}
#[derive(Deserialize)]
struct Summary {
    text: String,
}
#[derive(Default, Deserialize, Serialize)]
struct Delivery {
    target: String,
    site: String,
    since: i64,
    handoff: i64,
    sent_at: Option<i64>,
    latency: Option<i64>,
    // (创建时间, 明细也已送达)。先写意向，再发消息；不明确的回执不重发。
    seen: BTreeMap<String, (i64, bool)>,
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
impl Delivery {
    fn path() -> Result<PathBuf> {
        Ok(crate::storage::data_path("gles")?.join("wechat.json"))
    }
    async fn load(c: &Config) -> Result<Self> {
        let existing = match tokio::fs::read(Self::path()?).await {
            Ok(raw) => Some(serde_json::from_slice::<Self>(&raw)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(state) = existing
            && state.target == c.target
            && state.site == c.site_url
        {
            return Ok(state);
        }
        let state = Self {
            target: c.target.clone(),
            site: c.site_url.clone(),
            since: now(),
            ..Default::default()
        };
        state.save().await?;
        Ok(state)
    }
    async fn save(&self) -> Result<()> {
        crate::storage::write_atomic_private_async(Self::path()?, serde_json::to_vec(self)?)
            .await?;
        Ok(())
    }
}
async fn tick(ctx: &Context, c: &Config) -> Result<()> {
    let mut state = Delivery::load(c).await?;
    let inbox: Inbox = read(c, "api/inbox", &[]).await?;
    if get_config_or_default::<Config>(ctx) != *c {
        return Ok(());
    }
    let t = now();
    if c.shift_report_enabled
        && let Some(h) = inbox.handoff
        && h.boundary > state.since
        && state.handoff != h.boundary
        && (0..300).contains(&(t - h.boundary))
    {
        let route = wechat::Route::resolve(&c.target)?;
        state.handoff = h.boundary;
        state.save().await?;
        match route.send(&[h.text]).await {
            wechat::Sent::Accepted => {}
            wechat::Sent::Retry => {
                state.handoff = 0;
                state.save().await?;
                return Err(anyhow!("班报未被接受"));
            }
            wechat::Sent::Uncertain => return Err(anyhow!("班报回执不明确")),
        }
    }
    if !c.reminders_enabled {
        return Ok(());
    }
    state.seen.retain(|_, (at, _)| *at >= t - 86400);
    let mut parts = Vec::new();
    // 这一批里第一次见到的新单：只拿来给手机通知凑一句类型，不参与投递。
    let mut fresh = Vec::new();
    let mut before = Vec::new();
    let mut oldest = t;
    for e in inbox.events {
        let prev = state.seen.get(&e.key).copied();
        if e.created < state.since.max(t - 86400)
            || prev.is_some_and(|(_, ready)| ready || !e.ready)
        {
            continue;
        }
        let sheet = e.sequences;
        if sheet.iter().all(|s| s.trim().is_empty()) {
            continue;
        }
        if prev.is_none() {
            oldest = oldest.min(e.created);
            fresh.extend(sheet.iter().filter(|s| !s.trim().is_empty()).cloned());
        }
        parts.extend(sheet);
        before.push((e.key.clone(), prev));
        state.seen.insert(e.key, (e.created, e.ready));
        if before.len() >= 8 {
            break;
        }
    }
    // 序号只在自然日、供应商、部位内有意义。只用事件键去重，不比较序号。
    if parts.is_empty() || get_config_or_default::<Config>(ctx) != *c {
        return Ok(());
    }
    let route = wechat::Route::resolve(&c.target)?;
    let messages = sequence_chunks(&parts, 2800);
    state.save().await?;
    match route.send(&messages).await {
        wechat::Sent::Accepted => {
            if before.iter().any(|(_, p)| p.is_none()) {
                state.sent_at = Some(now());
                state.latency = Some((now() - oldest).max(0));
            }
            state.save().await?;
        }
        wechat::Sent::Uncertain => {
            for (k, _) in before {
                if let Some(s) = state.seen.get_mut(&k) {
                    s.1 = true;
                }
            }
            state.save().await?;
            return Err(anyhow!("本批回执不明确，不再重发"));
        }
        wechat::Sent::Retry => {
            for (k, prev) in before {
                if let Some(v) = prev {
                    state.seen.insert(k, v);
                } else {
                    state.seen.remove(&k);
                }
            }
            state.save().await?;
            return Err(anyhow!("微信未接受消息，稍后重试"));
        }
    }
    // 消息确实推出去了才响：要重试的等下一批真发出去再说，免得同一批响两遍。
    if c.phone_notifications && !fresh.is_empty() {
        let text = new_order_summary(&fresh);
        if let Err(error) =
            crate::plugins::phone::notify("acumen-gles-orders", "知微 · 有单子了", &text).await
        {
            crate::warn!(target: "Plugin/GLES", "新单手机通知失败：{error}");
        }
    }
    Ok(())
}

/// 通知栏只放一句：几条单、哪一种类型。类型再多也只报第一种，
/// 免得在窄屏上被省略号吃掉；同一条通知按 id 覆盖，不会越堆越多。
fn new_order_summary(blocks: &[String]) -> String {
    let mut seen = HashSet::new();
    let mut types = Vec::new();
    let mut orders = 0;
    for block in blocks {
        if !seen.insert(block.as_str()) {
            continue;
        }
        orders += 1;
        if let Some(kind) = order_type(block)
            && !types.contains(&kind)
        {
            types.push(kind);
        }
    }
    match types.split_first() {
        Some((first, [])) => format!("{first} · {orders} 单"),
        Some((first, rest)) => format!("{first} 等 {} 类 · {orders} 单", rest.len() + 1),
        None => format!("{orders} 单已推送到微信"),
    }
}

/// 序段首行是「第 N 序｜供应商 · 部位 · 自然日 …」，取前两截当单子的类型。
fn order_type(block: &str) -> Option<String> {
    let head = block.lines().next()?.trim();
    let body = head.strip_prefix('第')?;
    let body = body.split_once('｜').map_or(body, |(_, rest)| rest);
    let mut kind = body.split('·').map(str::trim).filter(|s| !s.is_empty());
    let supplier = kind.next()?;
    Some(match kind.next() {
        Some(part) => format!("{supplier} · {part}"),
        None => supplier.to_string(),
    })
}
fn sequence_chunks(parts: &[String], limit: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let blocks: Vec<&str> = parts
        .iter()
        .map(String::as_str)
        .filter(|p| !p.trim().is_empty() && seen.insert(*p))
        .collect();
    let mut chunks = Vec::new();
    let mut current = String::new();
    for block in &blocks {
        let size = current.chars().count();
        if !current.is_empty() && size + 2 + block.chars().count() > limit {
            chunks.push(current);
            current = String::new();
        }
        if !current.is_empty() {
            current.push_str("\n\n");
        }
        current.push_str(block);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    if chunks.len() > 1 {
        let n = chunks.len();
        chunks[0] = format!("第 1/{n} 条\n{}", chunks[0]);
        if let Some(last) = chunks.last_mut() {
            last.push_str(&format!("\n共 {} 序", blocks.len()));
        }
    }
    chunks
}
static STARTED: AtomicBool = AtomicBool::new(false);
static ISSUE: Mutex<String> = Mutex::const_new(String::new());
pub fn on_init(ctx: Context) -> BoxFuture<'static, Result<(), PluginError>> {
    Box::pin(async move {
        if !STARTED.swap(true, Ordering::SeqCst) {
            ctx.scheduler
                .clone()
                .add_interval(Duration::from_secs(10), move || {
                    let ctx = ctx.clone();
                    async move {
                        let Ok(mut last) = ISSUE.try_lock() else {
                            return;
                        };
                        let c = get_config_or_default::<Config>(&ctx);
                        if !c.enabled
                            || c.target.is_empty()
                            || c.access_token.is_empty()
                            || !(c.reminders_enabled || c.shift_report_enabled)
                        {
                            return;
                        }
                        match tick(&ctx, &c).await {
                            Ok(()) => last.clear(),
                            Err(e) => {
                                let text = e.to_string();
                                if text != *last {
                                    crate::warn!(target:"Plugin/GLES","{text}");
                                    *last = text;
                                }
                            }
                        }
                    }
                });
        }
        Ok(())
    })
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
        if !c.enabled
            || ctx.bot.platform != "wechat"
            || c.target.is_empty()
            || msg.group_id().unwrap_or(msg.user_id()) != c.target
        {
            return Ok(Some(ctx));
        }
        let arg = extract_text_arg(&cmd.args);
        let view = arg.trim();
        let text = match view {
            "" | "本班" | "白班" | "夜班" | "周期" | "上周期" => read::<Summary>(
                &c,
                "api/summary",
                &[("view", if view.is_empty() { "本班" } else { view })],
            )
            .await
            .map_or_else(
                |_| "排序站点暂不可用，请核对站点和只读令牌。".into(),
                |s| s.text,
            ),
            _ => "用法：排序统计 [本班 / 白班 / 夜班 / 周期 / 上周期]".into(),
        };
        send_text_chunks(&ctx, writer, msg.group_id(), Some(msg.user_id()), &text).await?;
        Ok(None)
    })
}

#[cfg(test)]
mod tests {
    use super::{new_order_summary, order_type, sequence_chunks};

    #[test]
    fn phone_summary_keeps_one_type_and_the_order_count() {
        let blocks = [
            "第 1 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493J16｜1 个需求位".to_string(),
            "第 2 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9494J16｜1 个需求位".to_string(),
            "第 1 序｜物产 · 前轮眉前段 · 自然日 12-07 · 2 种物料\n\n1234｜1 个需求位".to_string(),
        ];
        assert_eq!(order_type(&blocks[0]).as_deref(), Some("美辰 · 雾灯"));
        assert_eq!(new_order_summary(&blocks), "美辰 · 雾灯 等 2 类 · 3 单");
        assert_eq!(new_order_summary(&blocks[..1]), "美辰 · 雾灯 · 1 单");
        assert_eq!(new_order_summary(&["没有段头的文本".to_string()]), "1 单已推送到微信");
    }

    #[test]
    fn batches_keep_each_supplier_and_ignore_duplicate_combinations() {
        let fog = "第 12 序｜美辰 · 雾灯".to_string();
        let fender = "第 1 序｜物产 · 前轮眉前段".to_string();
        let trim = "第 1 序｜乔路铭 · 门下装饰板".to_string();
        let chunks = sequence_chunks(
            &[fog.clone(), fender.clone(), fender.clone(), trim.clone()],
            2800,
        );
        assert_eq!(chunks, [format!("{fog}\n\n{fender}\n\n{trim}")]);
    }

    #[test]
    fn sequence_chunks_keep_whole_sequences_and_mark_ends() {
        let parts = vec![
            "第 1 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493J16 右前雾灯装饰罩总成｜1 个需求位\n1. 1P06 · B-1 · 14 EA · 第 1 序".to_string(),
            "第 2 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9494J16 左前雾灯装饰罩总成｜1 个需求位\n1. 1P06 · B-2 · 14 EA · 第 2 序".to_string(),
            "第 3 序｜美辰 · 雾灯 · 自然日 12-07 · 6 种物料\n\n9493K34 右前雾灯装饰罩总成｜1 个需求位\n1. 1P06 · B-3 · 9 EA · 第 3 序".to_string(),
        ];
        let chunks = sequence_chunks(&parts, 60);
        assert!(chunks.len() > 1);
        assert!(chunks[0].starts_with("第 1/"));
        assert!(chunks.last().unwrap().ends_with("共 3 序"));
        for p in &parts {
            assert!(chunks.iter().any(|c| c.contains(p.as_str())));
        }
    }
}
