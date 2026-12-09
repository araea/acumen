//! 微信消息面。只读远天站点的消息投影；这里不访问 WMS，也不重算序号或统计。
mod card;
mod wechat;
use crate::{
    adapters::satori::{LockedWriter, send_text_pages},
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
    /// 「排序统计」排成一张卡片图；出图失败或关闭时发分页文字。
    summary_image: bool,
    /// 卡片图的明暗：`auto` 跟随北京时间（07–18 浅色），也可固定 light / dark。
    summary_theme: String,
    /// 卡片图的出图倍率（1–4）。默认 2.5：群聊缩略图清晰，文件也不至于太大。
    summary_scale: f64,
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
            summary_image: true,
            summary_theme: "auto".into(),
            summary_scale: 2.5,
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
    /// 站点 2.12 起事件里只有能直接发的（明细齐、料车地址确定）；留着这一位
    /// 是为了对老站点也安全——它会把还没齐的板一起送过来。
    #[serde(default = "yes")]
    ready: bool,
    /// 正文指纹。同一张看板只有内容变了才再推一次；站点 2.12 之前为空。
    #[serde(default)]
    digest: String,
    #[serde(default)]
    sequences: Vec<String>,
    /// 可渲染的出库单：站点按 WMS 模板现渲染纸单，与打印状态无关。
    #[serde(default)]
    pdfs: Vec<Pdf>,
}

const fn yes() -> bool {
    true
}

/// 明细还没到齐的看板。只有键与一句标题：没有料车地址的单排不了序，
/// 群里不发，最多在手机通知栏先响一声。
#[derive(Deserialize)]
struct Pending {
    key: String,
    created: i64,
    #[serde(default)]
    label: String,
}
#[derive(Deserialize)]
struct Handoff {
    boundary: i64,
    text: String,
}
#[derive(Deserialize)]
struct Inbox {
    events: Vec<Event>,
    #[serde(default)]
    pending: Vec<Pending>,
    handoff: Option<Handoff>,
}
#[derive(Deserialize)]
struct Summary {
    /// 分页文字：出图失败时的兜底，也是「全文」那条取的内容。
    text: String,
    /// 卡片图的排版数据；站点未升级时为 `None`，那时的文字本来就短。
    #[serde(default)]
    card: Option<card::Card>,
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
    // 事件键 → 已推过的那一版正文。先写意向，再发消息；不明确的回执不重发。
    #[serde(default, deserialize_with = "seen_events")]
    seen: BTreeMap<String, Seen>,
    // 明细还没到齐的看板：事件键 → 第一次见到的时刻。只用于手机通知，不投递。
    waiting: BTreeMap<String, i64>,
    // 已经推过文本、还要等纸单出现的单：事件键 → 出单时间。
    // 纸单可能晚于文本几十秒甚至更久，只要文本推了就算数，纸单后到也照发。
    want: BTreeMap<String, i64>,
    // 待发的纸单：出库单 id → 文件名、出单时间、下次可试时刻与已试次数。
    // 文本先落地，纸单慢慢补；失败只退避、不丢弃。
    pdfs: BTreeMap<String, PendingPdf>,
    // 已发出的纸单，避免收件箱还在窗口内时重复排入。
    pdf_done: BTreeMap<String, i64>,
    // 1.120.0 之前的附件开关：升级上来时用它决定要不要补一次最近一天的纸单。
    #[serde(default, rename = "pdf_on")]
    legacy_pdf_on: Option<bool>,
    // 升级后的一次性补账做过没有。
    seeded: bool,
}
/// 一个事件推过的那一版。
///
/// `digest` 是站点给的正文指纹：同一张看板补了料车地址、加了物料之后指纹会变，
/// 那时才再推一次；别的看板又出了单，不该把这一张再念一遍。
#[derive(Clone, Default, Deserialize, Serialize)]
struct Seen {
    created: i64,
    /// 站点 2.12 之前不带指纹，留空表示「这一键推过了，没有指纹可比」。
    digest: String,
}

/// 老状态里 `seen` 是 `[创建时间, 是否送达]` 的数组。升级上来时按「已推过」认，
/// 免得刚升级就把 24 小时内的单整个重发一遍。
fn seen_events<'de, D>(de: D) -> Result<BTreeMap<String, Seen>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Any {
        Seen(Seen),
        Legacy((i64, bool)),
    }
    let raw = BTreeMap::<String, Any>::deserialize(de)?;
    Ok(raw
        .into_iter()
        .map(|(key, value)| {
            let seen = match value {
                Any::Seen(seen) => seen,
                Any::Legacy((created, _)) => Seen {
                    created,
                    digest: String::new(),
                },
            };
            (key, seen)
        })
        .collect())
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct PendingPdf {
    name: String,
    created: i64,
    next: i64,
    tries: u32,
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// 只留最近一周的「已发 / 待发现」记录：站点保留 62 个生产日，一周足够把
/// 断网、重启、微信拒收这些坑填平；更老的纸单早就在队列里等着补了。
const PDF_KEEP: i64 = 7 * 86400;
/// 一轮补几份。站点串行渲染，一份几百毫秒到几秒，慢一点也别把新单文本堵住。
const PDF_BATCH: usize = 4;
/// 失败后的等待：先密后疏，最后六小时一次，永远不放弃。
const PDF_BACKOFF: [i64; 8] = [30, 60, 180, 600, 1200, 3600, 21600, 21600];

/// 投递状态只有这一份：文本与纸单两条路径都要改它，网络请求一律放在锁外。
static STATE: Mutex<Option<Delivery>> = Mutex::const_new(None);
/// 同一时刻只跑一个补发任务，免得同一份纸单被两次取件。
static DRAINING: AtomicBool = AtomicBool::new(false);

async fn ensure_state(c: &Config) -> Result<()> {
    let mut state = STATE.lock().await;
    let stale = state
        .as_ref()
        .is_none_or(|s| s.target != c.target || s.site != c.site_url);
    if stale {
        *state = Some(Delivery::load(c).await?);
    }
    Ok(())
}

/// 改一次状态并落盘；闭包里不做 IO，调用方拿到结果再去发消息。
async fn update<T>(f: impl FnOnce(&mut Delivery) -> T) -> Result<T> {
    let mut state = STATE.lock().await;
    let state = state.as_mut().ok_or_else(|| anyhow!("GLES 状态未就绪"))?;
    let out = f(state);
    state.save().await?;
    Ok(out)
}

async fn peek<T>(f: impl FnOnce(&Delivery) -> T) -> Result<T> {
    let state = STATE.lock().await;
    state.as_ref().map(f).ok_or_else(|| anyhow!("GLES 状态未就绪"))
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
    // 纸单是后台任务：取件慢、微信拒收都不能挡住下一条新单的文本。
    let out = tick_inner(ctx, c).await;
    kick_drain(c);
    out
}

async fn tick_inner(ctx: &Context, c: &Config) -> Result<()> {
    ensure_state(c).await?;
    // 开着纸单就把正文换成短版：料车地址、逐件明细都在随之补发的纸单里，
    // 群里只留序、看板、出库单和一句概况，翻后面的单不用划很多屏。站点没有
    // 纸单的事件仍给完整正文，旧站点忽略这个参数，也照旧发全文。
    let brief = if c.pdf_attachments { "1" } else { "0" };
    let inbox: Inbox = read(c, "api/inbox", &[("brief", brief)]).await?;
    if get_config_or_default::<Config>(ctx) != *c {
        return Ok(());
    }
    let t = now();
    if c.shift_report_enabled
        && let Some(h) = inbox.handoff
        && h.boundary > peek(|s| s.since).await?
        && peek(|s| s.handoff).await? != h.boundary
        && (0..300).contains(&(t - h.boundary))
    {
        let route = wechat::Route::resolve(&c.target)?;
        update(|s| s.handoff = h.boundary).await?;
        match route.send(&[h.text]).await {
            wechat::Sent::Accepted => {}
            wechat::Sent::Retry => {
                update(|s| s.handoff = 0).await?;
                return Err(anyhow!("班报未被接受"));
            }
            wechat::Sent::Uncertain => return Err(anyhow!("班报回执不明确")),
        }
    }
    if !c.reminders_enabled {
        return Ok(());
    }
    // 从 1.119.0 升上来时，旧逻辑可能已经把纸单丢了（24 小时过期、4xx 直接放弃）。
    // 一次性把最近一天推送过的单重新记进待发现账本：已经发过的会被 pdf_done 挡掉，
    // 不会重复；真丢了的这一轮就补回来。之后再开关附件都不追发历史。
    if c.pdf_attachments {
        update(|s| {
            if s.seeded {
                return;
            }
            s.seeded = true;
            if s.legacy_pdf_on.take().unwrap_or(false) {
                for (key, seen) in &s.seen {
                    s.want.entry(key.clone()).or_insert(seen.created);
                }
            }
        })
        .await?;
    }
    // 明细还没到齐的看板：站点先报个信，群里一个字都不发。
    // 没有料车地址的单排不了序，发出去只是刷屏，还得在明细到齐后再补一条完整版；
    // 现在只在手机通知栏提前响一声，整单等地址到齐再发这一次。
    // 没有新的待齐看板就不动状态：pending 会在收件箱里待一整天，
    // 每 10 秒重写一次投递账本只是白磨闪存。
    let has_new_pending = !inbox.pending.is_empty()
        && peek(|s| {
            inbox
                .pending
                .iter()
                .any(|p| p.created >= s.since && !s.waiting.contains_key(&p.key))
        })
        .await?;
    if has_new_pending {
        let awaiting = update(|s| {
            let mut fresh = Vec::new();
            for p in &inbox.pending {
                if p.created < s.since {
                    continue;
                }
                s.waiting.entry(p.key.clone()).or_insert_with(|| {
                    fresh.push(p.label.clone());
                    t
                });
            }
            fresh
        })
        .await?;
        if c.phone_notifications && !awaiting.is_empty() {
            let text = awaiting_summary(&awaiting);
            if let Err(error) =
                crate::plugins::phone::notify("acumen-gles-orders", "知微 · 有单子了", &text).await
            {
                crate::warn!(target: "Plugin/GLES", "新单手机通知失败：{error}");
            }
        }
    }
    // 选中这一批：先写意向再发消息，并把纸单计入「待发现」。
    let (parts, fresh, oldest, batch) = update(|s| {
        s.seen.retain(|_, seen| seen.created >= t - 86400);
        s.waiting.retain(|_, at| *at >= t - 86400);
        let mut parts = Vec::new();
        // 这一批里第一次见到的新单：只拿来给手机通知凑一句类型，不参与投递。
        let mut fresh = Vec::new();
        let mut before = Vec::new();
        let mut oldest = t;
        for e in &inbox.events {
            if e.created < s.since.max(t - 86400) || !e.ready {
                continue;
            }
            let sheet = &e.sequences;
            if sheet.iter().all(|s| s.trim().is_empty()) {
                continue;
            }
            let prev = s.seen.get(&e.key).cloned();
            if !should_push(prev.as_ref(), &e.digest) {
                continue;
            }
            if prev.is_none() {
                oldest = oldest.min(e.created);
                fresh.extend(sheet.iter().filter(|s| !s.trim().is_empty()).cloned());
            }
            parts.extend(sheet.iter().cloned());
            before.push((e.key.clone(), prev, e.created));
            s.seen.insert(
                e.key.clone(),
                Seen {
                    created: e.created,
                    digest: e.digest.clone(),
                },
            );
            // 文本推给谁，纸单就跟到谁：先记下这笔账，纸单晚到也算数。
            if c.pdf_attachments {
                s.want.insert(e.key.clone(), e.created);
            }
            if before.len() >= 8 {
                break;
            }
        }
        (parts, fresh, oldest, before)
    })
    .await?;
    // 收件箱每轮都会带上可渲染的出库单：每轮都补看一眼，漏掉的以后补发。
    if c.pdf_attachments {
        update(|s| watch_pdfs(s, &inbox.events, t)).await?;
    }
    // 序号只在自然日、供应商、部位内有意义。只用事件键去重，不比较序号。
    if parts.is_empty() {
        return Ok(());
    }
    let route = wechat::Route::resolve(&c.target)?;
    let messages = sequence_chunks(&parts, 2800);
    match route.send(&messages).await {
        wechat::Sent::Accepted => {
            if batch.iter().any(|(_, p, _)| p.is_none()) {
                update(|s| {
                    s.sent_at = Some(now());
                    s.latency = Some((now() - oldest).max(0));
                })
                .await?;
            }
        }
        // 发之前已经把这一版记进 seen 了：回执不明确时什么都不用改，下一轮自然不重发。
        wechat::Sent::Uncertain => return Err(anyhow!("本批回执不明确，不再重发")),
        wechat::Sent::Retry => {
            update(|s| {
                for (k, prev, _) in &batch {
                    if let Some(seen) = prev {
                        s.seen.insert(k.clone(), seen.clone());
                    } else {
                        s.seen.remove(k);
                        s.want.remove(k);
                    }
                }
            })
            .await?;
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

/// 叫醒后台补发。补发自己会排队重试，这里只保证同时只有一个在跑。
fn kick_drain(c: &Config) {
    if !c.pdf_attachments || DRAINING.swap(true, Ordering::SeqCst) {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            DRAINING.store(false, Ordering::SeqCst);
        }
    }
    let c = c.clone();
    tokio::spawn(async move {
        let done = {
            let _reset = Reset;
            match drain_pdfs(&c).await {
                Ok(done) => done,
                Err(error) => {
                    crate::warn!(target: "Plugin/GLES", "纸单补发中断：{error}");
                    0
                }
            }
        };
        // 一批发完还有积压就接着发，不必等下一轮定时；没进展就停，
        // 免得站点或微信一直失败时空转。
        let more = done > 0
            && peek(|s| s.pdfs.values().any(|p| p.next <= now()))
                .await
                .unwrap_or(false);
        if more {
            kick_drain(&c);
        }
    });
}

/// 收件箱会持续带上可渲染的出库单。只给「文本已经推给微信」的单排队：
/// 纸单晚到也好、站点收件箱窗口只剩一天也好，队列里的 id 会一直留到发出去为止。
/// 已经发过的、已经排进来的都不重复。
fn watch_pdfs(state: &mut Delivery, events: &[Event], t: i64) {
    state.pdf_done.retain(|_, at| *at >= t - PDF_KEEP);
    state.want.retain(|_, created| *created >= t - PDF_KEEP);
    for e in events {
        if !state.want.contains_key(&e.key) {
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
                PendingPdf { name, created: e.created, next: 0, tries: 0 },
            );
        }
    }
}

/// 补发还没发出去的纸单。站点点一次 WMS 模板渲染要几百毫秒到几秒，所以慢慢来：
/// 一轮最多几份，按出单先后发；失败只退避重试，**永远不丢单**。
/// 返回这一轮处理了几份，调用方用它在有积压时接着跑。
async fn drain_pdfs(c: &Config) -> Result<usize> {
    let due = peek(|s| {
        let t = now();
        let mut due: Vec<(i64, String)> = s
            .pdfs
            .iter()
            .filter(|(_, p)| p.next <= t)
            .map(|(id, p)| (p.created, id.clone()))
            .collect();
        due.sort();
        due.truncate(PDF_BATCH);
        due.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    })
    .await?;
    if due.is_empty() {
        return Ok(0);
    }
    let mut done = 0;
    let route = wechat::Route::resolve(&c.target)?;
    for id in due {
        let Some(pending) = peek(|s| s.pdfs.get(&id).cloned()).await? else {
            continue;
        };
        let t = now();
        let outcome = match fetch_pdf(c, &id).await {
            Ok(pdf) => route
                .send_file(pdf, &pending.name)
                .await
                .map_err(|e| format!("未发出（{e}）")),
            Err(e) => Err(format!("暂不可用（{e}）")),
        };
        match outcome {
            Ok(()) => {
                update(|s| {
                    s.pdfs.remove(&id);
                    s.pdf_done.insert(id, t);
                })
                .await?;
            }
            Err(message) => {
                let tries = pending.tries.saturating_add(1);
                let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                crate::warn!(
                    target: "Plugin/GLES",
                    "纸单 PDF {message}，{delay} 秒后再试"
                );
                update(|s| {
                    if let Some(p) = s.pdfs.get_mut(&id) {
                        p.tries = tries;
                        p.next = now() + delay;
                    }
                })
                .await?;
            }
        }
        done += 1;
    }
    Ok(done)
}

/// 站点只做 WMS 的读侧：机器人拿同一份只读令牌按出库单 id 换渲染好的原版纸单。
/// 站点保留 62 个生产日，所以隔天、隔周来补都能取到。
async fn fetch_pdf(c: &Config, id: &str) -> Result<Vec<u8>> {
    ensure!(
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()),
        "出库单编号无效"
    );
    let url = base(&c.site_url)?.join(&format!("api/pdf/{id}"))?;
    let response = HTTP
        .as_ref()
        .map_err(|_| anyhow!("HTTPS 客户端未就绪"))?
        .post(url)
        .bearer_auth(&c.access_token)
        .header(reqwest::header::CONTENT_LENGTH, "0")
        .body(Vec::new())
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| anyhow!("站点连接失败：{e}"))?;
    let status = response.status();
    ensure!(status.is_success(), "站点 HTTP {}", status.as_u16());
    let bytes = response
        .bytes()
        .await
        .map_err(|e| anyhow!("PDF 读取失败：{e}"))?;
    ensure!(bytes.starts_with(b"%PDF-"), "站点返回的不是 PDF");
    Ok(bytes.to_vec())
}

/// 明细还没到齐时的通知：一句、不带单号。群里不发这条，
/// 它只是让主人在手机上知道「有单了，地址还在路上」。
fn awaiting_summary(labels: &[String]) -> String {
    match labels {
        [] => String::new(),
        [one] => format!("{one} · 明细待齐，地址到齐后整单推送"),
        [first, ..] => format!(
            "{first} 等 {} 张 · 明细待齐，地址到齐后整单推送",
            labels.len()
        ),
    }
}

/// 这一版要不要推。
///
/// - 没见过的键：推（新看板、新配送单）。
/// - 见过的键、指纹不同：推（同一张看板补了料车地址、加了物料）。
/// - 指纹相同：不推——别的看板又出单了，不该把这一张再念一遍。
/// - 老站点不给指纹：按「推过了」处理，绝不因为升了个版本就把 24 小时内的单重发一遍。
fn should_push(prev: Option<&Seen>, digest: &str) -> bool {
    match prev {
        Some(seen) if seen.digest.is_empty() => false,
        Some(seen) => seen.digest != digest,
        None => true,
    }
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
/// 看板件配送单独成段，首行是「看板件配送单｜物产 · 需发货」。
fn order_type(block: &str) -> Option<String> {
    let head = block.lines().next()?.trim();
    if let Some(rest) = head.strip_prefix("看板件配送单｜") {
        let supplier = rest.split('·').next()?.trim();
        return Some(if supplier.is_empty() {
            "看板件配送单".into()
        } else {
            format!("{supplier} · 配送单")
        });
    }
    let body = head.strip_prefix('第')?;
    let body = body.split_once('｜').map_or(body, |(_, rest)| rest);
    let mut kind = body.split('·').map(str::trim).filter(|s| !s.is_empty());
    let supplier = kind.next()?;
    Some(match kind.next() {
        Some(part) => format!("{supplier} · {part}"),
        None => supplier.to_string(),
    })
}
/// 按 UTF-8 字节预算分片。微信实现端限制的是字节，不是字符；中文按字符算
/// 会在 2800 字时超过 4000 字节，整批被拒。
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
        let size = current.len();
        if !current.is_empty() && size + 2 + block.len() > limit {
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
        let sorting = blocks.iter().filter(|b| b.starts_with('第')).count();
        let deliveries = blocks
            .iter()
            .filter(|b| b.starts_with("看板件配送单"))
            .count();
        let tail = if deliveries == 0 {
            format!("共 {} 序", sorting)
        } else if sorting == 0 {
            format!("共 {} 张配送单", deliveries)
        } else {
            format!(
                "共 {} 段（{} 序 · {} 张配送单）",
                blocks.len(), sorting, deliveries
            )
        };
        chunks[0] = format!("第 1/{n} 条\n{}", chunks[0]);
        if let Some(last) = chunks.last_mut() {
            last.push_str("\n");
            last.push_str(&tail);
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
        // 参数：班次 + 可选的「全文」。默认出卡片图——统计是一片可选的数据，
        // 排成图才扫得快；要看完整文字（例如复制零件号）就加「全文」。
        let mut view = "本班";
        let mut as_text = false;
        let mut unknown = false;
        for token in arg.split_whitespace() {
            match token {
                "本班" | "白班" | "夜班" | "周期" | "上周期" => view = token,
                "全文" | "文字" | "text" => as_text = true,
                _ => unknown = true,
            }
        }
        if unknown {
            let tip = "用法：排序统计 [本班 / 白班 / 夜班 / 周期 / 上周期] [全文]";
            send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), tip).await?;
            return Ok(None);
        }
        let Ok(summary) = read::<Summary>(&c, "api/summary", &[("view", view)]).await else {
            let text = "排序站点暂不可用，请核对站点和只读令牌。";
            send_text_pages(&ctx, writer, msg.group_id(), Some(msg.user_id()), text).await?;
            return Ok(None);
        };
        if !as_text
            && c.summary_image
            && let Some(card) = summary.card.as_ref()
        {
            let page = card::html(card, card::resolve_theme(&c.summary_theme));
            match card::capture(&page, c.summary_scale).await {
                Ok(image) => {
                    let name = format!(
                        "排序统计-{}-{}.jpg",
                        if card.date.is_empty() { "今日" } else { &card.date },
                        if card.label.is_empty() { view } else { &card.label },
                    );
                    match wechat::Route::resolve(&c.target) {
                        Ok(route) => match route.send_image(image, &name).await {
                            wechat::Sent::Accepted | wechat::Sent::Uncertain => return Ok(None),
                            wechat::Sent::Retry => {
                                crate::warn!(target:"Plugin/GLES","排序统计卡片未被接受，改发文字");
                            }
                        },
                        // 微信没连上：文字也发不出去，但仍走同一条路，让提示语统一在这里给。
                        Err(error) => {
                            crate::warn!(target:"Plugin/GLES","排序统计卡片发不出去（{error}），改发文字");
                        }
                    }
                }
                Err(error) => {
                    crate::warn!(target:"Plugin/GLES","排序统计出图失败，改发文字：{error}");
                }
            }
        }
        send_text_pages(
            &ctx,
            writer,
            msg.group_id(),
            Some(msg.user_id()),
            &summary.text,
        )
        .await?;
        Ok(None)
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Delivery, Event, Inbox, PDF_KEEP, Pdf, Seen, awaiting_summary, new_order_summary,
        order_type, sequence_chunks, should_push, watch_pdfs,
    };

    fn seen(created: i64, digest: &str) -> Seen {
        Seen {
            created,
            digest: digest.into(),
        }
    }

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
        let delivery = "看板件配送单｜物产 · 需发货\n配送编号 RLN1-001".to_string();
        assert_eq!(order_type(&delivery).as_deref(), Some("物产 · 配送单"));
        assert_eq!(
            new_order_summary(&[delivery]),
            "物产 · 配送单 · 1 单"
        );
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
    fn inbox_reads_pending_and_tolerates_an_old_site() {
        // 站点 2.12：明细没齐的看板只在 pending 里，没有正文。
        let inbox: Inbox = serde_json::from_str(
            r#"{"events":[],"pending":[{"key":"id:h1","created":1796733177,
                "kind":"board","label":"第 1 序｜美辰 · 雾灯","waited":5}],"handoff":null}"#,
        )
        .expect("收件箱可解析");
        assert!(inbox.events.is_empty(), "待齐的看板不该进事件");
        assert_eq!(inbox.pending[0].label, "第 1 序｜美辰 · 雾灯");

        // 站点 2.11 及以前：没有 digest、没有 pending，事件里带 ready。
        let inbox: Inbox = serde_json::from_str(
            r#"{"events":[{"key":"id:a","created":100,"ready":true,
                "sequences":["第 1 序｜美辰 · 雾灯"],"pdfs":[]}],"handoff":null}"#,
        )
        .expect("老站点的收件箱也能读");
        assert!(inbox.pending.is_empty());
        assert!(inbox.events[0].digest.is_empty());
        assert!(inbox.events[0].ready);
    }

    #[test]
    fn only_a_changed_body_or_a_new_board_is_pushed_again() {
        assert!(should_push(None, "a"), "没见过的键要推");
        assert!(!should_push(Some(&seen(900, "a")), "a"), "内容没变就不再推");
        assert!(should_push(Some(&seen(900, "a")), "b"), "内容变了要再推");
        assert!(
            !should_push(Some(&seen(900, "")), "b"),
            "老站点不给指纹时按推过处理，升级不重发"
        );
    }

    #[test]
    fn awaiting_orders_speak_once_without_a_sheet() {
        assert_eq!(awaiting_summary(&[]), "");
        assert_eq!(
            awaiting_summary(&["第 3 序｜美辰 · 雾灯".into()]),
            "第 3 序｜美辰 · 雾灯 · 明细待齐，地址到齐后整单推送"
        );
        assert!(
            awaiting_summary(&["第 3 序｜美辰 · 雾灯".into(), "第 4 序｜美辰 · 雾灯".into()])
                .starts_with("第 3 序｜美辰 · 雾灯 等 2 张 · 明细待齐")
        );
    }

    #[test]
    fn legacy_delivery_state_still_loads() {
        // 1.122 及以前是 [创建时间, 明细是否送达] 的数组。
        let state: Delivery = serde_json::from_str(
            r#"{"target":"t","site":"s","since":100,"seen":{"id:a":[900,true]},
                "want":{"id:a":900},"pdfs":{},"pdf_done":{},"seeded":true}"#,
        )
        .expect("老状态要能读进来");
        assert_eq!(state.seen["id:a"].created, 900);
        assert!(state.seen["id:a"].digest.is_empty());
        assert!(state.waiting.is_empty());
    }

    #[test]
    fn pending_pdfs_only_follow_pushed_orders_and_never_drop() {
        let pdf = |id: &str| Pdf {
            id: id.into(),
            name: format!("{id}.pdf"),
            outbound: String::new(),
        };
        let event = |key: &str, created: i64, ready: bool, pdfs: Vec<Pdf>| Event {
            key: key.into(),
            created,
            ready,
            digest: String::new(),
            sequences: Vec::new(),
            pdfs,
        };
        let events = [
            event("a", 1000, true, vec![pdf("1")]),
            event("b", 900, true, vec![pdf("2")]),
            event("c", 1100, false, vec![pdf("3")]),
        ];
        let mut state = Delivery::default();
        state.want.insert("a".into(), 1000);
        state.want.insert("c".into(), 1100);
        watch_pdfs(&mut state, &events, 1200);
        assert!(state.pdfs.contains_key("1"));
        assert!(!state.pdfs.contains_key("2"), "没推过文本的单不排纸单");
        assert!(state.pdfs.contains_key("3"), "明细还没就绪也照样排队");

        state.pdf_done.insert("1".into(), 1200);
        state.pdfs.remove("1");
        watch_pdfs(&mut state, &events, 1210);
        assert!(!state.pdfs.contains_key("1"));
        assert!(state.pdfs.contains_key("3"));

        // 一周之后不再等新纸单出现，但已经排进队列的不受影响。
        state.want.clear();
        state.want.insert("a".into(), 1000);
        watch_pdfs(&mut state, &events, 1000 + PDF_KEEP + 1);
        assert!(state.want.is_empty());
        assert!(state.pdfs.contains_key("3"));
    }

    #[test]
    fn delivery_chunks_count_delivery_notes() {
        let parts = vec![
            "看板件配送单｜物产 · 需发货\n配送编号 A".to_string(),
            "看板件配送单｜物产 · 需发货\n配送编号 B".to_string(),
        ];
        let chunks = sequence_chunks(&parts, 30);
        assert!(chunks.len() > 1);
        assert!(chunks.last().unwrap().ends_with("共 2 张配送单"));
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
