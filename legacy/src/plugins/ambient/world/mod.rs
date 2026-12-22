//! 沙盒世界：一个一直活着的人。
//!
//! 从前的人格只有一条「几点大概在干什么」的生活线和两个算出来的数（精神头、兴致）；
//! 模型每次被唤起，手里仍然只是一个随叫随到的聊天程序。这里把它换成一个在后台
//! 按分钟往前走的世界：他有身高体重年龄，有一份按天生成的时间表（几点起、在哪、
//! 干什么、遇见谁、碰上什么事），会饿会渴会憋会困，有十来种激素在血里起伏，会感冒
//! 会偏头痛会甲亢甲减，也会抑郁、焦虑、躯体化，天气是他那座城市真实的天气，钱是
//! 每月十号发的、房租一号交的，每个群里的每个人跟他都有一段关系。
//!
//! 全部是本地计算，不花一分模型钱（天气走不要密钥的 Open-Meteo）。世界只做三件事：
//! 给提示词一段「你此刻的处境」、给开口门槛加减价、给打字节奏定快慢——再加上一件
//! 新事：他偶尔会**自己想找人说话**（难受了想找人聊聊、高兴了想得瑟），那是人真的
//! 会自己开口的理由，走 [`outreach_due`] 那条有限额的路。
//!
//! 状态落盘在 `data/ambient/world.json`，跨重启；一天的日程也落盘，所以「今天在加班」
//! 就一整天在加班。心跳（`last_tick`）让下一次启动知道停了多久，`Session` 记下每次
//! 启动/停机与上一次是怎么结束的，`days` 留逐日的一行日账；回来时从心跳补走到现在，
//! 并生成一句「这阵子」的回顾（见 [`tick`] 与 `World::recap_between`）。

mod body;
mod economy;
mod endo;
mod life;
mod psyche;
mod schedule;
mod social;
mod story;
mod weather;

use chrono::Datelike as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::LOG_TARGET;
use body::{Body, Profile};
use economy::Wallet;
use endo::{Endocrine, Input as EndoInput, Shape};
use psyche::{Psyche, Urge};
use schedule::{Block, DayPlan, Kind};
use social::Social;
use story::Story;
use weather::Weather;

pub(crate) use social::Kind as Bond;

/// `days` 最多留多少天。比 `journal`（只留几天）久得多，又不至于让 `world.json` 无限长大。
const DAYBOOK_KEEP: usize = 120;
/// 一段回顾最多写多少字，免得每轮提示词都背上一篇日记。
const RECAP_CHARS: usize = 260;

/// `[ambient.world]`：这个人的底细与世界的旋钮。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct WorldConfig {
    /// 生活沙盒总开关。
    pub enabled: bool,
    /// 得病与意外的倍率：1 是已经比现实高的「好玩」档，0 关掉全部病，想更戏剧化就调大。
    pub drama: f32,
    /// 他所在的城市（只用在天气与提示词里）。
    pub city: String,
    pub latitude: f32,
    pub longitude: f32,
    /// 要不要联网取真实天气；关了就按月份与钟点编一个。
    pub weather: bool,
    /// 几岁、多高、多重（只在第一次生成时定下生日与体重，之后体重自己长）。
    pub age: u8,
    pub height_cm: f32,
    pub weight_kg: f32,
    /// `male` / `female`：决定性激素那几条曲线。
    pub sex: String,
    pub job: String,
    pub salary: i32,
    pub rent: i32,
    /// 他会不会自己想找人说话（难受了找人聊聊、高兴了得瑟）。
    pub outreach: bool,
    /// 每个群一天最多自己开口几次。
    pub outreach_per_day: u8,
    /// 两次之间至少隔几小时。
    pub outreach_gap_hours: u8,
    /// 想说话的劲要多强才会真的开口，0–1。
    pub outreach_threshold: f32,
    /// 手写来历；留空则第一次启动时随机生成一份（见 [`story`]）。
    pub background: String,
    /// 在后台控制台打印这个人的生活日志（换场、得病、痊愈、心情、激素、钱、关系、
    /// 自己心里转着的念头）。默认开着，终端里随时能看见他在过什么日子。
    pub console: bool,
    /// 没人说话时，隔多少秒打一次完整的状态快照；0 表示只在事情发生时打。
    pub console_interval_seconds: u64,
    /// 把「下一步想干什么」与内心独白一起打进控制台。
    pub console_thoughts: bool,
    /// 生病后会自己买药、去医院或预约心理咨询（花钱包里的钱，病好得快）。
    pub care: bool,
    /// 停机再回来时最多补走多少天；更早的日子不再逐分钟重演，只在日志里记一笔。
    /// 0 表示不限（内部仍按一年封顶，免得一次启动算太久）。
    pub catchup_days: u32,
    /// 最近这么多小时按十分钟一步补走，回来的第一段最细。
    pub catchup_fine_hours: u32,
    /// 再往前到这么多小时按半小时一步，更早按一小时一步。
    pub catchup_coarse_hours: u32,
    /// 回来后在发言提示词里带一句「你有一阵子没来群里，这期间…」。
    pub recap: bool,
    /// 离开不到这么多分钟就不写回顾，免得上个厕所回来也要交代一句。
    pub recap_min_minutes: u32,
    /// 回顾在提示词里留多久（小时）；过了就只留在控制台与日志里。
    pub recap_hours: u32,
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            drama: 1.0,
            city: "宁波".into(),
            latitude: 29.87,
            longitude: 121.54,
            weather: true,
            age: 26,
            height_cm: 174.0,
            weight_kg: 66.0,
            sex: "male".into(),
            job: String::new(),
            salary: 8_500,
            rent: 1_800,
            outreach: true,
            outreach_per_day: 2,
            outreach_gap_hours: 5,
            outreach_threshold: 0.55,
            background: String::new(),
            console: true,
            console_interval_seconds: 600,
            console_thoughts: true,
            care: true,
            catchup_days: 30,
            catchup_fine_hours: 6,
            catchup_coarse_hours: 48,
            recap: true,
            recap_min_minutes: 30,
            recap_hours: 6,
        }
    }
}

/// 一次进程生命：什么时候起来、什么时候停、离开了多久。
///
/// 它跟着 `world.json` 一起落盘。正常停机时写入 `stop_at` 与 `running = false`；
/// 被强杀时来不及写，下次启动看到 `running = true` 就知道上一次没收尾。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Session {
    /// 这一次进程启动的时刻。
    pub boot_at: i64,
    /// 最近一次心跳（世界走到此刻）的时刻，落盘后就是下一次补走的起点。
    pub beat_at: i64,
    /// 正常停机的时刻；0 表示还没正常停过。
    pub stop_at: i64,
    /// 当前进程是否还活着。
    pub running: bool,
    /// 一共启动过几次。
    pub starts: u64,
    /// 历次停机加起来离开了多久。
    pub offline_total: i64,
    /// 上一次离开群/停机的时长。
    pub last_offline: i64,
    pub last_offline_from: i64,
    pub last_offline_to: i64,
    /// 上一次是怎么结束的：`graceful`（收到退出信号）或 `unclean`（被强杀/掉电）。
    pub last_exit: String,
    /// 这一次回来时，补走期间替他记下的那一段。
    pub recap: String,
    pub recap_at: i64,
    /// 超过 `catchup_days` 没补走的那一段，秒。
    pub lost: i64,
}

/// 一天过完时留下的一行记忆。
///
/// `journal` 只留最近几天，`days` 留得更久：停机十几天再回来，也答得上「这些天你干了什么」。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DayMemory {
    /// `YYYY-MM-DD`。
    pub date: String,
    /// 这一天结束（或下一次换日）的时刻。
    pub at: i64,
    /// 挑出来的几件事，已经按时间排好。
    pub summary: String,
    pub events: Vec<String>,
    /// 一天结束时的心情与天气。
    pub mood: String,
    pub weather: String,
    pub valence: f32,
}

/// 经历里的一件事。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Happening {
    pub at: i64,
    pub text: String,
    pub valence: f32,
}

/// 看手机：他不是一直盯着群的，一段一段地掏出来看。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Phone {
    pub session_until: i64,
    pub next_at: i64,
}

impl Phone {
    fn attentive(&self, at: i64) -> bool {
        at < self.session_until
    }

    fn step(&mut self, at: i64, block: &Block) {
        if block.phone <= 0.0 {
            self.session_until = 0;
            return;
        }
        if at >= self.session_until && at >= self.next_at {
            self.session_until = at + between(240.0, 720.0) as i64;
            let gap = -(roll().max(0.001).ln()) * (360.0 / block.phone.clamp(0.05, 1.0));
            self.next_at = self.session_until + gap as i64;
        }
    }
}

/// 整个世界。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct World {
    pub profile: Profile,
    pub body: Body,
    pub endo: Endocrine,
    pub psyche: Psyche,
    pub plan: DayPlan,
    pub journal: Vec<Happening>,
    pub wallet: Wallet,
    pub weather: Weather,
    pub social: Social,
    pub story: Story,
    /// 上一次买药、看医生或做心理咨询的时刻。
    pub last_care: i64,
    /// 上一次因为跟人聊天而心里松一点的时刻。
    pub last_comfort: i64,
    /// 每个群最近几次自己开口的时刻。
    pub outreach: HashMap<String, Vec<i64>>,
    /// 每个群里上一句是对谁说的：说了没人理，账记在他头上。
    pub spoke_to: HashMap<String, String>,
    pub phone: Phone,
    pub urge: Urge,
    pub last_tick: i64,
    pub started_at: i64,
    /// 这一次进程生命与上一次停机留下的账。
    pub session: Session,
    /// 最近这些天各留下了一行，跨重启、比 `journal` 留得久。
    pub days: Vec<DayMemory>,
    /// 得病与意外的倍率（每次从配置对齐）。
    pub drama: f32,
    /// 会不会自己去看病（每次从配置对齐）。
    pub care: bool,
}

// ---------------------------------------------------------------- 随机

pub(super) fn roll() -> f32 {
    rand::random::<f32>().clamp(0.0, 1.0)
}

pub(super) fn between(low: f32, high: f32) -> f32 {
    low + roll() * (high - low)
}

pub(super) fn chance(odds: f32) -> bool {
    roll() < odds
}

pub(super) fn pick<T>(items: &[T]) -> &T {
    let index = (roll() * items.len() as f32) as usize % items.len();
    &items[index]
}

// ---------------------------------------------------------------- 仓库

struct Store {
    path: Option<PathBuf>,
    world: World,
    config: WorldConfig,
    dirty: bool,
    /// 刚启动时从哪一刻补到这里：补完之后要替他把这段日子收成一句回顾。
    pending_recap: Option<i64>,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(Store {
            path: None,
            world: World::default(),
            config: WorldConfig::default(),
            dirty: false,
            pending_recap: None,
        })
    })
}

fn lock() -> MutexGuard<'static, Store> {
    store()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

/// 指定落盘位置；启动时调用一次。
///
/// 顺手接上一次停机：从心跳（`last_tick`）算出离开了多久，把这次启动记进
/// [`Session`]，并安排补走完以后生成一段回顾。`running = true` 说明上次是被强杀的。
pub(crate) fn attach(base: &Path) {
    let path = base.join("world.json");
    let saved = match std::fs::read_to_string(&path) {
        Ok(raw) if raw.trim().is_empty() => None,
        Ok(raw) => match serde_json::from_str::<World>(&raw) {
            Ok(world) => Some(world),
            Err(error) => {
                warn!(target: LOG_TARGET, "沙盒世界读不出来，从空白开始：{error}");
                None
            }
        },
        Err(_) => None,
    };
    let mut world = saved.unwrap_or_default();
    let at = now();
    let previous_exit = if world.session.running {
        "unclean"
    } else if world.session.stop_at > 0 {
        "graceful"
    } else {
        ""
    };
    // 正常停机时心跳与停机时刻是同一个点；被强杀时最后的心跳最接近真正的停点。
    let from = world.last_tick.max(world.session.stop_at);
    let gap = if world.started_at == 0 || from == 0 {
        0
    } else {
        (at - from).max(0)
    };
    world.session.last_exit = previous_exit.to_string();
    world.session.boot_at = at;
    world.session.beat_at = at;
    world.session.stop_at = 0;
    world.session.running = true;
    world.session.starts = world.session.starts.saturating_add(1);
    world.session.last_offline = gap;
    world.session.offline_total = world.session.offline_total.saturating_add(gap);
    world.session.last_offline_from = if gap > 0 { from } else { 0 };
    world.session.last_offline_to = if gap > 0 { at } else { 0 };
    world.session.lost = 0;
    if gap == 0 {
        world.session.recap.clear();
        world.session.recap_at = 0;
    }
    let mut store = lock();
    store.path = Some(path);
    store.world = world;
    store.dirty = true;
    store.pending_recap = (gap > 0).then_some(from);
}

/// 把 `[ambient.world]` 那份配置递进来；每次后台巡检都会重读。
pub(crate) fn configure(config: &WorldConfig) {
    lock().config = config.clone();
}

/// 走到此刻。隔着很久（重启、睡了一夜）就从心跳那里补走，事不漏。
///
/// 补走的步长是分段的：最近几小时十分钟一步，再往前半小时、一小时一步；还会把
/// 步长卡在下一个日程事件、下一天零点之前，所以饭点、发工资这些事仍落在它们本来的钟点。
fn tick(store: &mut Store, at: i64) {
    let config = store.config.clone();
    let pending_recap = store.pending_recap.take();
    // 没有心跳的都按第一次算：旧版本可能只有 started_at、没有 last_tick，不能把它
    // 当成从 1970 年一路补到现在。
    let first_ever = store.world.last_tick == 0;
    let world = &mut store.world;
    if world.started_at == 0 {
        world.started_at = at;
        let year = chrono::Local::now().year();
        world.profile.birth_year = year - config.age.max(1) as i32;
        if world.body.weight_kg <= 0.0 {
            world.body.weight_kg = config.weight_kg.max(35.0);
        }
        world.weather = weather::synthetic(at);
        world.weather.city = config.city.clone();
    }
    world.story.ensure(&world.profile, at);
    // 配置里的几项每次都对齐：改了配置下一分钟就生效。
    if config.height_cm > 0.0 {
        world.profile.height_cm = config.height_cm;
    }
    if !config.sex.trim().is_empty() {
        world.profile.sex = config.sex.trim().to_string();
    }
    if !config.job.trim().is_empty() {
        world.profile.job = config.job.trim().to_string();
    }
    world.drama = config.drama;
    world.care = config.care;
    world.wallet.salary = config.salary;
    world.wallet.rent = config.rent;
    if world.weather.city != config.city {
        world.weather.city = config.city.clone();
    }
    // 第一次启动从今天零点补走，今天的事就带着它们本来的钟点落进经历；
    // 之后从上次心跳接着走。停机太久的日子不再逐分钟重演：只补最近这一段，
    // 更早的在 Session::lost 里记一笔，控制台与生活日志都看得到。
    let since = if first_ever {
        let midnight = at - i64::from(schedule::minute_of(at)) * 60 - at.rem_euclid(60);
        at - (at - midnight).min(3 * 86_400)
    } else {
        world.last_tick.max(1)
    };
    let raw_gap = (at - since).max(0);
    let limit = if config.catchup_days == 0 {
        365 * 86_400
    } else {
        i64::from(config.catchup_days.clamp(1, 365)) * 86_400
    };
    let lost = (raw_gap - limit).max(0);
    let sim_since = if lost > 0 { at - limit } else { since };
    // 只在真正补走的这一拍写；之后每 45 秒的巡检不该把「有 N 天没记清」抹掉。
    if raw_gap > 0 {
        world.session.lost = lost;
    }
    let mut remaining = (at - sim_since).max(0);
    while remaining > 0 {
        let cursor = at - remaining;
        let mut step = remaining
            .min(catchup_cap(remaining, &config))
            .min(until_midnight(cursor).max(1));
        if schedule::date(cursor).to_string() == world.plan.date {
            step = next_event_boundary(world, cursor, step);
        }
        let step = step.clamp(1, remaining);
        world.step(step as f32, cursor + step);
        remaining -= step;
    }
    world.step(0.0, at);
    world.last_tick = at;
    world.session.beat_at = at;
    if let Some(from) = pending_recap {
        let mut recap = world.recap_between(from, at);
        if world.session.lost > 0 {
            let lost = world.session.lost;
            let lost_days = lost as f32 / 86_400.0;
            let note = if lost_days >= 1.0 {
                format!("更早的 {lost_days:.0} 天没记清")
            } else {
                format!("更早的 {} 没记清", human_span(lost))
            };
            recap = if recap.is_empty() {
                note
            } else {
                format!("{note}；{recap}")
            };
        }
        world.session.recap = recap;
        world.session.recap_at = at;
    }
    store.dirty = true;
}

/// 补走时每一步最多跨多久：回来的第一段最细，越往前越粗。
fn catchup_cap(remaining: i64, config: &WorldConfig) -> i64 {
    let fine = i64::from(config.catchup_fine_hours.clamp(1, 72)) * 3_600;
    let coarse = i64::from(config.catchup_coarse_hours.clamp(1, 720)) * 3_600;
    if remaining <= fine {
        600
    } else if remaining <= coarse.max(fine) {
        1_800
    } else {
        3_600
    }
}

/// 离下一个零点还有多久；正好在零点时给一整天，避免原地打转。
fn until_midnight(at: i64) -> i64 {
    let today = i64::from(schedule::minute_of(at)) * 60 + at.rem_euclid(60);
    if today == 0 { 86_400 } else { 86_400 - today }
}

/// 把这一步卡在下一个日程事件之前，让「几点吃饭」「几点发工资」落在本来的钟点。
fn next_event_boundary(world: &World, at: i64, max: i64) -> i64 {
    if max <= 1 {
        return max;
    }
    let minute = schedule::minute_of(at);
    let Some(event) = world
        .plan
        .events
        .iter()
        .skip(world.plan.fired.min(world.plan.events.len()))
        .find(|event| event.at > minute)
    else {
        return max;
    };
    let delta = (i64::from(event.at) - i64::from(minute)) * 60 - at.rem_euclid(60);
    if delta <= 0 || delta >= max { max } else { delta }
}

/// 一段时长的口语写法：`3 小时 20 分`、`9 天 4 小时`。
pub(crate) fn human_span(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        return "一会儿".into();
    }
    if seconds < 3_600 {
        return format!("{} 分钟", (seconds + 30) / 60);
    }
    if seconds < 86_400 {
        let hours = seconds / 3_600;
        let minutes = seconds % 3_600 / 60;
        return if minutes == 0 {
            format!("{hours} 小时")
        } else {
            format!("{hours} 小时 {minutes} 分")
        };
    }
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    if hours == 0 {
        format!("{days} 天")
    } else {
        format!("{days} 天 {hours} 小时")
    }
}

/// 读一眼此刻的世界（顺手把它走到现在）。
fn with<R>(action: impl FnOnce(&World, &WorldConfig) -> R) -> R {
    let mut store = lock();
    tick(&mut store, now());
    action(&store.world, &store.config)
}

fn enabled() -> bool {
    lock().config.enabled
}

// ---------------------------------------------------------------- 往前走

impl World {
    fn step(&mut self, dt: f32, at: i64) {
        let date = schedule::date(at);
        let insomnia = if self.body.has("insomnia") { 1.0 } else { 0.0 };
        let previous = self.plan.clone();
        if self.plan.ensure(
            date,
            &self.profile,
            &self.weather,
            insomnia,
            Some(&previous),
        ) {
            self.remember_day(&previous, at);
            self.on_new_day(at, self.drama);
        }
        let minute = schedule::minute_of(at);
        for event in self.plan.due(minute) {
            self.apply(&event, at);
        }
        let block = self.plan.block(minute).clone();
        let support = self.support(at);
        let before_body: Vec<String> = self
            .body
            .conditions
            .iter()
            .map(|c| c.name.clone())
            .collect();
        let before_mind: Vec<String> = self
            .psyche
            .conditions
            .iter()
            .map(|c| c.name.clone())
            .collect();
        self.body.step(dt, at, &self.profile, &block, support);
        self.endo.thyroid_set = self.body.thyroid_set();
        let input = self.endo_input(&block, at);
        let cycle_day = ((at - self.started_at).max(0) / 86_400) as u32;
        self.endo.step(dt, &self.profile, &input, cycle_day);
        let shape = self.endo.shape(&self.profile);
        self.psyche.step(
            dt,
            at,
            &self.profile,
            &self.body,
            &shape,
            &block,
            self.weather.valence(),
            self.wallet.worry(),
            support,
        );
        for name in &before_body {
            if !self.body.conditions.iter().any(|c| &c.name == name) {
                self.journal(at, format!("{name}好了"), 0.25);
            }
        }
        for name in &before_mind {
            if !self.psyche.conditions.iter().any(|c| &c.name == name) {
                self.journal(at, format!("这几天的{name}过去了，人缓过来了"), 0.4);
            }
        }
        self.phone.step(at, &block);
        self.maybe_seek_care(dt, at, &block);
        self.impulse_buy(dt, at, &block);
        let hours = if self.psyche.last_talk > 0 {
            (at - self.psyche.last_talk) as f32 / 3_600.0
        } else {
            99.0
        };
        let latest_good = self
            .journal
            .iter()
            .rev()
            .find(|h| at - h.at < 5_400 && h.valence >= 0.25)
            .cloned();
        self.urge = self.psyche.urge(
            &self.profile,
            &self.endo,
            shape.social,
            hours,
            &block,
            latest_good.as_ref(),
        );
        self.journal.retain(|h| at - h.at < 5 * 86_400);
    }

    /// 一天过完了：从 `journal` 里挑几件值得记住的事，收进 `days`。
    ///
    /// `journal` 只留几天，停机十几天再回来就什么都看不见了；这一层留得更久，
    /// 让「这些天你干了什么」有处可查，也让回来时的回顾能说到好几天前。
    fn remember_day(&mut self, previous: &DayPlan, at: i64) {
        let date = previous.date.trim();
        if date.is_empty()
            || self.days.last().is_some_and(|day| day.date == date)
            || date == self.plan.date
        {
            return;
        }
        let mut happened: Vec<&Happening> = self
            .journal
            .iter()
            .filter(|entry| schedule::date_of(entry.at) == date && !entry.text.trim().is_empty())
            .collect();
        // 重要的先挑：病、钱、大起大落；再按时间摆回去。没有大事就留最后几件。
        happened.sort_by(|a, b| {
            b.valence
                .abs()
                .total_cmp(&a.valence.abs())
                .then_with(|| b.at.cmp(&a.at))
        });
        let mut picked: Vec<&Happening> = happened.iter().copied().take(4).collect();
        picked.sort_by_key(|entry| entry.at);
        let events: Vec<String> = picked
            .iter()
            .map(|entry| {
                format!(
                    "{} {}",
                    schedule::clock(schedule::minute_of(entry.at)),
                    crate::storage::truncate_chars(&entry.text, 42)
                )
            })
            .collect();
        let summary = if events.is_empty() {
            if previous.weekend {
                "休息，没什么特别的事".to_string()
            } else {
                "上班、吃饭、回来，没什么特别的事".to_string()
            }
        } else {
            events.join("；")
        };
        self.days.push(DayMemory {
            date: date.to_string(),
            at,
            summary,
            events,
            mood: self.psyche.emotion(),
            weather: self.weather.describe(),
            valence: self.psyche.valence,
        });
        if self.days.len() > DAYBOOK_KEEP {
            let excess = self.days.len() - DAYBOOK_KEEP;
            self.days.drain(..excess);
        }
    }

    /// 从 `from` 到 `to` 这一段的回顾：长间隔按天说，短间隔按事情说。
    fn recap_between(&self, from: i64, to: i64) -> String {
        let gap = (to - from).max(0);
        if gap < 600 {
            return String::new();
        }
        let mut parts: Vec<String> = Vec::new();
        if gap >= 36 * 3_600 {
            let days: Vec<&DayMemory> = self
                .days
                .iter()
                .filter(|day| day.at > from && day.at <= to)
                .rev()
                .take(3)
                .collect();
            for day in days.iter().rev() {
                parts.push(format!(
                    "{} {}",
                    day.date.chars().skip(5).collect::<String>(),
                    crate::storage::truncate_chars(&day.summary, 72)
                ));
            }
        }
        if parts.is_empty() {
            let done: Vec<&Happening> = self
                .journal
                .iter()
                .filter(|entry| entry.at > from && entry.at <= to)
                .collect();
            for entry in done.iter().rev().take(4).rev() {
                parts.push(format!(
                    "{} {}",
                    schedule::clock(schedule::minute_of(entry.at)),
                    crate::storage::truncate_chars(&entry.text, 48)
                ));
            }
        }
        if parts.is_empty() {
            let block = self.plan.block(schedule::minute_of(to));
            parts.push(if block.sleep {
                "在睡，没什么特别的事".to_string()
            } else {
                "没什么特别的事，照常过着".to_string()
            });
        }
        crate::storage::truncate_chars(&parts.join("；"), RECAP_CHARS)
    }

    /// 换了一天：掷今天的病、结账昨天的热量、看今天是不是发工资或交房租。
    fn on_new_day(&mut self, at: i64, drama: f32) {
        use chrono::Datelike as _;
        let date = schedule::date(at);
        let stamp = date.to_string();
        let month = date.month();
        let chills = self.body.chills;
        let (migraine, allergy, exercise, neuroticism) = (
            self.profile.migraine,
            self.profile.allergy,
            self.profile.exercise,
            self.profile.traits.neuroticism,
        );
        let caught = body::roll_ailments(body::AILMENTS, drama, |ailment| match ailment.key {
            "migraine" => 0.3 + migraine,
            "allergy" => {
                allergy
                    * if matches!(month, 3..=5 | 9..=10) {
                        3.0
                    } else {
                        0.8
                    }
            }
            "cold" => 1.0 + chills as f32 * 0.6,
            "heat" => {
                if matches!(month, 6..=8) {
                    3.0
                } else {
                    0.1
                }
            }
            "sprain" => 0.2 + exercise,
            _ => 1.0,
        });
        for (key, name, days, severity, symptoms) in caught {
            if self.body.has(key) {
                continue;
            }
            self.body.conditions.push(body::Condition {
                kind: key.to_string(),
                name: name.to_string(),
                since: at,
                progress: 0.0,
                days: between(days.0, days.1),
                severity,
                symptoms: symptoms.iter().map(ToString::to_string).collect(),
                medicated: false,
            });
            self.endo.poke("hurt", 0.5);
            self.journal(
                at,
                format!("有点不舒服：{name}（{}）", symptoms.join("、")),
                -0.3,
            );
        }
        let caught = psyche::roll_mental(drama, neuroticism);
        for (key, name, days, severity, symptoms) in caught {
            if self.psyche.has(key) {
                continue;
            }
            self.psyche.conditions.push(body::Condition {
                kind: key.to_string(),
                name: name.to_string(),
                since: at,
                progress: 0.0,
                days: between(days.0, days.1),
                severity,
                symptoms: symptoms.iter().map(ToString::to_string).collect(),
                medicated: false,
            });
            self.journal(
                at,
                format!("这几天状态不对：{name}（{}）", symptoms.join("、")),
                -0.4,
            );
        }
        for (text, amount) in self.wallet.new_day(&stamp, date.day()) {
            if amount > 0 {
                self.endo.poke("reward", 0.9);
            }
            let valence = if amount >= 0 { 0.35 } else { -0.12 };
            self.journal(at, text, valence);
        }
        self.body.new_day();
    }

    /// 一件事发生了，落在身体、钱包、激素与心情上。
    fn apply(&mut self, event: &schedule::Event, at: i64) {
        let mut text = event.text.clone();
        match &event.kind {
            Kind::Meal {
                calories,
                caffeine,
                money,
            } => {
                self.body.hunger = 0.1;
                self.body.thirst *= 0.4;
                // 吃饭也是让眼睛歇一会儿。
                self.body.eye_strain *= 0.4;
                self.body.calories_today += calories;
                self.body.last_meal_at = at;
                self.body.caffeine = (self.body.caffeine + caffeine).min(1.0);
                if *money < 0 {
                    self.wallet.spend(-money);
                }
            }
            Kind::Wake { hours } => {
                self.body.woke_at = at;
                self.body.bladder = 0.35;
                if *hours > 0.0 {
                    self.body.sleep_debt_h =
                        ((8.0 - hours) * 0.85).max(0.0) + self.body.sleep_debt_h * 0.2;
                    text = format!("醒了，睡了 {hours:.1} 个钟头");
                } else {
                    text = "醒了".into();
                }
            }
            Kind::Sleep => {}
            Kind::Exercise { minutes } => {
                self.body.calories_today =
                    self.body.calories_today.saturating_sub(*minutes as i32 * 8);
                self.body.last_exercise_at = at;
                self.endo.poke("laugh", 0.5);
            }
            Kind::Money { amount } => {
                if *amount >= 0 {
                    self.wallet.earn(*amount);
                } else {
                    self.wallet.spend(-amount);
                }
            }
            Kind::Chill => self.body.chills += 1,
            Kind::Fun => self.endo.poke("fun", 0.45 + event.valence.max(0.0)),
            Kind::Social => self.endo.poke("bond", 0.45),
            Kind::Work => {
                if event.valence < 0.0 {
                    self.endo.poke("threat", 0.3);
                }
            }
            Kind::Buy => self.endo.poke("reward", 0.4),
            Kind::Other => {}
        }
        if event.valence.abs() > 0.05 {
            self.psyche.impulse_v = (self.psyche.impulse_v + event.valence * 0.45).clamp(-0.8, 0.8);
        }
        if event.arousal.abs() > 0.05 {
            self.psyche.impulse_a = (self.psyche.impulse_a + event.arousal * 0.25).clamp(-0.5, 0.6);
        }
        if !text.trim().is_empty() {
            self.journal(at, text, event.valence);
        }
    }

    fn journal(&mut self, at: i64, text: String, valence: f32) {
        if self
            .journal
            .last()
            .is_some_and(|last| last.text == text && at - last.at < 600)
        {
            return;
        }
        self.journal.push(Happening { at, text, valence });
        if self.journal.len() > 120 {
            let excess = self.journal.len() - 120;
            self.journal.drain(..excess);
        }
    }

    /// 有没有人陪着：催产素、最近一天被好好接住话的次数、深睡里的生长激素。
    fn support(&self, at: i64) -> f32 {
        let positives = self
            .psyche
            .positives
            .iter()
            .filter(|stamp| at - *stamp < 86_400)
            .count() as f32;
        ((self.endo.oxytocin - 0.6) * 0.8
            + positives * 0.15
            + if self.endo.gh > 1.0 { 0.2 } else { 0.0 })
        .clamp(0.0, 1.0)
    }

    fn endo_input(&self, block: &Block, at: i64) -> EndoInput {
        let hour = schedule::minute_of(at) as f32 / 60.0;
        let sunshine = if block.sleep || block.place == "公司" {
            self.weather.sunshine() * 0.4
        } else {
            self.weather.sunshine()
        };
        EndoInput {
            sleeping: block.sleep,
            hour,
            stress: block.stress,
            discomfort: self.body.discomfort,
            sleep_debt_h: self.body.sleep_debt_h,
            money_worry: self.wallet.worry(),
            night_screen: hour >= 23.0 && !block.sleep && block.phone > 0.5,
            sunshine,
            exercised: self.body.last_exercise_at > 0
                && at - self.body.last_exercise_at < 6 * 3_600,
            fed: self.body.last_meal_at > 0 && at - self.body.last_meal_at < 3_600,
            hungry: self.body.hunger,
            caffeine: self.body.caffeine,
            depression: self.psyche.level("depression"),
            anxiety: self.psyche.level("anxiety"),
            hypomania: self.psyche.level("hypomania"),
        }
    }

    /// 病了会自己想办法：买药、去医院、预约心理咨询。花的是钱包里的钱，
    /// 换来的是一段好得更快的病程。不是每次都会去——人在硬扛的时候也很多。
    fn maybe_seek_care(&mut self, dt: f32, at: i64, block: &Block) {
        if !self.care || dt <= 0.0 || block.sleep || block.busy >= 0.95 {
            return;
        }
        if at - self.last_care < 6 * 3_600 {
            return;
        }
        // 每小时约 6% 的念头；病越重越容易去。
        let worst = self
            .body
            .conditions
            .iter()
            .chain(self.psyche.conditions.iter())
            .filter(|condition| !condition.medicated && condition.progress < 0.65)
            .max_by(|a, b| a.severity.total_cmp(&b.severity));
        let Some(worst) = worst else {
            return;
        };
        let severity = worst.severity;
        let kind = worst.kind.clone();
        let mental = self
            .psyche
            .conditions
            .iter()
            .any(|condition| condition.kind == kind);
        let odds = if mental {
            0.004 + severity * 0.006
        } else {
            0.006 + severity * 0.012
        };
        if !chance(odds * dt / 600.0) {
            return;
        }
        let (cost, text): (i32, String) = if mental {
            let options = [
                (180, "在线上预约了一次心理咨询，聊了五十分钟"),
                (95, "去社区医院的心理门诊排了半天队，拿了一盒药"),
                (260, "找了一家心理咨询工作室，第一次去，话没说满半小时"),
            ];
            let (cost, text) = *pick(&options);
            (cost, text.to_string())
        } else {
            let options = [
                (38, "去楼下药店买了盒药，店员还推荐了冲剂"),
                (86, "去社区医院看了看，医生让多喝水多睡觉"),
                (240, "请假去了趟医院，挂号、验血、拿药折腾了一上午"),
            ];
            let (cost, text) = *pick(&options);
            (cost, text.to_string())
        };
        if self.wallet.balance - cost < 200 {
            return;
        }
        self.wallet.spend(cost);
        self.last_care = at;
        if mental {
            if let Some(condition) = self
                .psyche
                .conditions
                .iter_mut()
                .find(|condition| condition.kind == kind)
            {
                condition.medicated = true;
            }
        } else if let Some(condition) = self
            .body
            .conditions
            .iter_mut()
            .find(|condition| condition.kind == kind)
        {
            condition.medicated = true;
        }
        self.endo.poke("reward", 0.2);
        self.journal(
            at,
            format!("{text}，花了 {cost}，心里踏实了一点"),
            0.28,
        );
    }

    /// 跟人好好聊了一阵，心里会松一点：精神上的病好得快些。不是灵丹妙药，
    /// 但比一个人闷着强——这是「聊天也能治病」那一条落在数值上的样子。
    fn comfort_from_talk(&mut self, at: i64, who: &str) {
        if at - self.last_comfort < 4 * 3_600 || self.psyche.conditions.is_empty() {
            return;
        }
        self.last_comfort = at;
        let mut helped = false;
        for condition in &mut self.psyche.conditions {
            if condition.progress < 0.85 {
                condition.progress = (condition.progress + 0.025).min(0.95);
                helped = true;
            }
        }
        if helped {
            self.psyche.impulse_v += 0.08;
            self.endo.poke("bond", 0.5);
            let who = if who.trim().is_empty() { "群友" } else { who.trim() };
            self.journal(
                at,
                format!("跟{who}聊了一会儿，心里松了点，没那么堵了"),
                0.2,
            );
        }
    }

    /// 心情差、人又闲着：手滑下一单。当下爽一下，钱包紧跟着疼。
    fn impulse_buy(&mut self, dt: f32, at: i64, block: &Block) {
        // 几率按时间算（每小时约 1.8%），读一眼世界的那几次不算数。
        if dt <= 0.0 || block.busy >= 0.4 || self.wallet.last_impulse == schedule::date_of(at) {
            return;
        }
        let glum = self.psyche.valence < -0.15 || self.endo.dopamine < 0.7;
        if !glum || !chance(0.003 * dt / 600.0) {
            return;
        }
        let (item, price) = *pick(&[
            ("手机壳", 39),
            ("机械键盘", 299),
            ("一款打折的 3A", 128),
            ("一对耳塞", 89),
            ("便利店抽的两个盲盒", 29),
            ("一张显卡的「理财」", 0_i32),
            ("新的鼠标垫", 59),
        ]);
        if price <= 0 || self.wallet.balance - price < 300 {
            return;
        }
        self.wallet.spend(price);
        self.wallet.last_impulse = schedule::date_of(at);
        self.endo.poke("reward", 0.6);
        self.psyche.impulse_v += 0.15;
        self.journal(
            at,
            format!("手滑下单一{item}，{price} 块，下单那一下挺爽"),
            0.12,
        );
    }
}

// ---------------------------------------------------------------- 往外说

/// 此刻的世界，一眼看完。
struct View {
    block: Block,
    asleep: bool,
    attentive: bool,
    feelings: Vec<String>,
    ailments: Vec<String>,
    minds: Vec<String>,
    emotion: String,
    style: Vec<String>,
    notes: Vec<String>,
    shape: Shape,
    urge: Urge,
}

fn view(world: &World, at: i64) -> View {
    let block = world.plan.block(schedule::minute_of(at)).clone();
    let shape = world.endo.shape(&world.profile);
    View {
        asleep: block.sleep,
        attentive: world.phone.attentive(at) || block.sleep,
        feelings: world.body.feelings(&world.profile, at),
        ailments: world.body.ailments(at),
        minds: world
            .psyche
            .conditions
            .iter()
            .map(|c| c.describe(at))
            .collect(),
        emotion: world.psyche.emotion(),
        style: world.psyche.style(&shape, &world.body),
        notes: world.endo.notes(),
        shape,
        urge: world.urge.clone(),
        block,
    }
}

/// 此刻心里转着的那几句话：由处境、身体、天气、今天的事、想不想说话一起拼出来。
///
/// 它不是模型写的（模型写的那一行在 [`super::mind`]），而是本地算的一层「内心独白」：
/// 给提示词一个更具体的落点，也给控制台一条能看懂他在想什么的线。不花一分钱，
/// 同一分钟反复读也不会变。
fn inner_voice(world: &World, at: i64, view: &View) -> String {
    let minute = schedule::minute_of(at);
    let mut parts = Vec::new();
    if view.asleep {
        parts.push(format!(
            "{}，你睡着了，梦里还留着白天没弄完的事",
            schedule::clock(minute)
        ));
        if world.body.sleep_debt_h > 3.0 {
            parts.push("这几天欠的觉还没补回来".into());
        }
        return parts.join("；");
    }
    parts.push(format!(
        "{}，你在{}",
        schedule::clock(minute),
        view.block.label()
    ));
    if let Some(feeling) = view.feelings.first() {
        parts.push(feeling.clone());
    }
    if let Some(ailment) = view.ailments.first() {
        parts.push(format!("身上还带着{}", ailment.chars().take(18).collect::<String>()));
    } else if view.feelings.is_empty() {
        parts.push("身上没什么大碍".into());
    }
    if !view.attentive {
        parts.push("手机扔在一边，隔一会儿才想起来看一眼".into());
    }
    if world.plan.holiday && !world.plan.holiday_name.is_empty() {
        parts.push(format!("今天是{}，不用上班", world.plan.holiday_name));
    }
    if let Some(next) = world.plan.upcoming(minute) {
        let gap = i32::from(next.at) - i32::from(minute);
        if (0..=180).contains(&gap) && gap > 1 {
            parts.push(format!("再过 {} 分钟要{}", gap, next.text));
        }
    }
    if let Some(last) = world.journal.last()
        && at - last.at < 3 * 3_600
        && !last.text.is_empty()
    {
        parts.push(format!("刚才{}", last.text));
    }
    let emotion = world.psyche.emotion();
    if world.psyche.valence < -0.25 {
        parts.push(format!("心里{emotion}"));
    } else if world.psyche.valence > 0.45 {
        parts.push(format!("心情{emotion}"));
    }
    if world.wallet.worry() >= 0.45 {
        parts.push("卡里的钱让你有点分神".into());
    }
    if let Some(bond) = world.social.warmest_at(at)
        && !bond.name.is_empty()
        && at - bond.last_talk > 45 * 60
    {
        parts.push(format!("有点想找{}说两句", bond.name));
    }
    if world.session.last_offline >= 3_600
        && at - world.session.recap_at < 3_600
        && !world.session.recap.is_empty()
    {
        parts.push(format!(
            "你有一阵子没看群（{}），刚把这段日子接上",
            human_span(world.session.last_offline)
        ));
    }
    if view.urge.want >= 0.4 && !view.urge.reason.is_empty() {
        parts.push(format!("{}（想说话的劲头 {}%）", view.urge.reason, (view.urge.want * 100.0).round() as i32));
    }
    parts.join("；")
}

/// 给控制台与提示词用的一小段「他这会儿在想什么」。
pub(crate) fn thought() -> String {
    if !enabled() {
        return String::new();
    }
    with(|world, _| {
        let at = now();
        let view = view(world, at);
        inner_voice(world, at, &view)
    })
}

fn weekday(at: i64) -> &'static str {
    use chrono::Datelike as _;
    match schedule::date(at).weekday() {
        chrono::Weekday::Mon => "周一",
        chrono::Weekday::Tue => "周二",
        chrono::Weekday::Wed => "周三",
        chrono::Weekday::Thu => "周四",
        chrono::Weekday::Fri => "周五",
        chrono::Weekday::Sat => "周六",
        chrono::Weekday::Sun => "周日",
    }
}

fn load_text(busy: f32) -> &'static str {
    match busy {
        b if b >= 0.95 => "手头正忙，腾不出手",
        b if b >= 0.7 => "手头有活，回话短、隔得久一点",
        b if b >= 0.45 => "有点事在手上，看到会回，但不一定马上",
        _ => "闲着，能聊几句",
    }
}

/// 给判定与状态用的短句（几十个字）。
pub(crate) fn line() -> String {
    if !enabled() {
        return String::new();
    }
    with(|world, _| {
        let at = now();
        let view = view(world, at);
        if view.asleep {
            return "你这一会儿：睡着。要是被叫醒，回话会短、会慢，也可能过一会儿才看见。".to_string();
        }
        let mut parts = vec![view.block.label()];
        if !view.attentive {
            parts.push("手机搁在一边，没在看群".to_string());
        }
        for feeling in view.feelings.iter().take(2) {
            parts.push(feeling.clone());
        }
        if !view.ailments.is_empty() {
            parts.push(view.ailments[0].chars().take(14).collect::<String>());
        }
        parts.push(world.weather.describe());
        format!(
            "你此刻：{}。这是你此刻的处境，不是要跟人汇报的事。",
            parts.join("，")
        )
    })
}

/// 给发言用的整段：在哪、身体、心情、激素、天气、钱包、今天的事、待会儿。
pub(crate) fn brief() -> String {
    if !enabled() {
        return String::new();
    }
    with(|world, config| {
        let at = now();
        let view = view(world, at);
        let minute = schedule::minute_of(at);
        let mut out = format!(
            "你此刻的处境（{} {}，是你自己知道就行的事，不是要跟人汇报的）：\n",
            weekday(at),
            schedule::clock(minute)
        );
        if view.asleep {
            out.push_str("- 你睡着了。要是被叫醒，回话短、回得慢，过一会儿才看见也很正常。\n");
        } else {
            out.push_str(&format!(
                "- 在哪：{}；{}\n",
                view.block.label(),
                load_text(view.block.busy)
            ));
            if !view.attentive {
                out.push_str("- 手机没在手上，是一会儿才看到群消息的。\n");
            }
        }
        let age = world.profile.age(schedule::date(at));
        let mut body_line = format!(
            "- 身体：{} 岁，{}cm，{:.1}kg",
            age, world.profile.height_cm as i32, world.body.weight_kg
        );
        if !view.feelings.is_empty() || !view.ailments.is_empty() {
            let mut parts = view.feelings.clone();
            parts.extend(view.ailments.clone());
            body_line.push_str(&format!("；{}", parts.join("，")));
        }
        out.push_str(&body_line);
        out.push('\n');
        out.push_str(&format!("- 心情：{}", view.emotion));
        if !view.minds.is_empty() {
            out.push_str(&format!("（{}）", view.minds.join("，")));
        }
        out.push('\n');
        for line in view.style.iter().take(4) {
            out.push_str(&format!("- {line}\n"));
        }
        if !view.notes.is_empty() {
            out.push_str(&format!("- 内分泌：{}\n", view.notes.join("；")));
        }
        out.push_str(&format!("- 天气：{}\n", world.weather.describe()));
        out.push_str(&format!("- 钱包：{}\n", world.wallet.describe()));
        let today = schedule::date_of(at);
        let todays: Vec<String> = world
            .journal
            .iter()
            .filter(|h| schedule::date_of(h.at) == today)
            .map(|h| format!("{} {}", schedule::clock(schedule::minute_of(h.at)), h.text))
            .collect();
        if !todays.is_empty() {
            let skip = todays.len().saturating_sub(8);
            out.push_str(&format!("- 今天到现在：{}\n", todays[skip..].join("；")));
        }
        if let Some(next) = world.plan.upcoming(minute) {
            out.push_str(&format!(
                "- 待会儿：{} {}\n",
                schedule::clock(next.at),
                next.text
            ));
        }
        if view.urge.want >= 0.4 {
            out.push_str(&format!(
                "- 你这会儿想找人说话：{}（劲头 {:.0}%）\n",
                view.urge.reason,
                view.urge.want * 100.0
            ));
        }
        let story = if config.background.trim().is_empty() {
            world.story.brief()
        } else {
            config.background.trim().to_string()
        };
        if !story.is_empty() {
            out.push_str(&format!("- 来历：{story}\n"));
        }
        if world.plan.holiday && !world.plan.holiday_name.is_empty() {
            out.push_str(&format!("- 今天是{}，放假。\n", world.plan.holiday_name));
        }
        // 昨天与前天各留一行：`journal` 只留几天，日子过得多的时候靠这一层接住。
        let past: Vec<String> = world
            .days
            .iter()
            .rev()
            .filter(|day| day.date != today)
            .take(2)
            .map(|day| {
                format!(
                    "{} {}",
                    day.date.chars().skip(5).collect::<String>(),
                    crate::storage::truncate_chars(&day.summary, 80)
                )
            })
            .collect();
        if !past.is_empty() {
            out.push_str(&format!("- 前两天：{}\n", past.join("；")));
        }
        // 停机再回来：把补走的那一段收成一句，让接上的第一句话不像是断了片。
        if config.recap
            && world.session.last_offline >= i64::from(config.recap_min_minutes) * 60
            && at - world.session.recap_at < i64::from(config.recap_hours.max(1)) * 3_600
            && !world.session.recap.is_empty()
        {
            out.push_str(&format!(
                "- 你有一阵子没来群里（{}）——这期间你照常过日子：{}\n",
                human_span(world.session.last_offline),
                world.session.recap
            ));
        }
        out.push_str(&format!("- 你心里转着的：{}\n", inner_voice(world, at, &view)));
        out.push_str("这些是你的处境与身体，只在话头碰到时才顺嘴带一句，别当成汇报。\n");
        out
    })
}

/// 睡着了：没人点名就不开口。
pub(crate) fn asleep() -> bool {
    if !enabled() {
        return false;
    }
    with(|world, _| view(world, now()).asleep)
}

/// 腾不出手（开会、洗澡）：没人点名就看不了手机。
pub(crate) fn occupied() -> bool {
    if !enabled() {
        return false;
    }
    with(|world, _| {
        !view(world, now()).asleep && world.plan.block(schedule::minute_of(now())).busy >= 0.95
    })
}

/// 开口门槛的加价：没在看手机 +6，忙 +4，难受 +3，抑郁且不想找人 +5；想找人说话按劲头减，最多 −10。
pub(crate) fn threshold_shift() -> i16 {
    if !enabled() {
        return 0;
    }
    with(|world, _| {
        let at = now();
        let view = view(world, at);
        if view.asleep {
            return 14;
        }
        let mut shift = 0i16;
        if !view.attentive {
            shift += 6;
        }
        if view.block.busy >= 0.7 {
            shift += 4;
        }
        if world.body.discomfort >= 0.8 {
            shift += 6;
        } else if world.body.discomfort >= 0.5 {
            shift += 3;
        }
        if world.psyche.has("depression") && view.urge.want < 0.5 {
            shift += 5;
        }
        shift -= (view.urge.want * 10.0).round() as i16;
        shift.clamp(-10, 16)
    })
}

/// 打字与思考的缩放：忙、脑雾、没在看手机、抑郁，都想得久一点、敲得慢一点。
pub(crate) fn pace_scale() -> f32 {
    if !enabled() {
        return 1.0;
    }
    with(|world, _| {
        let view = view(world, now());
        let mut scale = 1.0 + view.block.busy * 0.5 + view.shape.fog * 0.4;
        if !view.attentive {
            scale += 0.3;
        }
        if world.psyche.has("depression") {
            scale += 0.3;
        }
        scale.min(2.5)
    })
}

/// 激素与病对调子的一下：轻躁狂往上抬，抑郁或心情很差往下压；其余照精神头。
pub(crate) fn register(base: super::mood::Register) -> super::mood::Register {
    if !enabled() {
        return base;
    }
    use super::mood::Register;
    with(
        |world, _| match world.psyche.conditions.first().map(|c| c.kind.as_str()) {
            Some("hypomania") => Register::Lively,
            Some("depression" | "psychosis") => Register::Calm,
            _ if world.psyche.valence < -0.4 => Register::Calm,
            _ if world.psyche.valence > 0.5 && base != Register::Calm => Register::Lively,
            _ => base,
        },
    )
}

/// 这会儿他自己想不想开口：想，就给一句理由。
pub(crate) fn outreach_due(group: &str, config: &WorldConfig, at: i64) -> Option<String> {
    if !enabled() || !config.outreach || config.outreach_per_day == 0 {
        return None;
    }
    with(|world, _| {
        if world.urge.want < config.outreach_threshold {
            return None;
        }
        let view = view(world, at);
        if view.asleep || view.block.busy >= 0.7 || !view.attentive {
            return None;
        }
        let times = world.outreach.get(group).cloned().unwrap_or_default();
        if let Some(last) = times.iter().max()
            && at - *last < config.outreach_gap_hours as i64 * 3_600
        {
            return None;
        }
        if times.iter().filter(|stamp| at - *stamp < 86_400).count()
            >= config.outreach_per_day as usize
        {
            return None;
        }
        let mut reason = world.urge.reason.clone();
        if let Some(bond) = world.social.warmest(group, at)
            && !bond.name.is_empty()
        {
            reason.push_str(&format!("；想找 {} 说", bond.name));
        }
        Some(reason)
    })
}

/// 记下这一次自己开口。
pub(crate) fn outreach_marked(group: &str, at: i64) {
    let mut store = lock();
    store
        .world
        .outreach
        .entry(group.to_string())
        .or_default()
        .push(at);
    for times in store.world.outreach.values_mut() {
        times.retain(|stamp| at - *stamp < 3 * 86_400);
    }
    store.world.psyche.last_talk = at;
    store.world.urge.want *= 0.3;
    store.dirty = true;
}

// ---------------------------------------------------------------- 往外的钩子

/// 自己开口了。
pub(crate) fn spoke(at: i64) {
    if !enabled() {
        return;
    }
    let mut store = lock();
    store.world.psyche.last_talk = at;
    store.dirty = true;
}

/// 群里的一下来，落进关系与激素；顺手记一句当时聊到的东西。聊天也能治病：
/// 被接住话、好好聊了一阵，精神上的病会松一点（见 [`World::comfort_from_talk`]）。
pub(crate) fn bond_moment(
    group: &str,
    user: &str,
    name: &str,
    kind: Bond,
    at: i64,
    moment: &str,
) {
    if !enabled() || user.is_empty() {
        return;
    }
    let mut store = lock();
    let world = &mut store.world;
    if kind == Bond::Exchanged {
        world.spoke_to.insert(group.to_string(), user.to_string());
    }
    world
        .social
        .note_moment(group, user, name, kind, at, moment);
    match kind {
        Bond::Called => {
            world.endo.poke("bond", 0.2);
            world.psyche.impulse_v += 0.05;
        }
        Bond::Replied => {
            world.endo.poke("bond", 0.4);
            world.endo.poke("reward", 0.25);
            world.psyche.positives.push(at);
            world.psyche.impulse_v += 0.08;
            world.psyche.last_talk = at;
            world.comfort_from_talk(at, name);
        }
        Bond::Exchanged => {
            world.endo.poke("bond", 0.25);
            world.comfort_from_talk(at, name);
        }
        _ => {}
    }
    store.dirty = true;
    drop(store);
    life::social_note(group, name, kind, moment);
}

/// 说了没人理：账记在上一句对着说的那个人头上。
pub(crate) fn ignored(group: &str, at: i64) {
    if !enabled() {
        return;
    }
    let mut store = lock();
    let target = store.world.spoke_to.get(group).cloned();
    let psyche = &mut store.world.psyche;
    psyche.impulse_v -= 0.04;
    if let Some(user) = target.filter(|user| !user.is_empty()) {
        store.world.social.note(group, &user, "", Bond::Ignored, at);
    }
    store.dirty = true;
}

/// 眼前开过口的人（名字），给关系那几句用。
pub(crate) fn bonds_brief(group: &str, present: &[(String, String)], at: i64) -> String {
    if !enabled() {
        return String::new();
    }
    lock().world.social.brief(group, present, at)
}

// ---------------------------------------------------------------- 后台循环

/// 哪个机器人是搭话这个号的：自己开口时要拿它的上下文与写端。
static AMBIENT_BOT: Mutex<Option<(String, String)>> = Mutex::new(None);

pub(crate) fn remember_bot(ctx: &crate::event::Context) {
    let key = (ctx.bot.platform.clone(), ctx.bot.self_id());
    let mut slot = AMBIENT_BOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.as_ref() != Some(&key) {
        *slot = Some(key);
    }
}

fn ambient_bot() -> Option<crate::plugins::oai::remind::Bot> {
    let key = AMBIENT_BOT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Some((platform, self_id)) = key
        && let Some(bot) = crate::plugins::oai::remind::bot_for(&platform, &self_id)
    {
        return Some(bot);
    }
    // 刚重启、群里还没人说话时，先借已经连着的那一个：不然要等到第一条群消息
    // 才会把账号记下来，这中间他自己想开口的那条路是断的。
    crate::plugins::oai::remind::any_bot()
}

/// 起后台循环：每 45 秒把世界走到现在，刷天气，看看要不要自己开口。只起一个。
pub(crate) fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async {
        // 先把已经落盘的世界走到现在，别等第一拍；天气也先取一次（取不到就按季节估）。
        let (city, latitude, longitude, online) = {
            let store = lock();
            (store.config.city.clone(), store.config.latitude, store.config.longitude, store.config.weather)
        };
        if online {
            let at = now();
            let fresh = Weather::fetch(&city, latitude, longitude, at).await;
            lock().world.weather = fresh;
        }
        tick_now();
        life::hello();
        life::pulse();
        flush().await;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(45)).await;
            patrol().await;
        }
    });
}

fn tick_now() {
    let at = now();
    let mut store = lock();
    tick(&mut store, at);
}

async fn patrol() {
    let Some(bot) = ambient_bot() else {
        // 还没连上（或刚重启）也要落盘：世界照常往前走，心跳不能只留在内存里。
        tick_now();
        life::pulse();
        flush().await;
        return;
    };
    let config = crate::plugins::get_config_or_default::<super::AmbientConfig>(&bot.ctx);
    configure(&config.world);
    if !config.world.enabled {
        return;
    }
    let at = now();
    // 天气半小时刷一次；刷不到就留着上一次的。
    let weather_stale = {
        let store = lock();
        store.world.weather.at == 0 || at - store.world.weather.at > 1_800
    };
    if config.world.weather && weather_stale {
        let fresh = Weather::fetch(
            &config.world.city,
            config.world.latitude,
            config.world.longitude,
            at,
        )
        .await;
        lock().world.weather = fresh;
        lock().dirty = true;
    }
    tick_now();
    life::pulse();
    flush().await;
    if !config.enabled || !config.world.outreach {
        return;
    }
    if !matches!(config.peak_stance(), super::peak::Stance::Awake) {
        return;
    }
    for group in &config.groups {
        let Some(reason) = outreach_due(group, &config.world, at) else {
            continue;
        };
        // 群里这会儿正热闹就不走这条路：正常的判定会接住想说话的劲头。
        let quiet = super::window::with_group(group, |state| {
            state
                .recent(1)
                .first()
                .is_none_or(|turn| at - turn.at >= 1_800)
        });
        let owner =
            super::window::with_group(group, |state| state.owner_active(config.owner_quiet()));
        if !quiet || owner {
            continue;
        }
        let (mgr, base) = (
            crate::plugins::oai::data::MANAGER.get().cloned(),
            super::DATA_DIR.get().cloned(),
        );
        let (Some(mgr), Some(base)) = (mgr, base) else {
            continue;
        };
        outreach_marked(group, at);
        let started = super::window::with_group(group, super::window::GroupState::request_outreach);
        info!(target: LOG_TARGET, "群 {group} 他自己想开口：{reason}");
        if !started {
            continue;
        }
        let (ctx, writer, group) = (bot.ctx.clone(), bot.writer.clone(), group.clone());
        tokio::spawn(async move {
            if let Err(error) = super::consider(&ctx, &writer, &mgr, &group, &base).await {
                warn!(target: LOG_TARGET, "群 {group} 自己开口失败：{error:#}");
            }
        });
    }
}

/// 正常停机：把世界走到此刻，记下停机时刻与「这次是好好收的」，再落盘。
///
/// 被强杀时来不及走到这里，`running` 会留在 `true`，下次启动据此认出上一次没收尾。
pub(crate) async fn shutdown() {
    {
        let mut store = lock();
        let at = now();
        tick(&mut store, at);
        store.world.session.running = false;
        store.world.session.stop_at = at;
        store.world.session.beat_at = at;
        store.world.session.last_exit = "graceful".into();
        store.dirty = true;
    }
    flush().await;
    info!(target: LOG_TARGET, "沙盒世界已收好，下次从这里接着走");
}

/// 把世界写出去；没有改动时不碰磁盘。
pub(crate) async fn flush() {
    let payload = {
        let mut store = lock();
        if !store.dirty {
            return;
        }
        store.dirty = false;
        store.path.clone().map(|path| {
            (
                path,
                serde_json::to_string(&store.world).unwrap_or_default(),
            )
        })
    };
    let Some((path, json)) = payload else {
        return;
    };
    if json.is_empty() {
        return;
    }
    if let Err(error) = crate::storage::write_atomic_async(path, json.into_bytes()).await {
        warn!(target: LOG_TARGET, "写入沙盒世界失败：{error}");
    }
}

/// 控制台看的那一份。
pub(crate) fn report() -> serde_json::Value {
    use serde_json::json;
    with(|world, config| {
        let at = now();
        let view = view(world, at);
        let age = world.profile.age(schedule::date(at));
        let endo = [
            ("皮质醇", world.endo.cortisol),
            ("多巴胺", world.endo.dopamine),
            ("血清素", world.endo.serotonin),
            ("催产素", world.endo.oxytocin),
            ("甲状腺", world.endo.thyroid),
            ("睾酮", world.endo.testosterone),
            ("褪黑素", world.endo.melatonin),
            ("肾上腺素", world.endo.adrenaline),
            ("胰岛素", world.endo.insulin),
            ("内啡肽", world.endo.endorphin),
        ]
        .into_iter()
        .map(|(name, level)| json!({ "name": name, "level": (level * 100.0).round() as u32 }))
        .collect::<Vec<_>>();
        let conditions = view
            .ailments
            .iter()
            .chain(view.minds.iter())
            .cloned()
            .collect::<Vec<_>>();
        let session = json!({
            "boot_at": world.session.boot_at,
            "boot_clock": format!("{} {}", schedule::date_of(world.session.boot_at).chars().skip(5).collect::<String>(), schedule::clock(schedule::minute_of(world.session.boot_at))),
            "last_beat": world.session.beat_at,
            "last_stop": world.session.stop_at,
            "last_exit": world.session.last_exit,
            "running": world.session.running,
            "starts": world.session.starts,
            "offline_seconds": world.session.last_offline,
            "offline_text": human_span(world.session.last_offline),
            "offline_total": world.session.offline_total,
            "offline_from": world.session.last_offline_from,
            "offline_to": world.session.last_offline_to,
            "lost_seconds": world.session.lost,
            "recap": world.session.recap,
            "recap_at": world.session.recap_at,
        });
        let days: Vec<serde_json::Value> = world
            .days
            .iter()
            .rev()
            .take(14)
            .map(|day| {
                json!({
                    "date": day.date,
                    "summary": day.summary,
                    "mood": day.mood,
                    "weather": day.weather,
                    "valence": day.valence,
                })
            })
            .collect();
        json!({
            "now": at,
            "clock": schedule::clock(schedule::minute_of(at)),
            "weekday": weekday(at),
            "block": if view.asleep { "睡着".to_string() } else { view.block.label() },
            "holiday": world.plan.holiday_name,
            "busy": view.block.busy,
            "attentive": view.attentive,
            "asleep": view.asleep,
            "age": age,
            "height": world.profile.height_cm,
            "weight": world.body.weight_kg,
            "job": world.profile.job,
            "feelings": view.feelings,
            "conditions": conditions,
            "emotion": view.emotion,
            "style": view.style,
            "valence": world.psyche.valence,
            "arousal": world.psyche.arousal,
            "sleep_debt_h": world.body.sleep_debt_h,
            "endo": endo,
            "weather": world.weather.describe(),
            "weather_synthetic": world.weather.synthetic,
            "wallet": world.wallet.describe(),
            "story": world.story.brief(),
            "thought": inner_voice(world, at, &view),
            "care_at": world.last_care,
            "social": world.social.groups.iter().map(|(group, people)| (group.clone(), people.values().filter(|bond| !bond.name.is_empty()).map(|bond| json!({
                "name": bond.name,
                "tier": social::tier(bond),
                "affinity": bond.affinity,
                "familiarity": bond.familiarity,
                "trust": bond.trust,
                "friction": bond.friction,
                "last_moment": bond.last_moment,
            })).collect::<Vec<_>>())).collect::<HashMap<_, _>>(),
            "journal": world.journal.iter().rev().take(12).map(|h| json!({
                "clock": format!("{} {}", schedule::date_of(h.at).chars().skip(5).collect::<String>(), schedule::clock(schedule::minute_of(h.at))),
                "text": h.text,
                "valence": h.valence,
            })).collect::<Vec<_>>(),
            "session": session,
            "days": days,
            "urge": { "want": world.urge.want, "kind": world.urge.kind, "reason": world.urge.reason },
            "outreach": world.outreach.iter().map(|(group, times)| (group.clone(), times.len())).collect::<HashMap<_, _>>(),
            "drama": config.drama,
            "city": config.city,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn start() -> i64 {
        // 2026-12-02（周三）00:05 本机时区。
        chrono::Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 2)
                    .unwrap()
                    .and_hms_opt(0, 5, 0)
                    .unwrap(),
            )
            .single()
            .unwrap()
            .timestamp()
    }

    #[test]
    fn three_days_of_living_never_breaks_and_always_says_something() {
        let mut world = World {
            drama: 1.0,
            ..World::default()
        };
        let mut at = start();
        for _ in 0..(3 * 24 * 12) {
            world.step(300.0, at);
            at += 300;
        }
        // 日程盖满整天、首尾相接。
        let mut minute = 0;
        for block in &world.plan.blocks {
            assert_eq!(block.from, minute, "blocks must be contiguous");
            assert!(block.to > block.from);
            minute = block.to;
        }
        assert_eq!(minute, 1440);
        assert!(!world.journal.is_empty(), "a living person has a journal");
        assert!(world.journal.iter().any(|h| h.text.contains("醒了")));
        assert!(world.days.len() >= 2, "each finished day leaves a memory");
        assert!(world.days.iter().all(|day| !day.summary.is_empty()));
        let recap = world.recap_between(start(), start() + 2 * 86_400);
        assert!(!recap.is_empty(), "a long gap can be told back");
        // 所有数都还是数，没走出界。
        for value in [
            world.psyche.valence,
            world.endo.cortisol,
            world.endo.dopamine,
            world.body.weight_kg,
        ] {
            assert!(value.is_finite());
        }
        let glance = view(&world, at - 300);
        assert!(!glance.emotion.is_empty());
        assert!(world.wallet.balance < 3_200, "he eats, so he spends");
        // 饭记在饭点那一段里，不是段尾之后；到了晚上不该渴成 1.0。
        let weekday = chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let plan = schedule::build(weekday, &Profile::default(), &weather::synthetic(0), 0.0);
        let lunch = plan.blocks.iter().find(|b| b.doing == "在吃午饭").unwrap();
        let meal = plan
            .events
            .iter()
            .find(|e| matches!(e.kind, Kind::Meal { .. }) && e.at >= lunch.from)
            .unwrap();
        assert!(meal.at <= lunch.to, "{meal:?} {lunch:?}");
        assert!(world.body.thirst < 0.6, "he drinks water at his desk: {}", world.body.thirst);
        assert!(world.body.discomfort < 0.7, "an ordinary day is not agony: {}", world.body.discomfort);
    }

    #[test]
    fn a_long_shutdown_is_walked_through_and_told_back() {
        let from = start() + 5 * 86_400;
        let at = from + 10 * 86_400;
        let mut store = Store {
            path: None,
            world: World {
                started_at: from - 86_400,
                last_tick: from,
                drama: 1.0,
                ..World::default()
            },
            config: WorldConfig::default(),
            dirty: false,
            pending_recap: Some(from),
        };
        tick(&mut store, at);
        assert_eq!(store.world.last_tick, at);
        assert!(store.world.days.len() >= 9, "{:?}", store.world.days.len());
        assert!(
            !store.world.session.recap.is_empty(),
            "a ten-day gap should be told back"
        );
        assert_eq!(store.world.session.lost, 0);
        assert_eq!(store.world.session.recap_at, at);

        // 超过上限的那一段不逐分钟重演，但要留个记号，别当作全记得。
        let mut old = Store {
            path: None,
            world: World {
                started_at: from - 86_400,
                last_tick: from,
                drama: 1.0,
                ..World::default()
            },
            config: WorldConfig {
                catchup_days: 30,
                ..WorldConfig::default()
            },
            dirty: false,
            pending_recap: Some(from),
        };
        tick(&mut old, from + 400 * 86_400);
        assert!(old.world.session.lost > 0);
        assert!(old.world.session.recap.contains("没记清"));
    }

    #[test]
    fn durations_read_like_a_person_wrote_them() {
        assert_eq!(human_span(0), "一会儿");
        assert_eq!(human_span(90), "2 分钟");
        assert_eq!(human_span(3 * 3_600 + 20 * 60), "3 小时 20 分");
        assert_eq!(human_span(9 * 86_400 + 4 * 3_600), "9 天 4 小时");
    }

    #[test]
    fn plan_covers_a_weekday_and_a_weekend_in_any_weather() {
        use chrono::Datelike as _;
        for day in 2..=8 {
            let date = chrono::NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
            for weather in [
                Weather {
                    temp: 31.0,
                    code: 0,
                    ..Weather::default()
                },
                Weather {
                    temp: 3.0,
                    code: 61,
                    rain: 3.0,
                    ..Weather::default()
                },
            ] {
                let plan = schedule::build(date, &Profile::default(), &weather, 0.6);
                let mut minute = 0;
                for block in &plan.blocks {
                    assert_eq!(block.from, minute, "{date:?} {weather:?}");
                    minute = block.to;
                }
                assert_eq!(minute, 1440, "{date:?}");
                assert_eq!(plan.weekend, date.weekday().number_from_monday() >= 6);
                assert!(plan.events.windows(2).all(|pair| pair[0].at <= pair[1].at));
            }
        }
    }

    #[test]
    fn a_lonesome_evening_really_wants_to_talk() {
        let psyche = Psyche::default();
        let endo = Endocrine::default();
        let idle = Block { busy: 0.2, phone: 0.8, ..Block::default() };
        let evening = psyche.urge(&Profile::default(), &endo, 0.0, 20.0, &idle, None);
        assert!(evening.want >= 0.55, "{}", evening.want);
        assert_eq!(evening.kind, "lonely");
        // 刚聊过、又在忙着：不想。
        let busy = Block { busy: 0.8, ..Block::default() };
        let working = psyche.urge(&Profile::default(), &endo, 0.0, 2.0, &busy, None);
        assert!(working.want < 0.4, "{}", working.want);
        // 碰上大好事想得瑟。
        let good = Happening { at: 0, text: "排位赢了三把".into(), valence: 0.4 };
        let sharing = psyche.urge(&Profile::default(), &endo, 0.0, 1.0, &idle, Some(&good));
        assert!(sharing.want >= 0.55 && sharing.kind == "share", "{}", sharing.want);
    }

    #[test]
    fn talking_heals_faster_than_moping() {
        let at = start();
        let mut lonely = World {
            drama: 1.0,
            ..World::default()
        };
        lonely.psyche.conditions.push(body::Condition {
            kind: "depression".into(),
            name: "抑郁发作".into(),
            since: at,
            progress: 0.0,
            days: 10.0,
            severity: 0.8,
            symptoms: vec![],
            medicated: false,
        });
        let mut talked = lonely.clone();
        talked.endo.oxytocin = 1.6;
        talked.psyche.positives = vec![at; 5];
        let shape = Endocrine::default().shape(&Profile::default());
        for world in [&mut lonely, &mut talked] {
            let support = world.support(at);
            let body = world.body.clone();
            world.psyche.step(
                86_400.0,
                at,
                &Profile::default(),
                &body,
                &shape,
                &Block::default(),
                0.0,
                0.0,
                support,
            );
        }
        assert!(talked.psyche.conditions[0].progress > lonely.psyche.conditions[0].progress * 1.5);
    }
}
