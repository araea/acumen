//! 移出：确认过的一批人，低速分批、一个个请出去。
//!
//! - **慢**：每两次之间隔 [`super::Pace::interval_seconds`]（上下浮动四分之一，不像机器在点），
//!   每移出 `burst` 个歇 `rest_seconds`；所有群共用一条队列，两个群同时清也不会翻倍提速。
//! - **动手前再看一眼**：排队期间说过话的人留下（[`spoke`] 由事件流水线报来）；
//!   一连三次失败、或失败的样子像是没了权限，就停下来，不硬试。
//! - **看结果不看回执**：全部过完再拉一遍名单，以「还在不在群里」为准——回执丢了、
//!   人自己先退了，都以名单为准说清楚。
//! - **能停、能续**：「潜水 停」在下一个人之前停下；进程中途重启，剩下的人留在
//!   `data/lurker/jobs.json` 里，连上后在群里说一声，「潜水 继续」接着来。
//!
//! 进行中的这批会拦着例行重启（`restart::busy`），最多拦到重启那边的等待上限。

use super::roster::Category;
use super::{Config, LOG_TARGET};
use crate::adapters::satori::{LockedWriter, SatoriApiError, send_msg};
use crate::event::Context;
use crate::message::Message;
use crate::plugins::get_config_or_default;
use crate::storage::JsonState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use simd_json::derived::ValueObjectAccessAsScalar;
use crate::plugins::welcome::moderation::{self, Batch};
use std::time::Duration;

/// 要移出的一个人。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Target {
    pub id: String,
    pub name: String,
    pub no: u32,
    pub since: i64,
    pub kind: Category,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Fate {
    /// 移出了。
    Removed,
    /// 排队期间说了话，留下。
    Spoke,
    /// 动手前就已经不在群里了。
    Left,
    /// 没移出去。
    Failed,
    /// 停下了，没轮到。
    Skipped,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Outcome {
    pub id: String,
    pub name: String,
    pub result: Fate,
    #[serde(default)]
    pub note: String,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    /// 进程在中途退出了，剩下的还没处理。
    Interrupted,
    Done,
    Stopped,
    /// 停在半路：没有权限、连续失败。
    Halted,
}

/// 一批移出。
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Job {
    pub id: i64,
    pub group: String,
    pub group_name: String,
    /// 谁确认的：QQ 号，控制台是空串。
    pub operator: String,
    pub operator_name: String,
    /// 从哪儿发起的：group（群里）、console（控制台）、auto（自动清理）。
    pub source: String,
    /// 回报时引用的那条消息。
    #[serde(default)]
    pub reply_to: String,
    pub permanent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub welcome: Option<Batch>,
    /// 口径，回报里说「按 30 天没说话」。
    pub rule: String,
    pub created: i64,
    pub queue: Vec<Target>,
    pub done: Vec<Outcome>,
    pub state: State,
    #[serde(default)]
    pub finished: i64,
    #[serde(default)]
    pub note: String,
}

impl Job {
    pub fn total(&self) -> usize {
        self.queue.len() + self.done.len()
    }

    pub fn count(&self, result: Fate) -> usize {
        self.done.iter().filter(|o| o.result == result).count()
    }
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Book {
    /// 还没做完的，按提交先后。
    jobs: Vec<Job>,
    /// 做完的，最新在前，留 [`HISTORY`] 条。
    history: Vec<Job>,
}

const HISTORY: usize = 40;

static BOOK: JsonState<Book> = JsonState::new(LOG_TARGET, "lurker", "jobs.json", "移出记录");
static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: Mutex<Vec<i64>> = Mutex::new(Vec::new());

pub fn next_id() -> i64 {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp_millis();
    let last = LAST.try_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(now.max(last + 1))).unwrap();
    now.max(last + 1)
}
/// 排着队的人（群, 号）；排队期间说了话、自己退了群的记进 [`MARKS`]。
static QUEUED: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
static MARKS: Mutex<Vec<(String, String, Fate)>> = Mutex::new(Vec::new());

fn lock<T>(m: &'static Mutex<T>) -> std::sync::MutexGuard<'static, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 事件流水线报来：这个人在这个群说话了（`Fate::Spoke`）、或自己退了群（`Fate::Left`）。
/// 排着队的话，轮到他时就不再动手。
pub(crate) fn observe(event: &crate::event::Event) {
    let fate = match event.get_str("satori_type").unwrap_or_default() {
        "message-created" => Fate::Spoke,
        "guild-member-removed" => Fate::Left,
        "guild-member-added" => Fate::Skipped,
        _ => return,
    };
    let (Some(group), Some(user)) = (event.get_str("group_id"), event.get_str("user_id")) else { return; };
    let queued = lock(&QUEUED);
    if queued.iter().any(|(g, u)| g == group && u == user) {
        let mut marks = lock(&MARKS);
        if !marks.iter().any(|(g, u, _)| g == group && u == user) {
            marks.push((group.to_string(), user.to_string(), fate));
        }
    }
}

fn marked(group: &str, user: &str) -> Option<(Fate, &'static str)> {
    lock(&MARKS).iter().find(|(g, u, _)| g == group && u == user).map(|(_, _, fate)| (*fate, match fate {
        Fate::Spoke => "排队时说了话",
        Fate::Left => "排队时已退群或被移出",
        _ => "排队时收到重新入群通知",
    }))
}

/// 某个群现在有没有在移出、或排着队。
pub async fn active(group: &str) -> Option<Job> {
    BOOK.read(|book| book.jobs.iter().find(|job| job.group == group).cloned()).await
}

/// 全部还没做完的（控制台用）。
pub async fn pending() -> Vec<Job> {
    BOOK.read(|book| book.jobs.clone()).await
}

/// 同上，不等锁（控制台「现在的情况」用）。
pub fn peek_pending() -> Vec<Job> {
    BOOK.peek().map(|book| book.jobs).unwrap_or_default()
}

/// 做完的，最新在前。
pub async fn history(group: Option<&str>, limit: usize) -> Vec<Job> {
    BOOK.read(|book| book.history.iter().filter(|job| group.is_none_or(|g| job.group == g)).take(limit).cloned().collect())
        .await
}

/// 交一批进队列。已经有一批在这个群里跑的话拒绝。
pub async fn submit(ctx: &Context, writer: &LockedWriter, job: Job) -> Result<(), String> {
    recover().await;
    let accepted = BOOK
        .update(|book| {
            if book.jobs.iter().any(|j| j.group == job.group) {
                return (false, false);
            }
            lock(&QUEUED).extend(job.queue.iter().map(|target| (job.group.clone(), target.id.clone())));
            book.jobs.push(job);
            (true, true)
        })
        .await;
    if !accepted {
        return Err("本群已有一批移出任务。请先查看原任务的进度，或停止原任务。".into());
    }
    start(ctx, writer);
    Ok(())
}

/// 请这个群正在跑的那批停下（下一个人之前生效）。
pub async fn stop(group: &str) -> bool {
    stop_job(group, None).await
}

pub(crate) async fn stop_job(group: &str, expected: Option<i64>) -> bool {
    recover().await;
    BOOK.update(|book| {
        let Some(index) = book.jobs.iter().position(|j| j.group == group && expected.is_none_or(|id| j.id == id)) else {
            return (false, false);
        };
        if book.jobs[index].state == State::Running {
            lock(&STOP).push(book.jobs[index].id);
            return (true, false);
        }
        let mut job = book.jobs.remove(index);
        finish(&mut job, State::Stopped);
        book.history.insert(0, job);
        book.history.truncate(HISTORY);
        (true, true)
    }).await
}

/// 中断了的那批接着做。
pub async fn resume(ctx: &Context, writer: &LockedWriter, group: &str) -> Option<usize> {
    let left = BOOK
        .update(|book| {
            let Some(job) = book.jobs.iter_mut().find(|j| j.group == group && j.state == State::Interrupted && j.welcome.is_none()) else {
                return (None, false);
            };
            lock(&QUEUED).extend(job.queue.iter().map(|target| (job.group.clone(), target.id.clone())));
            job.state = State::Running;
            (Some(job.queue.len()), true)
        })
        .await?;
    start(ctx, writer);
    Some(left)
}

/// 进程刚起来：上次没做完的标成「中断」，等人说「继续」。返回这些群与剩下的人数。
pub async fn recover() -> &'static [(String, usize)] {
    static RECOVERED: tokio::sync::OnceCell<Vec<(String, usize)>> = tokio::sync::OnceCell::const_new();
    RECOVERED.get_or_init(|| BOOK.update(|book| {
        let mut interrupted = Vec::new();
        let mut closed = Vec::new();
        book.jobs.retain_mut(|job| {
            if job.welcome.is_some() {
                // 重启后必须重新看表，不沿用旧授权。已处理的逐人结果仍在历史中。
                let mut job = job.clone();
                finish(&mut job, State::Halted);
                note_unverified(&mut job, "进程重启，尚未复核是否离群");
                job.note = "进程重启，未执行的成员需重新复核".into();
                closed.push(job);
                return false;
            }
            if job.state == State::Running {
                job.state = State::Interrupted;
                interrupted.push((job.group.clone(), job.queue.len()));
            }
            true
        });
        let changed = !interrupted.is_empty() || !closed.is_empty();
        book.history.splice(..0, closed.into_iter().rev());
        book.history.truncate(HISTORY);
        (interrupted, changed)
    })).await
}

fn start(ctx: &Context, writer: &LockedWriter) {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let (ctx, writer) = (ctx.clone(), writer.clone());
    tokio::spawn(async move {
        let _busy = crate::plugins::restart::busy();
        loop {
            let next = BOOK.read(|book| book.jobs.iter().find(|j| j.state == State::Running).map(|j| j.id)).await;
            let Some(id) = next else {
                break;
            };
            run(&ctx, &writer, id).await;
        }
        RUNNING.store(false, Ordering::SeqCst);
        // 刚好在收尾时又交进来一批：再起一次。
        if BOOK.read(|book| book.jobs.iter().any(|j| j.state == State::Running)).await {
            start(&ctx, &writer);
        }
    });
}

fn stopping(id: i64) -> bool {
    lock(&STOP).contains(&id)
}

/// 睡 `seconds` 秒，每秒看一眼要不要停。
async fn pause(id: i64, seconds: f64) {
    let mut left = seconds;
    while left > 0.0 && !stopping(id) {
        let step = left.min(1.0);
        tokio::time::sleep(Duration::from_secs_f64(step)).await;
        left -= step;
    }
}

/// 像是没了权限（不再是管理员、对方升了管理员）的失败：再试也一样。
fn denied(error: &(dyn std::error::Error + 'static)) -> bool {
    let text = error.to_string();
    error.downcast_ref::<SatoriApiError>().is_some_and(|e| e.status == 403)
        || ["权限", "permission", "not admin", "no privilege"].iter().any(|word| text.to_lowercase().contains(word))
}

async fn run(base: &Context, default_writer: &LockedWriter, id: i64) {
    let Some((batch, operator)) = BOOK.read(|book| book.jobs.iter().find(|j| j.id == id)
        .map(|j| (j.welcome.clone(), j.operator.clone()))).await else { return; };
    let bound;
    let (ctx, writer) = if let Some(batch) = &batch {
        let Ok(link) = moderation::link(base, &batch.account, &batch.platform) else {
            close(base, default_writer, id, State::Halted, "复核使用的账号已断开，请重新检查").await;
            return;
        };
        bound = link;
        (&bound.0, &bound.1)
    } else {
        (base, default_writer)
    };
    let mut kicked = 0usize;
    let mut failures = 0usize;
    loop {
        let config = get_config_or_default::<Config>(ctx);
        let Some((group, target, permanent)) = BOOK
            .read(|book| {
                let job = book.jobs.iter().find(|j| j.id == id)?;
                Some((job.group.clone(), job.queue.first().cloned(), job.permanent))
            })
            .await
        else {
            return;
        };
        if stopping(id) {
            if batch.is_some() {
                verify(ctx, writer, id).await;
            }
            close(ctx, writer, id, State::Stopped, "按要求停下了").await;
            return;
        }
        let Some(target) = target else {
            verify(ctx, writer, id).await;
            close(ctx, writer, id, State::Done, "").await;
            return;
        };
        let now = chrono::Utc::now().timestamp();
        let mut skip = marked(&group, &target.id).map(|(fate, note)| (fate, note.to_owned()));
        if skip.is_none() && let Some(batch) = &batch {
            let mut tries = 0;
            let rechecked = loop {
                if stopping(id) {
                    break Ok(None);
                }
                match moderation::recheck(ctx, writer, &group, batch, &operator, &target.id).await {
                    Ok(result) => break Ok(result),
                    Err(reason) if tries < RECHECK_TRIES && transient(&reason) => {
                        tries += 1;
                        let wait = 5u64 << (tries - 1);
                        warn!(target: LOG_TARGET, "群 {group} 复核 {}（{}）时名单没读出来，{wait} 秒后第 {tries} 次重试：{reason}", target.name, target.id);
                        pause(id, wait as f64).await;
                    }
                    Err(reason) => break Err(reason),
                }
            };
            if stopping(id) {
                continue;
            }
            match rechecked {
                Ok(result) => skip = result.or_else(|| marked(&group, &target.id).map(|(fate, note)| (fate, note.to_owned()))),
                Err(reason) => {
                    verify(ctx, writer, id).await;
                    close(ctx, writer, id, State::Halted, &reason).await;
                    return;
                }
            }
        }
        let outcome = if let Some((fate, note)) = skip {
            Outcome { id: target.id.clone(), name: target.name.clone(), result: fate, note, at: now }
        } else {
            crate::departures::expect(&group, &target.id);
            let reply: Result<Value, _> = if let Some(batch) = &batch {
                writer.kick_reviewed(&ctx.bot, &batch.account, &group, &target.id).await
            } else {
                writer.call(ctx, "guild.member.kick", json!({"guild_id": group, "user_id": target.id, "permanent": permanent})).await
            };
            match reply {
                Ok(_) => {
                    kicked += 1;
                    failures = 0;
                    // 人已经不是群成员了，入群验证留档也就没有复核的意义；
                    // 与欢迎插件联动清掉，免得「留档里还有人、群里已经不在」。
                    if batch.is_none() {
                        crate::plugins::welcome::records::forget(&ctx.bot.self_id(), &group, &target.id).await;
                    }
                    Outcome { id: target.id.clone(), name: target.name.clone(), result: Fate::Removed, note: String::new(), at: now }
                }
                Err(error) => {
                    failures += 1;
                    warn!(target: LOG_TARGET, "群 {group} 移出 {}（{}）没成：{error}", target.name, target.id);
                    let halt = denied(error.as_ref()).then_some("机器人没有移出他的权限（可能不再是管理员）")
                        .or((failures >= 3).then_some("一连三个都没移出去"));
                    let outcome = Outcome {
                        id: target.id.clone(),
                        name: target.name.clone(),
                        result: Fate::Failed,
                        note: short(&error.to_string()),
                        at: now,
                    };
                    if let Some(reason) = halt {
                        record(id, outcome).await;
                        verify(ctx, writer, id).await;
                        close(ctx, writer, id, State::Halted, reason).await;
                        return;
                    }
                    outcome
                }
            }
        };
        let acted = outcome.result == Fate::Removed || outcome.result == Fate::Failed;
        record(id, outcome).await;
        if acted || batch.is_some() {
            let pace = &config.pace;
            let jitter = 0.75 + rand::random::<f64>() * 0.5;
            let mut wait = f64::from(pace.interval_seconds) * jitter;
            if acted && pace.burst > 0 && kicked > 0 && kicked.is_multiple_of(pace.burst as usize) {
                wait += f64::from(pace.rest_seconds);
            }
            pause(id, wait).await;
        }
    }
}

fn short(text: &str) -> String {
    crate::storage::truncate_chars(text, 80)
}

/// 完成一次复核最多重试几次；等 5、10、20、40 秒，给实现端把名单重新拉下来的时间。
const RECHECK_TRIES: u32 = 4;

/// 名单、发言证据一时读不出来：等一下再核，别把整批复核停在半路。
fn transient(reason: &str) -> bool {
    ["群成员名单读不出来", "群成员名单格式不完整", "群成员名单是空的", "消息记录读不出来"]
        .iter()
        .any(|word| reason.contains(word))
}

async fn record(id: i64, outcome: Outcome) {
    let group = BOOK
        .with(|book| {
            let job = book.jobs.iter_mut().find(|j| j.id == id)?;
            job.queue.retain(|t| t.id != outcome.id);
            let group = job.group.clone();
            job.done.push(outcome.clone());
            Some(group)
        })
        .await;
    if let Some(group) = group {
        let mut queued = lock(&QUEUED);
        queued.retain(|(g, u)| !(*g == group && *u == outcome.id));
        lock(&MARKS).retain(|(g, u, _)| !(*g == group && *u == outcome.id));
    }
}

/// 做完（或停下）后拉一遍名单，以「还在不在群里」为准改正结果。
async fn verify(ctx: &Context, writer: &LockedWriter, id: i64) {
    let Some((group, batch)) = BOOK.read(|book| book.jobs.iter().find(|j| j.id == id &&
        j.done.iter().any(|outcome| matches!(outcome.result, Fate::Removed | Fate::Failed)))
        .map(|j| (j.group.clone(), j.welcome.clone()))).await else { return; };
    // 等实现端那边的名单跟上；一次拉不下来就再等一会儿重试，别把成功的回执急着改判。
    let mut members = None;
    let mut last_error = String::new();
    for attempt in 0..3u32 {
        tokio::time::sleep(Duration::from_secs(if attempt == 0 { 3 } else { 10 })).await;
        match super::roster::load_members(ctx, writer, &group, batch.is_some(), true).await {
            Ok(list) => {
                if batch.as_ref().is_none_or(|batch| ctx.bot.self_id() == batch.account && list.iter().any(|m| m.id == batch.account)) {
                    members = Some(list);
                    break;
                }
                last_error = "名单里找不到复核使用的账号".into();
            }
            Err(error) => last_error = error,
        }
        warn!(target: LOG_TARGET, "群 {group} 第 {} 次核对移出结果没成：{last_error}", attempt + 1);
    }
    let Some(members) = members else {
        warn!(target: LOG_TARGET, "群 {group} 移出后核对名单失败：{last_error}");
        if batch.is_some() {
            for_unverified(id, "回执成功，但成员名单一时读不出来，暂未核实是否离群").await;
        }
        return;
    };
    let present: HashSet<&str> = members.iter().map(|m| m.id.as_str()).collect();
    let cleared = BOOK.with(|book| {
        let Some(job) = book.jobs.iter_mut().find(|j| j.id == id) else { return Vec::new(); };
        let mut cleared = Vec::new();
        for outcome in &mut job.done {
            let here = present.contains(outcome.id.as_str());
            match outcome.result {
                Fate::Failed if !here => {
                    // 回执说失败，人却不在了：要么其实移出了，要么先走了一步。
                    outcome.result = Fate::Left;
                    outcome.note = "回执报错，但人已不在群里".into();
                    cleared.push(outcome.id.clone());
                }
                Fate::Removed if !here => cleared.push(outcome.id.clone()),
                Fate::Removed if here => {
                    outcome.result = Fate::Failed;
                    outcome.note = "回执说成功，人却还在群里".into();
                }
                _ => {}
            }
        }
        cleared
    }).await;
    if let Some(batch) = &batch {
        moderation::forget_reviewed(&group, batch, &cleared).await;
    }
}

async fn for_unverified(id: i64, note: &str) {
    BOOK.with(|book| {
        if let Some(job) = book.jobs.iter_mut().find(|j| j.id == id) {
            note_unverified(job, note);
        }
    }).await;
}

/// 回执成功、只是没拿到离群证据：保留「已移出」，附一句未核实。改成「没移出去」会冤枉人，
/// 也会让同一批的统计看起来像一次失败的操作。
fn note_unverified(job: &mut Job, note: &str) {
    for outcome in job.done.iter_mut().filter(|o| o.result == Fate::Removed) {
        if outcome.note.is_empty() {
            outcome.note = note.into();
        }
    }
}

fn finish(job: &mut Job, state: State) {
    let now = chrono::Utc::now().timestamp();
    for target in job.queue.drain(..) {
        job.done.push(Outcome { id: target.id, name: target.name, result: Fate::Skipped, note: String::new(), at: now });
    }
    job.state = state;
    job.finished = now;
}

/// 收尾：挪进历史、在群里报一声。
async fn close(ctx: &Context, writer: &LockedWriter, id: i64, state: State, reason: &str) {
    let job = BOOK
        .with(|book| {
            let index = book.jobs.iter().position(|j| j.id == id)?;
            let mut job = book.jobs.remove(index);
            finish(&mut job, state);
            job.note = reason.to_string();
            lock(&STOP).retain(|stop| *stop != id);
            let mut queued = lock(&QUEUED);
            queued.retain(|(g, _)| *g != job.group);
            lock(&MARKS).retain(|(g, _, _)| *g != job.group);
            book.history.insert(0, job.clone());
            book.history.truncate(HISTORY);
            Some(job)
        })
        .await;
    let Some(job) = job else {
        return;
    };
    let removed: Vec<String> = job.done.iter().filter(|o| o.result == Fate::Removed).map(|o| o.id.clone()).collect();
    super::warn::forget(&job.group, &removed).await;
    info!(target: LOG_TARGET, "群 {}：{}", job.group, summary(&job));
    let config = get_config_or_default::<Config>(ctx);
    let report = match job.source.as_str() {
        "auto" => config.auto.announce.then(|| super::auto::announcement(&config, &job)).flatten(),
        "welcome-console" => None,
        "welcome-group" if ctx.bot.self_id() == job.welcome.as_ref().map_or("", |batch| &batch.account) => Some(format!("验证留档复核｜{}", summary(&job))),
        "welcome-group" => None,
        _ => Some(summary(&job)),
    };
    if let Some(text) = report {
        let mut message = Message::new();
        if !job.reply_to.is_empty() {
            message = message.reply(&job.reply_to);
        }
        if let Err(error) = send_msg(ctx, writer.clone(), Some(&job.group), None, message.text(text)).await {
            warn!(target: LOG_TARGET, "群 {} 的移出结果没发出去：{error}", job.group);
        }
    }
}

/// 一句话的结果。
pub fn summary(job: &Job) -> String {
    let removed = job.count(Fate::Removed);
    let mut text = match job.state {
        State::Done => format!("清理完了：移出 {removed} 人"),
        State::Stopped => format!("已停下：移出了 {removed} 人"),
        State::Halted => format!("停在半路（{}）：移出了 {removed} 人", job.note),
        State::Running | State::Interrupted => format!("进行中：已移出 {removed} / {} 人", job.total()),
    };
    let unverified = job.done.iter().filter(|o| o.result == Fate::Removed && !o.note.is_empty()).count();
    let elapsed = job.finished.max(job.created) - job.created;
    if job.finished > 0 && elapsed >= 60 {
        text.push_str(&format!("，用时 {}", crate::clock::duration_text((elapsed as u64 / 60) * 60)));
    }
    let mut bits = Vec::new();
    for (result, label) in [(Fate::Spoke, "刚说过话、留下"), (Fate::Left, "已不在群里"), (Fate::Failed, "没移出去"), (Fate::Skipped, "没轮到")] {
        let n = job.count(result);
        if n > 0 {
            bits.push(format!("{n} 人{label}"));
        }
    }
    if unverified > 0 {
        bits.push(format!("{unverified} 人回执成功但未核实离群"));
    }
    if !bits.is_empty() {
        text.push('；');
        text.push_str(&bits.join("，"));
    }
    text.push('。');
    let failed: Vec<&str> = job.done.iter().filter(|o| o.result == Fate::Failed).map(|o| o.name.as_str()).take(5).collect();
    if !failed.is_empty() {
        text.push_str(&format!("\n没移出去的：{}", failed.join("、")));
    }
    if job.state == State::Stopped && job.count(Fate::Skipped) > 0 {
        text.push_str(if job.welcome.is_some() { "\n如需继续，请重新查看欢迎留档并确认。" } else { "\n剩下的人还在名单上，重新「潜水」看一眼再决定。" });
    }
    text
}

/// 估计要多久：每人一个间隔，每 burst 人一次休息。
pub fn estimate(config: &Config, count: usize) -> u64 {
    let pace = &config.pace;
    let rests = if pace.burst == 0 || count == 0 { 0 } else { (count - 1) / pace.burst as usize };
    count as u64 * u64::from(pace.interval_seconds) + rests as u64 * u64::from(pace.rest_seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_counts_rests_between_bursts() {
        let mut config = Config::default();
        config.pace.interval_seconds = 4;
        config.pace.burst = 15;
        config.pace.rest_seconds = 40;
        assert_eq!(estimate(&config, 15), 60);
        assert_eq!(estimate(&config, 16), 64 + 40);
        assert_eq!(estimate(&config, 100), 400 + 6 * 40);
    }

    #[test]
    fn summary_reads_like_a_sentence() {
        let outcome = |id: &str, result| Outcome { id: id.into(), name: format!("成员{id}"), result, note: String::new(), at: 0 };
        let job = Job {
            id: 1,
            group: "1".into(),
            group_name: "群".into(),
            operator: String::new(),
            operator_name: String::new(),
            source: "group".into(),
            welcome: None,
            reply_to: String::new(),
            permanent: false,
            rule: "30 天没说话".into(),
            created: 0,
            queue: Vec::new(),
            done: vec![outcome("1", Fate::Removed), outcome("2", Fate::Removed), outcome("3", Fate::Spoke), outcome("4", Fate::Failed)],
            state: State::Done,
            finished: 200,
            note: String::new(),
        };
        assert_eq!(summary(&job), "清理完了：移出 2 人，用时 3 分钟；1 人刚说过话、留下，1 人没移出去。\n没移出去的：成员4");
    }
}
