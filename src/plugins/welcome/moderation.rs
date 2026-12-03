//! 欢迎留档的人工复核。编号/复核凭据只绑定当时看到的成员和留档版本；执行时逐人重新查证。

use super::{
    Config,
    records::{self, Record, Review, Speech},
};
use crate::adapters::satori::{self, LockedWriter};
use crate::db::activity;
use crate::event::{Context, EventType};
use crate::plugins::{
    get_config_or_default,
    lurker::{
        self, GroupActivity,
        judge::Role,
        purge::{self, Fate, Job, State, Target},
        roster,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use simd_json::derived::ValueObjectAccessAsScalar;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

const REVIEW_TTL: Duration = Duration::from_mins(10);
const CONFIRM_TTL: Duration = Duration::from_mins(2);
const MAX_BATCH: usize = 20;
const CACHE_LIMIT: usize = 128;
const RULE: &str = "留档后未发言 · 人工复核";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Pick {
    pub id: String,
    pub revision: String,
    joined: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Batch {
    pub account: String,
    pub platform: String,
    channel: String,
    picks: Vec<Pick>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Check {
    Ready(i64),
    Spoke,
    Waiting,
    Unknown,
    Absent,
    Rejoined,
    Protected,
}

impl Check {
    pub(super) fn selectable(&self) -> bool {
        matches!(self, Self::Ready(_))
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Ready(_) => "可复核移出",
            Self::Spoke => "已有后续发言",
            Self::Waiting => "观察期未满",
            Self::Unknown => "成员或发言证据不足",
            Self::Absent => "已不在群内",
            Self::Rejoined => "已是另一次入群",
            Self::Protected => "受保护成员",
        }
    }
}

pub(super) struct Policy {
    config: Config,
    me: String,
    keepers: Vec<String>,
    exempt: Vec<String>,
    rule: lurker::judge::Rule,
}

impl Policy {
    pub(super) fn new(ctx: &Context, group: &str) -> Self {
        let lurker = get_config_or_default::<lurker::Config>(ctx);
        Self {
            config: get_config_or_default(ctx),
            me: ctx.bot.self_id(),
            keepers: crate::access::admin_ids(ctx),
            exempt: roster::exempt_for(&lurker, group),
            rule: roster::rule_for(&lurker, group),
        }
    }

    pub(super) fn available(
        &self,
        ctx: &Context,
        group: &str,
        channel: Option<&str>,
    ) -> Result<(), String> {
        if !self.config.enabled {
            return Err("入群欢迎已关闭；留档仅可查看。".into());
        }
        if !ctx.group_allowed(group)
            || !ctx.scope_allows("welcome", std::iter::once(group).chain(channel))
        {
            return Err("本群不在入群欢迎的生效范围内；留档仅可查看。".into());
        }
        Ok(())
    }

    pub(super) fn can_kick(&self, activity: &GroupActivity) -> bool {
        activity
            .member(&self.me)
            .is_some_and(|member| member.role != Role::Member)
    }

    pub(super) fn check(
        &self,
        record: &Record,
        activity: Option<&GroupActivity>,
        speech: Speech,
    ) -> Check {
        let Some(activity) = activity else {
            return Check::Unknown;
        };
        let now = super::now();
        self.check_member(record, activity.member(&record.user_id), speech, now)
    }

    fn check_member(
        &self,
        record: &Record,
        member: Option<&lurker::judge::Member>,
        speech: Speech,
        now: i64,
    ) -> Check {
        let Some(member) = member else {
            return Check::Absent;
        };
        if member.joined > record.failed_at
            || (record.joined_at > 0 && member.joined > record.joined_at)
        {
            return Check::Rejoined;
        }
        if member.role != Role::Member
            || member.id == self.me
            || self.keepers.contains(&member.id)
            || self.exempt.contains(&member.id)
            || (self.rule.protect_titled && !member.title.trim().is_empty())
            || (self.rule.protect_level > 0 && member.level >= self.rule.protect_level)
        {
            return Check::Protected;
        }
        if super::spoke_since(&self.me, &record.group, &member.id, record.failed_at)
            || member
                .spoke
                .is_some_and(|at| at > record.failed_at && at <= now)
            || matches!(speech, Speech::Spoke(_) | Speech::SpokeOn(_))
        {
            return Check::Spoke;
        }
        if now.saturating_sub(record.failed_at)
            < i64::from(self.config.verify.record_review_hours) * 3600
        {
            return Check::Waiting;
        }
        if !member.known_role || member.joined <= 0 || speech != Speech::Silent {
            return Check::Unknown;
        }
        Check::Ready(member.joined)
    }
}

pub(super) fn channel<'a>(ctx: &'a Context, group: &str) -> Option<&'a str> {
    match &ctx.event {
        EventType::Satori(raw) if raw.get_str("group_id") == Some(group) => {
            raw.get_str("channel_id").filter(|id| !id.is_empty())
        }
        _ => None,
    }
}

pub(crate) fn link(
    base: &Context,
    account: &str,
    platform: &str,
) -> Result<(Context, LockedWriter), String> {
    let (bot, writer) = satori::logins()
        .into_iter()
        .find(|(bot, _)| bot.self_id() == account && bot.platform == platform)
        .ok_or("留档对应的账号未连接，请连上后刷新复核。")?;
    let mut ctx = base.clone();
    ctx.bot = bot;
    Ok((ctx, writer))
}

pub(crate) async fn recheck(
    ctx: &Context,
    writer: &LockedWriter,
    group: &str,
    batch: &Batch,
    operator: &str,
    id: &str,
) -> Result<Option<(Fate, String)>, String> {
    if ctx.bot.self_id() != batch.account || ctx.bot.platform != batch.platform {
        return Err("登录账号已变化，停止本批。".into());
    }
    let policy = Policy::new(ctx, group);
    let scope = Some(batch.channel.as_str()).filter(|s| !s.is_empty());
    policy.available(ctx, group, scope)?;
    let Some(pick) = batch.picks.iter().find(|pick| pick.id == id) else {
        return Ok(Some(obsolete()));
    };
    let still_current = |record: &Record| record.matches_pick(pick);
    let current = || records::list(&policy.config, &batch.account, group);
    let Some(record) = current().await.into_iter().find(still_current) else {
        return Ok(Some(obsolete()));
    };
    let user = [(id, record.failed_at)];
    let (local, activity) = tokio::join!(
        activity::last_messages(&ctx.db, group, &user, super::now()),
        GroupActivity::load_bound(ctx, writer, group, &policy.rule, false),
    );
    let activity = activity?;
    let local = local.map_err(|error| format!("无法核实留档后的发言，已停止：{error}"))?;
    // 请求名单期间，账号权限、豁免、范围或留档可能刚刚发生变化。
    let latest = Policy::new(ctx, group);
    latest.available(ctx, group, scope)?;
    if !latest.can_kick(&activity) {
        return Err("登录账号已不是本群群主或管理员。".into());
    }
    if !operator.is_empty()
        && operator != latest.me
        && !latest.keepers.iter().any(|id| id == operator)
        && !activity
            .member(operator)
            .is_some_and(|member| member.role != Role::Member)
    {
        return Err("确认者已无本群管理权限。".into());
    }
    if super::still_pending(&batch.account, group, id).await
        || !records::list(&latest.config, &batch.account, group)
            .await
            .iter()
            .any(still_current)
    {
        return Ok(Some(obsolete()));
    }
    let speech =
        activity
            .member_times(id, record.failed_at)
            .map_or(Speech::Unknown, |(platform, day)| {
                records::speech_after(record.failed_at, local.get(id).copied(), platform, day)
            });
    let check = latest.check(&record, Some(&activity), speech);
    Ok(match check {
        Check::Ready(joined) if pick.joined == joined => None,
        Check::Ready(_) => Some((Fate::Skipped, Check::Rejoined.label().into())),
        Check::Spoke => Some((Fate::Spoke, check.label().into())),
        Check::Absent => Some((Fate::Left, check.label().into())),
        _ => Some((Fate::Skipped, check.label().into())),
    })
}

fn obsolete() -> (Fate, String) {
    (Fate::Skipped, "原留档已清除、过期或发生变化".into())
}

pub(crate) async fn forget_reviewed(group: &str, batch: &Batch, cleared: &[String]) {
    let picks: Vec<_> = batch
        .picks
        .iter()
        .filter(|pick| cleared.contains(&pick.id))
        .collect();
    if !picks.is_empty() {
        records::forget_matching(&batch.account, group, &picks).await;
    }
}

#[derive(Clone)]
struct Row {
    no: usize,
    name: String,
    pick: Pick,
}

#[derive(Clone)]
struct Snapshot {
    group: String,
    group_name: String,
    account: String,
    platform: String,
    channel: String,
    total: usize,
    rows: Vec<Row>,
}

fn snapshot(
    ctx: &Context,
    group: &str,
    start: usize,
    total: usize,
    records: &[Record],
    review: &Review,
) -> Snapshot {
    Snapshot {
        group: group.into(),
        group_name: review.group_name.clone(),
        account: ctx.bot.self_id(),
        platform: ctx.bot.platform.clone(),
        channel: channel(ctx, group).unwrap_or_default().into(),
        total,
        rows: records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| {
                if review.blocked.is_some() {
                    return None;
                }
                let Check::Ready(joined) = review.checks.get(&record.user_id)? else {
                    return None;
                };
                Some(Row {
                    no: start + index + 1,
                    name: record.name.clone(),
                    pick: Pick {
                        id: record.user_id.clone(),
                        revision: record.revision(),
                        joined: *joined,
                    },
                })
            })
            .collect(),
    }
}

type ChatKey = (String, String, String, String); // 平台、登录账号、群、发指令的人
fn chat_key(ctx: &Context, group: &str) -> ChatKey {
    (
        ctx.bot.platform.clone(),
        ctx.bot.self_id(),
        group.into(),
        ctx.as_message()
            .map_or_else(String::new, |m| m.user_id().to_owned()),
    )
}

struct Page {
    key: ChatKey,
    message_id: String,
    at: Instant,
    review: Option<Snapshot>,
}

struct Plan {
    key: ChatKey,
    at: Instant,
    review: Snapshot,
}

type Ticket = (String, Instant, Snapshot);
#[derive(Default)]
struct Cache {
    pages: VecDeque<Page>,
    plans: VecDeque<Plan>,
    tickets: VecDeque<Ticket>,
}

fn cache() -> MutexGuard<'static, Cache> {
    static CACHE: std::sync::LazyLock<Mutex<Cache>> = std::sync::LazyLock::new(Default::default);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.pages.retain(|item| item.at.elapsed() < REVIEW_TTL);
    cache.plans.retain(|item| item.at.elapsed() < CONFIRM_TTL);
    cache
        .tickets
        .retain(|(_, instant, _)| instant.elapsed() < REVIEW_TTL);
    cache
}

fn push<T>(queue: &mut VecDeque<T>, item: T) {
    if queue.len() >= CACHE_LIMIT {
        queue.pop_front();
    }
    queue.push_back(item);
}

pub(super) fn page_begin(ctx: &Context, group: &str, message_id: &str) {
    let mut cache = cache();
    let key = chat_key(ctx, group);
    cache.pages.retain(|page| page.key != key);
    push(
        &mut cache.pages,
        Page {
            key,
            message_id: message_id.into(),
            at: Instant::now(),
            review: None,
        },
    );
}

pub(super) fn page_ready(
    ctx: &Context,
    group: &str,
    message_id: &str,
    start: usize,
    total: usize,
    records: &[Record],
    report: &Review,
) {
    let review = snapshot(ctx, group, start, total, records, report);
    let key = chat_key(ctx, group);
    if let Some(page) = cache()
        .pages
        .iter_mut()
        .find(|page| page.key == key && page.message_id == message_id)
    {
        page.at = Instant::now();
        page.review = Some(review);
    }
}

fn limit(ctx: &Context) -> usize {
    MAX_BATCH.min(
        get_config_or_default::<lurker::Config>(ctx)
            .pace
            .max_per_run as usize,
    )
}

fn check_count(ctx: &Context, len: usize) -> Result<(), String> {
    if len == 0 {
        return Err("请先选择至少一位可复核移出的成员。".into());
    }
    let max = limit(ctx);
    if len > max {
        return Err(format!(
            "一批最多 {max} 人，本次选了 {len} 人。请分批操作。"
        ));
    }
    Ok(())
}

pub(super) async fn chat(
    ctx: &Context,
    writer: &LockedWriter,
    group: &str,
    command: &str,
    arg: &str,
    reply_to: &str,
) -> Result<String, String> {
    if ctx.agent_command {
        return Err("留档移出任务只接受管理员亲自发出的群消息。".into());
    }
    let key = chat_key(ctx, group);
    match command {
        "进度" => {
            let (active, last) = jobs(&key.1, &key.0, group).await;
            Ok(active
                .or(last)
                .as_ref()
                .map_or("本群没有验证留档移出任务。".into(), purge::summary))
        }
        "停止移出" => {
            let job = purge::active(group)
                .await
                .filter(|job| belongs(job, &key.1, &key.0))
                .ok_or("本群没有正在进行的验证留档移出任务。")?;
            if !purge::stop_job(group, Some(job.id)).await {
                return Err("任务已结束。".into());
            }
            Ok("已请求停止；正在执行的那一步不能撤销。".into())
        }
        "确认移出" | "取消移出" => {
            if !arg.is_empty() {
                return Err(format!(
                    "请单独发送「{}欢迎 记录 {command}」。",
                    super::first_prefix(ctx)
                ));
            }
            let plan = {
                let mut cache = cache();
                let index = cache
                    .plans
                    .iter()
                    .position(|plan| plan.key == key)
                    .ok_or("没有等待确认的移出操作，或已超过 2 分钟。")?;
                cache.plans.remove(index).unwrap()
            };
            if command == "取消移出" {
                return Ok("已取消，没有移出成员。".into());
            }
            let job = submit(ctx, writer, plan.review, key.3, reply_to.into()).await?;
            Ok(format!(
                "已排队复核 {} 人；通过复核才会逐个移出。发「{}欢迎 记录 进度」查看进度。",
                job.total(),
                super::first_prefix(ctx)
            ))
        }
        _ => {
            let mut cache = cache();
            cache.plans.retain(|plan| plan.key != key);
            let mut review = cache
                .pages
                .iter()
                .find(|page| page.key == key)
                .and_then(|page| page.review.clone())
                .ok_or(
                    "请先发「欢迎 记录 [页码]」查看最新留档，编号仅在本人最近查看的一页内有效。",
                )?;
            if arg.is_empty() {
                return Err("请写本页标有「可复核移出」的编号，如「欢迎 记录 踢 1-3 5」。".into());
            }
            let numbers = crate::selection::picks(arg, review.total)?;
            check_count(ctx, numbers.len())?;
            review.rows.retain(|row| numbers.contains(&(row.no as u32)));
            if review.rows.len() != numbers.len() {
                return Err(
                    "所选编号不全在刚查看的页面里，或包含不可移出的成员。没有创建任务。".into(),
                );
            }
            let roster = review
                .rows
                .iter()
                .map(|row| {
                    let name =
                        crate::storage::truncate_chars(&row.name.replace(['\r', '\n'], " "), 20);
                    format!("#{} {name}（{}）", row.no, row.pick.id)
                })
                .collect::<Vec<_>>()
                .join("\n");
            let text = format!(
                "准备复核移出 {} 人（不加黑名单）：\n{roster}\n执行前逐人再查，已发言或无法核实的人会留下。\n2 分钟内发「{prefix}欢迎 记录 确认移出」执行，或发「{prefix}欢迎 记录 取消移出」。",
                review.rows.len(),
                prefix = super::first_prefix(ctx)
            );
            push(
                &mut cache.plans,
                Plan {
                    key,
                    at: Instant::now(),
                    review,
                },
            );
            Ok(text)
        }
    }
}

async fn submit(
    ctx: &Context,
    writer: &LockedWriter,
    snapshot: Snapshot,
    operator: String,
    reply_to: String,
) -> Result<Job, String> {
    check_count(ctx, snapshot.rows.len())?;
    if ctx.bot.self_id() != snapshot.account || ctx.bot.platform != snapshot.platform {
        return Err("登录账号已变化，请重新复核。".into());
    }
    let group = snapshot.group;
    let policy = Policy::new(ctx, &group);
    policy.available(
        ctx,
        &group,
        Some(snapshot.channel.as_str()).filter(|s| !s.is_empty()),
    )?;
    let existing = records::list(&policy.config, &snapshot.account, &group).await;
    if snapshot
        .rows
        .iter()
        .any(|row| !existing.iter().any(|record| record.matches_pick(&row.pick)))
    {
        return Err("所选成员的留档发生变化，请刷新后重新选择。".into());
    }
    let queue = snapshot
        .rows
        .iter()
        .map(|row| Target {
            id: row.pick.id.clone(),
            name: row.name.clone(),
            no: row.no as u32,
            since: 0,
            kind: roster::Category::Silent,
        })
        .collect();
    let source = if operator.is_empty() {
        "welcome-console"
    } else {
        "welcome-group"
    };
    let job = Job {
        id: purge::next_id(),
        group,
        group_name: snapshot.group_name,
        operator_name: if operator.is_empty() {
            "控制台".into()
        } else {
            operator.clone()
        },
        operator,
        source: source.into(),
        reply_to,
        permanent: false,
        welcome: Some(Batch {
            account: snapshot.account,
            platform: snapshot.platform,
            channel: snapshot.channel,
            picks: snapshot.rows.into_iter().map(|row| row.pick).collect(),
        }),
        rule: RULE.into(),
        created: super::now(),
        queue,
        done: Vec::new(),
        state: State::Running,
        finished: 0,
        note: String::new(),
    };
    purge::submit(ctx, writer, job.clone()).await?;
    info!(target: super::LOG_TARGET, "群 {}：{} 确认复核移出 {} 人（任务 {}）", job.group, job.operator_name, job.total(), job.id);
    Ok(job)
}

fn belongs(job: &Job, account: &str, platform: &str) -> bool {
    job.welcome.as_ref().is_some_and(|batch| {
        batch.account == account && (platform.is_empty() || batch.platform == platform)
    })
}

async fn jobs(account: &str, platform: &str, group: &str) -> (Option<Job>, Option<Job>) {
    purge::recover().await;
    let active = purge::active(group)
        .await
        .filter(|job| belongs(job, account, platform));
    let last = purge::history(Some(group), 40)
        .await
        .into_iter()
        .find(|job| belongs(job, account, platform));
    (active, last)
}

pub(crate) async fn panel_overview(ctx: &Context) -> Value {
    let config = get_config_or_default::<Config>(ctx);
    purge::recover().await;
    let links: BTreeMap<_, _> = satori::logins()
        .into_iter()
        .map(|(bot, _)| (bot.self_id(), bot.platform.clone()))
        .collect();
    let mut groups = BTreeMap::<_, (usize, i64, String, String)>::new();
    for record in records::all(&config).await {
        let entry = groups.entry((record.self_id, record.group)).or_default();
        entry.0 += 1;
        entry.1 = record.failed_at.max(entry.1);
    }
    for job in purge::pending()
        .await
        .into_iter()
        .chain(purge::history(None, 40).await)
    {
        if let Some(batch) = job.welcome {
            let entry = groups.entry((batch.account, job.group)).or_default();
            if entry.2.is_empty() {
                entry.2 = job.group_name;
            }
            if entry.3.is_empty() {
                entry.3 = batch.platform;
            }
            entry.1 = entry.1.max(job.created);
        }
    }
    let mut groups = groups.into_iter().collect::<Vec<_>>();
    groups.sort_by_key(|(_, (_, at, _, _))| std::cmp::Reverse(*at));
    let groups = groups.into_iter().map(|((account, group), (count, _, name, platform))| {
        let connected = links.get(&account);
        let cached = satori::guilds::cached(&account, &group);
        let name = cached.as_ref().map(|guild| guild.name.as_str()).unwrap_or(if name.is_empty() { &group } else { &name });
        json!({ "group": group, "name": name, "account": account, "platform": connected.unwrap_or(&platform), "connected": connected.is_some(), "count": count })
    }).collect::<Vec<_>>();
    json!({"groups": groups, "hours": config.verify.record_review_hours, "days": config.verify.record_days, "max": limit(ctx)})
}

pub(crate) async fn panel_records(
    base: &Context,
    account: &str,
    platform: &str,
    group: &str,
) -> Value {
    let config = get_config_or_default::<Config>(base);
    let records = records::list(&config, account, group).await;
    let linked = link(base, account, platform);
    let mut ticket = None;
    let mut review = None;
    let blocked = match &linked {
        Ok((ctx, writer)) if !records.is_empty() => {
            let report = records::review(ctx, writer, group, &records, &records).await;
            let snapshot = snapshot(ctx, group, 0, records.len(), &records, &report);
            if !snapshot.rows.is_empty() {
                let token = format!("{:032x}", rand::random::<u128>());
                push(
                    &mut cache().tickets,
                    (token.clone(), Instant::now(), snapshot),
                );
                ticket = Some(token);
            }
            let blocked = report.blocked.clone();
            review = Some(report);
            blocked
        }
        Err(error) if !records.is_empty() => Some(error.clone()),
        _ => None,
    };
    let entries = records.iter().map(|record| {
        let id = &record.user_id;
        let check = review.as_ref().and_then(|r| r.checks.get(id));
        let speech = review.as_ref().and_then(|r| r.speech.get(id)).map(|&speech| records::speech_label(speech).1);
        json!({"id": id, "name": record.name, "reason": records::reason_label(record), "mode": records::mode_label(&record.mode),
            "failed": record.failed_at, "joined": record.joined_at, "speech": speech, "lurker": review.as_ref().and_then(|r| r.lurker_label(id)),
            "check": check.filter(|check| !check.selectable() || blocked.is_none()).map(Check::label),
            "selectable": ticket.is_some() && check.is_some_and(Check::selectable) })
    }).collect::<Vec<_>>();
    json!({"entries": entries, "ticket": ticket, "blocked": blocked, "note": review.and_then(|r| r.note), "ttl": REVIEW_TTL.as_secs()})
}

pub(crate) async fn panel_kick(
    base: &Context,
    ticket: &str,
    ids: &[String],
) -> Result<Value, String> {
    check_count(base, ids.len())?;
    let picked: HashSet<_> = ids.iter().map(String::as_str).collect();
    if picked.len() != ids.len() {
        return Err("所选成员有重复，请刷新后再试。".into());
    }
    let mut snapshot = {
        let mut cache = cache();
        let index = cache
            .tickets
            .iter()
            .position(|(key, _, _)| key == ticket)
            .ok_or("复核结果已用过或过期。请刷新留档后再选。")?;
        cache.tickets.remove(index).unwrap().2
    };
    snapshot
        .rows
        .retain(|row| picked.contains(row.pick.id.as_str()));
    if snapshot.rows.len() != picked.len() {
        return Err("所选成员不全在可移出名单中。请重新复核。".into());
    }
    let (ctx, writer) = link(base, &snapshot.account, &snapshot.platform)?;
    let job = submit(&ctx, &writer, snapshot, String::new(), String::new()).await?;
    Ok(lurker::panel::job_json(&job, &get_config_or_default(&ctx)))
}

pub(crate) async fn panel_job(ctx: &Context, account: &str, platform: &str, group: &str) -> Value {
    let config = get_config_or_default(ctx);
    let (active, last) = jobs(account, platform, group).await;
    let busy = active.is_none() && purge::active(group).await.is_some();
    json!({ "busy": busy, "active": active.as_ref().map(|j| lurker::panel::job_json(j, &config)),
        "last": last.as_ref().map(|j| lurker::panel::job_json(j, &config)) })
}

pub(crate) async fn panel_stop(
    account: &str,
    platform: &str,
    group: &str,
    id: i64,
) -> Result<(), String> {
    let job = purge::active(group)
        .await
        .filter(|job| job.id == id && belongs(job, account, platform))
        .ok_or("这批任务已经结束；刷新查看结果。")?;
    if !purge::stop_job(group, Some(job.id)).await {
        return Err("这批任务已经结束。".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lurker::judge::Member;

    #[test]
    fn requires_silence_same_membership_and_observation_period() {
        let now = 1_800_000_000;
        let failed = now - 24 * 3600;
        let mut record = Record {
            self_id: "bot".into(),
            group: "test".into(),
            user_id: "target".into(),
            name: "target".into(),
            revision: "original".into(),
            joined_at: failed - 500,
            failed_at: failed,
            mode: "code".into(),
            reason: "timeout".into(),
            attempts: 0,
        };
        let mut member = Member {
            id: "target".into(),
            name: "target".into(),
            nick: "".into(),
            role: Role::Member,
            known_role: true,
            joined: failed - 500,
            spoke: Some(0),
            level: 1,
            title: "".into(),
        };
        let mut policy = Policy {
            config: Config::default(),
            me: "bot".into(),
            keepers: vec![],
            exempt: vec![],
            rule: roster::rule_for(&lurker::Config::default(), "test"),
        };
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Silent, now),
            Check::Ready(member.joined)
        );
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Silent, now - 1),
            Check::Waiting
        );
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Unknown, now),
            Check::Unknown
        );
        assert_eq!(
            policy.check_member(&record, None, Speech::Silent, now),
            Check::Absent
        );
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Spoke(failed + 1), now),
            Check::Spoke
        );
        member.spoke = Some(failed + 1);
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Unknown, now),
            Check::Spoke
        );
        member.spoke = Some(0);
        member.role = Role::Admin;
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Silent, now),
            Check::Protected
        );
        member.role = Role::Member;
        member.known_role = false;
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Silent, now),
            Check::Unknown
        );
        member.known_role = true;
        policy.exempt.push(member.id.clone());
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Silent, now),
            Check::Protected
        );
        member.joined = failed - 10;
        assert_eq!(
            policy.check_member(&record, Some(&member), Speech::Silent, now),
            Check::Rejoined
        );
        let pick = Pick {
            id: record.user_id.clone(),
            revision: record.revision(),
            joined: record.joined_at,
        };
        assert!(record.matches_pick(&pick));
        record.revision = "new-event-same-second".into();
        assert!(!record.matches_pick(&pick));
    }
}
