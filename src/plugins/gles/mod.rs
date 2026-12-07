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
    /// 新单送到微信后，同时把站点按 WMS 模板渲染的纸单 PDF 一并发出。
    pdf_attachments: bool,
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
            pdf_attachments: true,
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
struct Pdf {
    id: String,
    /// 站点给出的文件名；站点未升级时留空，退回出库单号。
    #[serde(default)]
    name: String,
    #[serde(default)]
    outbound: String,
}
#[derive(Deserialize)]
struct Event {
    key: String,
    created: i64,
    ready: bool,
    sequences: Vec<String>,
    /// 可渲染的出库单：站点按 WMS 模板现渲染纸单，与打印状态无关。
    #[serde(default)]
    pdfs: Vec<Pdf>,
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
#[serde(default)]
struct Delivery {
    target: String,
    site: String,
    since: i64,
    handoff: i64,
    sent_at: Option<i64>,
    latency: Option<i64>,
    // (创建时间, 明细也已送达)。先写意向，再发消息；不明确的回执不重发。
    seen: BTreeMap<String, (i64, bool)>,
    // 待补的纸单 PDF：出库单 id → 文件名、排入时间与下次可重试时刻。
    // 文本先落地；PDF 渲染慢或失败不拖累推送，留到下一轮再补。
    pdfs: BTreeMap<String, PendingPdf>,
    // 已发出或已放弃的纸单，避免收件箱还在窗口内时重复排入。
    pdf_done: BTreeMap<String, i64>,
    // 从这一刻起才补纸单；附件首次打开时不追发旧单。
    pdf_since: i64,
    // 上一轮附件开关，用来认出「首次打开 / 重新打开」。
    pdf_on: bool,
}
#[derive(Clone, Default, Deserialize, Serialize)]
struct PendingPdf {
    name: String,
    created: i64,
    next: i64,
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
    if c.pdf_attachments != state.pdf_on {
        state.pdf_on = c.pdf_attachments;
        if c.pdf_attachments {
            state.pdf_since = t;
        }
        state.save().await?;
    }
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
    for e in &inbox.events {
        let prev = state.seen.get(&e.key).copied();
        if e.created < state.since.max(t - 86400)
            || prev.is_some_and(|(_, ready)| ready || !e.ready)
        {
            continue;
        }
        let sheet = &e.sequences;
        if sheet.iter().all(|s| s.trim().is_empty()) {
            continue;
        }
        if prev.is_none() {
            oldest = oldest.min(e.created);
            fresh.extend(sheet.iter().filter(|s| !s.trim().is_empty()).cloned());
        }
        parts.extend(sheet.iter().cloned());
        before.push((e.key.clone(), prev));
        state.seen.insert(e.key.clone(), (e.created, e.ready));
        if before.len() >= 8 {
            break;
        }
    }
    if get_config_or_default::<Config>(ctx) != *c {
        return Ok(());
    }
    // 收件箱每轮都会带上可渲染的出库单：每轮都补看一眼，漏掉的下一轮补发。
    if c.pdf_attachments {
        watch_pdfs(&mut state, &inbox.events, t);
    }
    // 序号只在自然日、供应商、部位内有意义。只用事件键去重，不比较序号。
    if parts.is_empty() {
        // 文本没得发，上一轮没补成的纸单仍可以在这一轮补上。
        drain_pdfs(c, &mut state, t).await?;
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
    drain_pdfs(c, &mut state, t).await?;
    Ok(())
}

/// 收件箱会持续带上可渲染的出库单。文本可能先于纸单可达，所以每轮都补看一眼：
/// 只看本次运行内就绪或已推送过的单，最多回补 6 小时；已排入或已处理过的不再重复。
fn watch_pdfs(state: &mut Delivery, events: &[Event], t: i64) {
    state.pdf_done.retain(|_, at| *at >= t - 86400);
    for e in events {
        if e.created < state.pdf_since.max(t - 21600) {
            continue;
        }
        if !e.ready && !state.seen.contains_key(&e.key) {
            continue;
        }
        for pdf in &e.pdfs {
            if state.pdf_done.contains_key(&pdf.id) || state.pdfs.contains_key(&pdf.id) {
                continue;
            }
            let name = if pdf.name.is_empty() {
                format!("出库单{}.pdf", pdf.outbound)
            } else {
                pdf.name.clone()
            };
            state.pdfs.insert(
                pdf.id.clone(),
                PendingPdf { name, created: e.created, next: 0 },
            );
        }
    }
}

/// 补发还没发出去的纸单。一份 PDF 要站点点一次 WMS 模板渲染（约 4 秒），所以慢慢来：
/// 一轮最多三份，失败的下轮再试，不卡住新单推送。
async fn drain_pdfs(c: &Config, state: &mut Delivery, t: i64) -> Result<()> {
    if !c.pdf_attachments {
        return Ok(());
    }
    state.pdfs.retain(|_, p| p.created >= t - 86400);
    if state.pdfs.is_empty() {
        return Ok(());
    }
    let route = wechat::Route::resolve(&c.target)?;
    let mut due: Vec<(String, i64)> = state
        .pdfs
        .iter()
        .filter(|(_, p)| p.next <= t)
        .map(|(id, p)| (id.clone(), p.created))
        .collect();
    due.sort_by_key(|(_, created)| *created);
    for (id, _) in due.into_iter().take(3) {
        let Some(pending) = state.pdfs.get(&id).cloned() else {
            continue;
        };
        match fetch_pdf(c, &id).await {
            Ok(pdf) => match route.send_file(pdf, &pending.name).await {
                Ok(()) => {
                    state.pdfs.remove(&id);
                    state.pdf_done.insert(id, t);
                    state.save().await?;
                }
                Err(error) => {
                    crate::warn!(target: "Plugin/GLES", "纸单 PDF 未发出：{error}");
                    if let Some(p) = state.pdfs.get_mut(&id) {
                        p.next = t + 600;
                    }
                    state.save().await?;
                }
            },
            Err(error) => {
                crate::warn!(target: "Plugin/GLES", "纸单 PDF 暂不可用：{}", error.message);
                if error.retry {
                    if let Some(p) = state.pdfs.get_mut(&id) {
                        p.next = t + 120;
                    }
                } else {
                    state.pdfs.remove(&id);
                    state.pdf_done.insert(id, t);
                }
                state.save().await?;
            }
        }
    }
    Ok(())
}

struct PdfError {
    /// 站点忙或网络抖动可以下轮再试；单据已不可导出就没必要再问。
    retry: bool,
    message: String,
}

/// 站点只做 WMS 的读侧：机器人拿同一份只读令牌按出库单 id 换渲染好的原版纸单。
async fn fetch_pdf(c: &Config, id: &str) -> std::result::Result<Vec<u8>, PdfError> {
    let fail = |retry: bool, message: String| PdfError { retry, message };
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(fail(false, "出库单编号无效".into()));
    }
    let url = base(&c.site_url)
        .and_then(|u| u.join(&format!("api/pdf/{id}")).map_err(Into::into))
        .map_err(|e| fail(false, e.to_string()))?;
    let client = HTTP
        .as_ref()
        .map_err(|_| fail(true, "HTTPS 客户端未就绪".into()))?;
    let response = client
        .post(url)
        .bearer_auth(&c.access_token)
        .header(reqwest::header::CONTENT_LENGTH, "0")
        .body(Vec::new())
        .timeout(Duration::from_secs(90))
        .send()
        .await
        .map_err(|e| fail(true, format!("站点连接失败：{e}")))?;
    let status = response.status();
    if status.is_success() {
        let bytes = response
            .bytes()
            .await
            .map_err(|e| fail(true, format!("PDF 读取失败：{e}")))?;
        if !bytes.starts_with(b"%PDF-") {
            return Err(fail(true, "站点返回的不是 PDF".into()));
        }
        return Ok(bytes.to_vec());
    }
    let retry = status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS;
    Err(fail(retry, format!("站点 HTTP {}", status.as_u16())))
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
    use super::{
        Delivery, Event, Pdf, new_order_summary, order_type, sequence_chunks, watch_pdfs,
    };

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
    fn pending_pdfs_cover_late_printing_once() {
        let pdf = |id: &str| Pdf {
            id: id.into(),
            name: format!("{id}.pdf"),
            outbound: String::new(),
        };
        let event = |key: &str, created: i64, ready: bool, pdfs: Vec<Pdf>| Event {
            key: key.into(),
            created,
            ready,
            sequences: Vec::new(),
            pdfs,
        };
        let events = [
            event("a", 1000, true, vec![pdf("1")]),
            event("b", 900, true, vec![pdf("2")]),
            event("c", 1100, false, vec![pdf("3")]),
        ];
        let mut state = Delivery {
            pdf_since: 1000,
            pdf_on: true,
            ..Default::default()
        };
        watch_pdfs(&mut state, &events, 1200);
        assert!(state.pdfs.contains_key("1"));
        assert!(!state.pdfs.contains_key("2"));
        assert!(!state.pdfs.contains_key("3"));

        state.pdf_done.insert("1".into(), 1200);
        state.pdfs.remove("1");
        state.seen.insert("c".into(), (1100, false));
        watch_pdfs(&mut state, &events, 1210);
        assert!(!state.pdfs.contains_key("1"));
        assert!(state.pdfs.contains_key("3"));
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
