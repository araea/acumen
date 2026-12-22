//! 推送状态：分别记录每个群在实时线与定时线已推送的条目，并维护实时待发队列。
//!
//! 状态落盘到 `data/ai_news/state.json`，进程重启后仍然生效；
//! 超过保留期的记录会在每次写入时清理，文件不会无限增长。
//!
//! 去重有两层：**条目**按 id（同一篇不会推两遍），**事件**按标题与摘要的相似度
//! （同一件事的另一家报道不会再推，见 [`super::cluster`]）。后一层要拿新条目跟
//! 已经推过的比，所以已推条目会连标题带摘要留 36 小时，过了窗口只剩 id。
//!
//! 实时快报与定时精选共享「已送达」口径：同一事件被实时线发过之后，速递不会再把它
//! 重复发一遍（2026-12 实测一周 123 条速递里 111 条与实时快报重合）。两份记录仍分开
//! 存放以便迁移历史状态，但查重与事件指纹都取两边并集。

use super::api::{Item, ReportKind};
use super::cluster::{self, Cluster, Fingerprint};
use super::render::Rendered;
use crate::storage::JsonState;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

use super::LOG_TARGET;

const STATE_FILE: &str = "state.json";
const EXTRACTION_RETAIN_DAYS: i64 = 30;
// 引用驱动里由插件自己存对应关系的只剩这一处，30 天是它的口径。

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeenEntry {
    /// 条目去重键（见 `api::Item::dedupe_key`）
    pub key: String,
    /// 推送时的 Unix 时间戳（秒）
    pub ts: i64,
    /// 推送时的标题与摘要，用来认出同一事件的后续报道。只留 [`cluster::WINDOW_SECONDS`]
    /// 之内的，更早的清成 `None`，状态文件不随天数膨胀。旧版落盘的记录没有这两项，
    /// 只能按 id 去重，等它们滑出窗口也就无所谓了。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

impl SeenEntry {
    fn new(key: String, item: Option<&Item>, ts: i64) -> Self {
        Self {
            key,
            ts,
            title: item.and_then(|i| i.title.clone()),
            summary: item.and_then(|i| i.summary.clone()),
        }
    }

    /// 还在事件窗口内、且留着文字的记录才有指纹
    fn fingerprint(&self, now: i64) -> Option<Fingerprint> {
        if now - self.ts > cluster::WINDOW_SECONDS {
            return None;
        }
        let title = self.title.as_deref()?;
        Some(Fingerprint::new(title, self.summary.as_deref().unwrap_or_default()))
    }
}

/// 一个待发事件：代表报道 + 已并进来的同事件报道
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingEntry {
    /// 代表报道的去重键
    pub key: String,
    /// 代表报道
    pub item: Item,
    /// 事件在官网时间轴上的最新时刻，用于保鲜淘汰和按时间顺序出队
    pub discovered_ts: i64,
    /// 并进来的其它报道；旧版落盘的队列没有这一项
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<Item>,
}

impl PendingEntry {
    fn cluster(&self) -> Cluster {
        Cluster {
            lead: self.item.clone(),
            also: self.also.clone(),
        }
    }

    fn holds(&self, key: &str) -> bool {
        self.key == key || self.also.iter().any(|i| i.dedupe_key().as_deref() == Some(key))
    }

    /// 并入一条同事件的报道。比代表更早报出的会顶替它，队列里的身份跟着换
    fn absorb(&mut self, item: Item, ts: i64) {
        let mut cluster = self.cluster();
        cluster.absorb(item);
        self.key = cluster.lead.dedupe_key().unwrap_or_else(|| self.key.clone());
        self.item = cluster.lead;
        self.also = cluster.also;
        self.discovered_ts = self.discovered_ts.max(ts);
    }

    /// 把另一个待发事件整个并进来（新到的一条同时像两个事件，说明它们是一件事）
    fn merge(&mut self, other: PendingEntry) {
        let ts = other.discovered_ts;
        for member in std::iter::once(other.item).chain(other.also) {
            self.absorb(member, ts);
        }
    }

    /// 与这个事件里任何一条像、且时间相近
    fn similarity_to(&self, print: &Fingerprint, ts: Option<i64>) -> Option<f64> {
        std::iter::once(&self.item)
            .chain(self.also.iter())
            .filter(|member| cluster::within_window(ts, member.timeline_ts()))
            .map(|member| print.similarity(&Fingerprint::of(member)))
            .filter(|s| *s >= cluster::SAME_EVENT)
            .max_by(f64::total_cmp)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupState {
    /// 实时快报去重记录。`seen` 是升级前实时/定时共用字段的兼容别名。
    #[serde(default, alias = "seen")]
    pub realtime_seen: Vec<SeenEntry>,
    /// 定时精选去重记录；与实时线分离，确保精选内容仍能按时形成回顾。
    #[serde(default)]
    pub brief_seen: Vec<SeenEntry>,
    /// 各刊期已推送过的最新一期的期号（`daily` → `2026-10-18`，`weekly` → `2026-W41`……），
    /// 防止同一期重复推送
    #[serde(default)]
    pub last_reports: HashMap<String, String>,
    /// 实时推送的基线时间（Unix 秒）：只有收录时间晚于它的资讯才会被实时推送。
    ///
    /// 第一次轮询到本群时建立，之后不再变动——没有它，新装机器或刚开启推送的群
    /// 会把时间窗内的存量资讯当成「新消息」一次性倒出来。
    #[serde(default)]
    pub realtime_since: Option<i64>,
    /// 最近若干次实时推送的时间戳（Unix 秒），用于每小时频次上限；只保留最近一小时
    #[serde(default)]
    pub realtime_pushes: Vec<i64>,
    /// 已抓到但因单次条数、频次上限或发送失败尚未送达的实时资讯
    #[serde(default)]
    pub realtime_pending: Vec<PendingEntry>,
}

/// 一张已发送资讯卡片对应的可提取文本。消息 ID 与会话 ID 共同定位，避免
/// 不同实现端的局部消息 ID 碰撞。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionRecord {
    #[serde(deserialize_with = "string_or_number")]
    pub target_id: String,
    #[serde(deserialize_with = "string_or_number")]
    pub message_id: String,
    pub created_ts: i64,
    pub rendered: Rendered,
    /// 已经按卡片序号提取过的下标（0-based），避免同一内容被反复提取
    #[serde(default)]
    pub extracted: Vec<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub groups: HashMap<String, GroupState>,
    #[serde(default)]
    pub extractions: Vec<ExtractionRecord>,
}

/// 标识符在旧版本里是整数，现在是字符串；两种都认，免得一次协议升级把整份状态判成损坏
fn string_or_number<'de, D>(de: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    match serde_json::Value::deserialize(de)? {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        other => Err(serde::de::Error::custom(format!("期望字符串或整数，得到 {other}"))),
    }
}

static STORE: JsonState<State> =
    JsonState::with_parser(LOG_TARGET, "ai_news", STATE_FILE, "去重状态", parse_state);

/// 宽容地读状态：坏的只丢坏的那一条。
///
/// 2026-09-27 一次协议升级把标识符从整数改成字符串，一条旧的提取记录读不进来，
/// 整份状态被判成损坏、连 7 天的去重记录一起清空，第二天的精选速递把前一天
/// 实时推过的内容又推了一遍。现在按群、按提取记录逐条读，读不进的记一行日志、
/// 跳过，其余照常。
fn parse_state(content: &str) -> Result<State, serde_json::Error> {
    let raw: serde_json::Value = serde_json::from_str(content)?;
    let mut state = State::default();
    let (mut skipped_groups, mut skipped_records) = (0usize, 0usize);

    if let Some(groups) = raw.get("groups").and_then(|g| g.as_object()) {
        for (group_id, value) in groups {
            let mut group: GroupState = match serde_json::from_value(value.clone()) {
                Ok(group) => group,
                Err(e) => {
                    skipped_groups += 1;
                    warn!(target: LOG_TARGET, "去重状态里 {} 这一项读不进（{}），已跳过。", group_id, e);
                    continue;
                }
            };
            // 旧版只有一份 `seen`。首次升级时把它同时作为两条线的历史基线，既完成
            // 去重域拆分，也不会让进程重启后立刻重发最近几天的内容。
            if value.get("brief_seen").is_none() {
                group.brief_seen = group.realtime_seen.clone();
            }
            state.groups.insert(group_id.clone(), group);
        }
    }
    if let Some(records) = raw.get("extractions").and_then(|e| e.as_array()) {
        for value in records {
            match serde_json::from_value::<ExtractionRecord>(value.clone()) {
                Ok(record) => state.extractions.push(record),
                Err(e) => {
                    skipped_records += 1;
                    debug!(target: LOG_TARGET, "一条提取记录读不进（{}），已跳过。", e);
                }
            }
        }
    }
    if skipped_groups + skipped_records > 0 {
        warn!(
            target: LOG_TARGET,
            "去重状态部分读入：跳过 {} 个群、{} 条提取记录。", skipped_groups, skipped_records
        );
    }
    Ok(state)
}

/// 预加载状态文件（插件初始化时调用，避免首次推送时才读盘）
pub async fn preload() {
    STORE.preload().await;
}

/// 挑出该群尚未在定时精选中推送过的条目（顺带清理过期记录）。
///
/// 「没推过」有两层：id 没记过；`fold` 打开时，这件事的别家报道也没推过。
/// 标记已推送是 [`mark_brief_seen`] 的职责——只有真正发出去了才记，
/// 否则条目数未达阈值或发送失败时就再也不会补推了。
pub async fn unseen_brief(
    group_id: String,
    items: Vec<(String, Item)>,
    retain_days: i64,
    fold: bool,
) -> Vec<(String, Item)> {
    let now = Utc::now().timestamp();
    let cutoff = now - retain_days.max(1) * 86_400;

    STORE
        .update(move |state| {
            let entry = state.groups.entry(group_id.clone()).or_default();
            unseen_brief_in(entry, items, cutoff, now, fold)
        })
        .await
}

/// 纯逻辑：从群状态里挑出两条线都没推过的新条目
fn unseen_brief_in(
    entry: &mut GroupState,
    items: Vec<(String, Item)>,
    cutoff: i64,
    now: i64,
    fold: bool,
) -> (Vec<(String, Item)>, bool) {
    let before_brief = entry.brief_seen.len();
    let before_realtime = entry.realtime_seen.len();
    entry.brief_seen.retain(|s| s.ts >= cutoff);
    entry.realtime_seen.retain(|s| s.ts >= cutoff);
    let mut trimmed = forget_old_text(&mut entry.brief_seen, now);
    trimmed |= forget_old_text(&mut entry.realtime_seen, now);
    let known = combined_prints(entry, now);

    let unseen = items
        .into_iter()
        .filter(|(key, _)| !already_seen(entry, key))
        .filter(|(_, item)| !fold || !covered(&known, item))
        .collect();
    (
        unseen,
        trimmed
            || before_brief != entry.brief_seen.len()
            || before_realtime != entry.realtime_seen.len(),
    )
}

/// 记录这些条目已经通过定时精选推送给该群（折进事件里的报道也算送到了）。
pub async fn mark_brief_seen(group_id: String, sent: Vec<(String, Item)>) {
    let now = Utc::now().timestamp();
    STORE.with(move |state| {
        let entry = state.groups.entry(group_id.clone()).or_default();
        remember(&mut entry.brief_seen, sent, now);
    })
    .await;
}

/// 把条目计入去重表（已在表内的不重复记），连标题摘要一起留着供事件比对
fn remember(history: &mut Vec<SeenEntry>, sent: Vec<(String, Item)>, now: i64) {
    for (key, item) in sent {
        if history.iter().any(|s| s.key == key) {
            continue;
        }
        history.push(SeenEntry::new(key, Some(&item), now));
    }
}

/// 给升级前落盘、没带文字的已推记录补上标题与摘要。
///
/// 事件比对靠已推条目的文字；升级前推过的那些只有 id，若不补，刚推完的一件事的
/// 后续报道在头 36 小时里认不出来。接口的 24 小时窗口里多半还留着它们，
/// 按 id 对上就能补，补一次以后不再有这件事。
pub async fn backfill_text(group_id: String, items: &[Item]) {
    let now = Utc::now().timestamp();
    STORE.update(move |state| {
        let Some(entry) = state.groups.get_mut(&group_id) else {
            return ((), false);
        };
        let filled = fill_missing_text(&mut entry.realtime_seen, items, now)
            + fill_missing_text(&mut entry.brief_seen, items, now);
        ((), filled > 0)
    })
    .await;
}

fn fill_missing_text(history: &mut [SeenEntry], items: &[Item], now: i64) -> usize {
    let mut filled = 0;
    for seen in history
        .iter_mut()
        .filter(|s| s.title.is_none() && now - s.ts <= cluster::WINDOW_SECONDS)
    {
        if let Some(item) = items
            .iter()
            .find(|item| item.dedupe_key().as_deref() == Some(seen.key.as_str()))
        {
            if item.title.is_none() && item.summary == seen.summary { continue; }
            seen.title = item.title.clone();
            seen.summary = item.summary.clone();
            filled += 1;
        }
    }
    filled
}

/// 事件窗口之外的记录只留 id，把标题与摘要丢掉
fn forget_old_text(history: &mut [SeenEntry], now: i64) -> bool {
    let mut changed = false;
    for entry in history.iter_mut() {
        if now - entry.ts > cluster::WINDOW_SECONDS {
            changed |= entry.title.is_some() || entry.summary.is_some();
            entry.title = None;
            entry.summary = None;
        }
    }
    changed
}

fn recent_prints(history: &[SeenEntry], now: i64) -> Vec<Fingerprint> {
    history.iter().filter_map(|s| s.fingerprint(now)).collect()
}

/// 两条推送线合起来的已推事件指纹：实时发过的事件不再被速递重复
fn combined_prints(entry: &GroupState, now: i64) -> Vec<Fingerprint> {
    let mut prints = recent_prints(&entry.brief_seen, now);
    prints.extend(recent_prints(&entry.realtime_seen, now));
    prints
}

/// 两条线是否已经送过这条（按条目 id）
fn already_seen(entry: &GroupState, key: &str) -> bool {
    entry.brief_seen.iter().any(|s| s.key == key)
        || entry.realtime_seen.iter().any(|s| s.key == key)
}

/// 这件事的别家报道是不是已经推过了
fn covered(known: &[Fingerprint], item: &Item) -> bool {
    let print = Fingerprint::of(item);
    known.iter().any(|seen| print.same_event(seen))
}

/// 某个群的实时推送状态（一次加锁取齐，避免逐项读写反复落盘）
#[derive(Debug, Clone, Copy)]
pub struct RealtimeStatus {
    /// 实时推送基线：只推收录时间晚于它的资讯
    pub since: i64,
    /// 本次调用刚刚建立基线——说明这是该群的第一轮，只对齐时间线，不推送
    pub just_primed: bool,
    /// 最近一小时内已经实时推送过几次
    pub pushes_last_hour: u32,
}

/// 读取该群的实时推送状态；首次调用会以当前时刻建立基线
pub async fn realtime_status(group_id: String) -> RealtimeStatus {
    let now = Utc::now().timestamp();
    STORE.update(move |state| {
        let entry = state.groups.entry(group_id.clone()).or_default();
        let before = entry.realtime_pushes.len();
        entry.realtime_pushes.retain(|ts| *ts > now - 3_600);

        let just_primed = entry.realtime_since.is_none();
        let since = *entry.realtime_since.get_or_insert(now);

        let status = RealtimeStatus {
            since,
            just_primed,
            pushes_last_hour: entry.realtime_pushes.len() as u32,
        };
        (status, just_primed || before != entry.realtime_pushes.len())
    })
    .await
}

/// 记录一次实时推送：条目计入去重，同时留下一个时间戳供频次上限统计
pub async fn mark_realtime_sent(group_id: String, sent: Vec<Cluster>) {
    let now = Utc::now().timestamp();
    STORE.with(move |state| {
        let entry = state.groups.entry(group_id.clone()).or_default();
        let members: Vec<(String, Item)> = sent
            .into_iter()
            .flat_map(|c| std::iter::once(c.lead).chain(c.also))
            .filter_map(|item| Some((item.dedupe_key()?, item)))
            .collect();
        let keys: HashSet<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
        entry
            .realtime_pending
            .retain(|pending| !keys.contains(pending.key.as_str()));
        remember(&mut entry.realtime_seen, members, now);
        entry.realtime_pushes.push(now);
    })
    .await;
}

/// 入队的结果：新排进去几个事件，又有几条报道并进了已有事件或已推事件
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Enqueued {
    pub added: usize,
    pub folded: usize,
}

/// 把新抓到的实时资讯并入持久队列；已发送或已在队列中的条目不会重复加入。
///
/// `fold` 打开时，还会认出「同一件事的另一家报道」：并进还没发的那个事件里
/// （发出去时卡片写「另有 N 家信源报道」），或者——这件事已经推过了——直接记为
/// 已送达，不再打扰。
pub async fn enqueue_realtime(
    group_id: String,
    items: Vec<(String, Item, i64)>,
    retain_days: i64,
    fold: bool,
) -> Enqueued {
    let now = Utc::now().timestamp();
    let cutoff = now - retain_days.max(1) * 86_400;
    STORE.update(move |state| {
        let entry = state.groups.entry(group_id.clone()).or_default();
        enqueue_pending(entry, items, cutoff, now, fold)
    })
    .await
}

fn enqueue_pending(
    entry: &mut GroupState,
    mut items: Vec<(String, Item, i64)>,
    seen_cutoff: i64,
    now: i64,
    fold: bool,
) -> (Enqueued, bool) {
    let before_realtime = entry.realtime_seen.len();
    let before_brief = entry.brief_seen.len();
    entry
        .realtime_seen
        .retain(|seen| seen.ts >= seen_cutoff);
    entry.brief_seen.retain(|seen| seen.ts >= seen_cutoff);
    let mut trimmed = forget_old_text(&mut entry.realtime_seen, now);
    trimmed |= forget_old_text(&mut entry.brief_seen, now);
    let delivered = combined_prints(entry, now);

    // 先报出的先入队：同一批里的几家报道，最早的那条自然成为事件的代表
    items.sort_by_key(|(_, item, ts)| (item.first_reported_ts().unwrap_or(*ts), *ts));

    let mut out = Enqueued::default();
    for (key, item, ts) in items {
        if already_seen(entry, &key)
            || entry.realtime_pending.iter().any(|pending| pending.holds(&key))
        {
            continue;
        }

        if fold {
            let print = Fingerprint::of(&item);
            let item_ts = item.timeline_ts();

            let hits: Vec<(usize, f64)> = entry
                .realtime_pending
                .iter()
                .enumerate()
                .filter_map(|(at, pending)| Some((at, pending.similarity_to(&print, item_ts)?)))
                .collect();
            if let Some(&(best, _)) = hits.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
                // 同时像好几个事件：它把它们接成了一件事（同一发布会各家写法差得远时常见），
                // 全部并进最像的那个
                let main = entry.realtime_pending[best].key.clone();
                let mut bridged = Vec::new();
                let mut others: Vec<usize> =
                    hits.iter().map(|&(at, _)| at).filter(|&at| at != best).collect();
                others.sort_unstable_by(|a, b| b.cmp(a));
                for at in others {
                    bridged.push(entry.realtime_pending.remove(at));
                }
                if let Some(target) = entry.realtime_pending.iter_mut().find(|p| p.key == main) {
                    target.absorb(item, ts);
                    for other in bridged {
                        target.merge(other);
                    }
                }
                out.folded += 1;
                continue;
            }
            if delivered.iter().any(|seen| print.same_event(seen)) {
                remember(&mut entry.realtime_seen, vec![(key, item)], now);
                out.folded += 1;
                continue;
            }
        }

        entry.realtime_pending.push(PendingEntry {
            key,
            item,
            discovered_ts: ts,
            also: Vec::new(),
        });
        out.added += 1;
    }
    let changed = trimmed
        || before_realtime != entry.realtime_seen.len()
        || before_brief != entry.brief_seen.len();
    if out.added + out.folded > 0 || !entry.realtime_pending.is_sorted_by_key(|p| p.discovered_ts) {
        entry.realtime_pending.sort_by_key(|pending| pending.discovered_ts);
        return (out, true);
    }
    (out, changed)
}

/// 查看下一批待发事件。过期条目以及已被定时档送达的条目会在这里淘汰。
///
/// `since_floor` 是调用方给的额外下限（通常是一段静默时段的结束时刻）：
/// 夜里没送出去的条目已经在静默里过期，不跟着早晨那一轮补发。
pub async fn realtime_pending(
    group_id: String,
    max_items: usize,
    max_age_minutes: i64,
    since_floor: i64,
) -> Vec<Cluster> {
    let cutoff = (Utc::now().timestamp() - max_age_minutes.max(1) * 60).max(since_floor);
    STORE.update(move |state| {
        let Some(entry) = state.groups.get_mut(&group_id) else { return (Vec::new(), false) };
        let before = entry.realtime_pending.len();
        let batch = next_pending(entry, max_items, cutoff);
        (batch, before != entry.realtime_pending.len())
    })
    .await
}

pub async fn realtime_pending_count(group_id: String, max_age_minutes: i64) -> usize {
    let cutoff = Utc::now().timestamp() - max_age_minutes.max(1) * 60;
    STORE.update(move |state| {
        state
            .groups
            .get_mut(&group_id)
            .map_or((0, false), |entry| {
                let before = entry.realtime_pending.len();
                prune_pending(entry, cutoff);
                let count = entry.realtime_pending.len();
                (count, before != count)
            })
    })
    .await
}

fn next_pending(entry: &mut GroupState, max_items: usize, freshness_cutoff: i64) -> Vec<Cluster> {
    prune_pending(entry, freshness_cutoff);
    entry
        .realtime_pending
        .iter()
        .take(max_items.max(1))
        .map(PendingEntry::cluster)
        .collect()
}

fn prune_pending(entry: &mut GroupState, freshness_cutoff: i64) {
    if entry.realtime_pending.is_empty() { return; }
    let seen: HashSet<&str> = entry
        .realtime_seen
        .iter()
        .map(|seen| seen.key.as_str())
        .collect();
    entry.realtime_pending.retain(|pending| {
        pending.discovered_ts >= freshness_cutoff && !seen.contains(pending.key.as_str())
    });
}

/// 把实时基线对齐到当前时刻，并清空旧频次窗口。
///
/// 群暂停实时快报后重新开启时调用，确保暂停期间积压的条目不会突然集中补发。
pub async fn align_realtime_baseline(group_id: String) {
    let now = Utc::now().timestamp();
    STORE.with(move |state| {
        let entry = state.groups.entry(group_id.clone()).or_default();
        entry.realtime_since = Some(now);
        entry.realtime_pushes.clear();
        entry.realtime_pending.clear();
    })
    .await;
}

/// 该群是否已经推送过这一期日报、周报或月报
pub async fn has_pushed_report(group_id: String, kind: ReportKind, key: &str) -> bool {
    let key = key.to_string();
    STORE.read(move |state| {
        state
            .groups
            .get(&group_id)
            .and_then(|g| g.last_reports.get(kind.state_key()))
            .is_some_and(|last| *last == key)
    })
    .await
}

/// 记录该群已推送的期号
pub async fn mark_report(group_id: String, kind: ReportKind, key: &str) {
    let key = key.to_string();
    STORE.with(move |state| {
        let entry = state.groups.entry(group_id.clone()).or_default();
        entry.last_reports.insert(kind.state_key().to_string(), key);
    })
    .await;
}

/// 清空某个群的去重记录（用于 `/ai推送重置`，便于重新推送一遍）
pub async fn reset_group(group_id: String) {
    STORE.with(move |state| {
        state.groups.remove(&group_id);
    })
    .await;
}

/// 保存图片消息与其文本/链接的映射，供用户稍后引用图片提取。
pub async fn remember_extraction(target_id: String, message_id: String, rendered: Rendered) {
    let now = Utc::now().timestamp();
    let cutoff = now - EXTRACTION_RETAIN_DAYS * 86_400;
    STORE.with(move |state| {
        state.extractions.retain(|record| {
            record.created_ts >= cutoff
                && !(record.target_id == target_id && record.message_id == message_id)
        });
        state.extractions.push(ExtractionRecord {
            target_id,
            message_id,
            created_ts: now,
            rendered,
            extracted: Vec::new(),
        });
    })
    .await;
}

/// 读取被引用卡片的可提取内容。超过 30 天的映射会顺手清理。
pub async fn extraction(target_id: String, message_id: &str) -> Option<Rendered> {
    let message_id = message_id.to_string();
    let cutoff = Utc::now().timestamp() - EXTRACTION_RETAIN_DAYS * 86_400;
    STORE.update(move |state| {
        let before = state.extractions.len();
        state
            .extractions
            .retain(|record| record.created_ts >= cutoff);
        let rendered = state
            .extractions
            .iter()
            .find(|record| record.target_id == target_id && record.message_id == message_id)
            .map(|record| record.rendered.clone());
        (rendered, before != state.extractions.len())
    })
    .await
}

/// 一次「引用卡片 + 直接回复序号」的原子提取结果。
#[derive(Debug)]
pub enum ExtractionOutcome {
    /// 卡片存在，返回 (完整渲染, 本次新提取的 0-based 下标)
    Ready(Rendered, Vec<usize>),
    /// 未找到这张卡片的提取记录（可能已过期）
    Missing,
    /// 请求的条目此前均已提取过
    AlreadyExtracted,
}

/// 原子地挑选并标记一批条目为已提取，避免同一内容被反复提取。
///
/// `wanted` 为 0-based 下标。已在 `extracted` 中的条目会被跳过，
/// 只返回仍可提取的下标，并把它们并入已提取集合；全部被跳过时返回
/// [`ExtractionOutcome::AlreadyExtracted`]。
pub async fn extract_entries(
    target_id: String,
    message_id: &str,
    wanted: &[usize],
) -> ExtractionOutcome {
    let message_id = message_id.to_string();
    let wanted: BTreeSet<usize> = wanted.iter().copied().collect();
    let cutoff = Utc::now().timestamp() - EXTRACTION_RETAIN_DAYS * 86_400;
    STORE.update(move |state| {
        let before = state.extractions.len();
        let result = apply_extraction(state, target_id, &message_id, &wanted, cutoff);
        let changed = before != state.extractions.len() || matches!(result, ExtractionOutcome::Ready(..));
        (result, changed)
    })
        .await
}

/// `extract_entries` 的纯逻辑部分，便于测试；不触碰全局状态与磁盘。
fn apply_extraction(
    state: &mut State,
    target_id: String,
    message_id: &str,
    wanted: &BTreeSet<usize>,
    cutoff: i64,
) -> ExtractionOutcome {
    state.extractions.retain(|record| record.created_ts >= cutoff);
    let Some(record) = state
        .extractions
        .iter_mut()
        .find(|record| record.target_id == target_id && record.message_id == message_id)
    else {
        return ExtractionOutcome::Missing;
    };

    let already: HashSet<usize> = record.extracted.iter().copied().collect();
    let fresh: Vec<usize> = wanted
        .iter()
        .copied()
        .filter(|index| !already.contains(index))
        .collect();
    if fresh.is_empty() {
        return ExtractionOutcome::AlreadyExtracted;
    }

    record.extracted.extend(wanted.iter().copied());
    record.extracted.sort_unstable();
    record.extracted.dedup();

    ExtractionOutcome::Ready(record.rendered.clone(), fresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, title: &str) -> Item {
        Item {
            id: Some(id.to_string()),
            title: Some(title.to_string()),
            summary: None,
            ..Default::default()
        }
    }

    #[test]
    fn brief_skips_items_already_sent_by_realtime() {
        let now = Utc::now().timestamp();
        let mut entry = GroupState::default();
        entry.realtime_seen.push(SeenEntry::new(
            "id:a".into(),
            Some(&item("a", "OpenAI 发布新模型 GPT-X")),
            now,
        ));
        let (unseen, _changed) = unseen_brief_in(
            &mut entry,
            vec![
                ("id:a".into(), item("a", "OpenAI 发布新模型 GPT-X")),
                ("id:b".into(), item("b", "Anthropic 发布新模型 Claude Y")),
            ],
            now - 7 * 86_400,
            now,
            true,
        );
        assert_eq!(unseen.len(), 1);
        assert_eq!(unseen[0].0, "id:b");
    }

    #[test]
    fn brief_folds_events_sent_by_realtime() {
        let now = Utc::now().timestamp();
        let mut entry = GroupState::default();
        entry.realtime_seen.push(SeenEntry::new(
            "id:a".into(),
            Some(&item("a", "OpenAI 发布新模型 GPT-X，支持超长上下文")),
            now,
        ));
        let (unseen, _changed) = unseen_brief_in(
            &mut entry,
            vec![(
                "id:b".into(),
                item("b", "OpenAI 发布新模型 GPT-X：支持超长上下文与更低价格"),
            )],
            now - 7 * 86_400,
            now,
            true,
        );
        assert!(unseen.is_empty(), "实时线发过的事件在速递里不再重复");
    }

    #[test]
    fn realtime_skips_items_already_sent_by_brief() {
        let now = Utc::now().timestamp();
        let mut entry = GroupState::default();
        entry.brief_seen.push(SeenEntry::new(
            "id:c".into(),
            Some(&item("c", "Google 发布 Gemini Z")),
            now,
        ));
        let (out, _changed) = enqueue_pending(
            &mut entry,
            vec![("id:c".into(), item("c", "Google 发布 Gemini Z"), now)],
            now - 7 * 86_400,
            now,
            true,
        );
        assert_eq!(out, Enqueued::default());
        assert!(entry.realtime_pending.is_empty());
    }
}

