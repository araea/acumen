//! 抖音开播提醒：按群盯主播，状态变化时可同时发到本机 Android 通知栏。
//!
//! 只查直播状态，不取流、不登录、不进直播间。抖音网页端有个公开的房间状态接口
//! （`webcast/room/web/enter`），带上先访问一次直播间首页拿到的 `ttwid` cookie 即可，
//! 返回里 `data.data[0].status == 2` 是在播，4 是没播。参考了 DouyinLiveRecorder 的
//! 抖音状态查询；它为了取流还算 `a_bogus`，这里只认状态，实测不需要那层签名。
//!
//! 配置按群分：`[[live_remind.targets]]` 写一个群，群里挂要盯的主播（名字 + 直播间号）。
//! 直播间号就是 `live.douyin.com/<数字>` 里的数字。首次轮询只记基线不推送，
//! 免得刚上线时把已经在播的当成「刚开播」；之后连续两轮读到新状态才发提醒。
//!
//! 文案只有 `{name}` 一个占位符。多个群盯同一个直播间时各发各的，手机只通知一次。
//!
//! 轮询任务注册在 `on_init`：这个钩子在插件「运行时被启用」时会被框架补跑一次
//! （`ctl on` / 控制台开关都走这条路），所以开着开关改完配置、或半路才打开插件都能立刻
//! 轮询，不必重启。发送不靠连接建立时抓来的 writer，而是在要发时从已连上的账号里现取
//! 一条线路（与潜水清理后台任务同法），于是运行时启用的插件也发得出去。
//!
//! 控制台有一块专用面板（`GET /api/live_remind` 等），按群管理主播、看开播状态、试发、
//! 改文案都在那里；本模块导出 [`panel_data`]、[`probe_room`]、[`snapshot`]、[`send_to`]
//! 供它调用。

use crate::adapters::satori::{LockedWriter, send_msg};
use crate::event::Context;
use crate::plugins::{PluginConfig, PluginError, get_config_or_default};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const LOG_TARGET: &str = "Plugin/LiveRemind";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

/// 调度器的最小检查粒度。真正的查询间隔由配置决定，在 `tick` 里用时间戳判断，
/// 这样改 `poll_seconds` 不必重启。
const TICK_SECONDS: u64 = 15;
/// 再密也没意义：主播开播的粒度就是分钟级，别给抖音添麻烦。
const MIN_POLL_SECONDS: u64 = 30;

// ==================== 配置 ====================

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    /// 多久查一次（秒，最小 30）。
    poll_seconds: u64,
    /// 向运行知微的手机发系统通知，不依赖群聊连接。
    phone_notifications: bool,
    /// 要推送的群，每个群各自挂要盯的主播。
    targets: Vec<Target>,
    /// 开播文案；可用 {name}。
    start_text: String,
    /// 下播文案；可用 {name}。
    end_text: String,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Target {
    /// 群号。
    group: String,
    streamers: Vec<Streamer>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Streamer {
    /// 提醒里显示的名字，随便写，比如「大司马解说」。
    name: String,
    /// 直播间号，`live.douyin.com/<rid>` 里的那串数字。
    rid: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_seconds: 60,
            phone_notifications: false,
            targets: Vec::new(),
            start_text: "🔴 {name} 开播了".into(),
            end_text: "⚪ {name} 下播了".into(),
        }
    }
}

impl PluginConfig for Config {
    const NAME: &'static str = "live_remind";

    fn check(&self) -> Result<(), String> {
        let mut groups = HashSet::new();
        for target in &self.targets {
            let group = target.group.trim();
            if group.is_empty() {
                return Err("开播提醒：每个推送目标都要填群号".into());
            }
            if !groups.insert(group) {
                return Err(format!("开播提醒：群 {group} 重复了"));
            }
            let mut rooms = HashSet::new();
            for streamer in &target.streamers {
                if streamer.rid.trim().is_empty() {
                    return Err(format!("开播提醒：{} 的直播间号不能留空", streamer.name));
                }
                if !streamer.rid.chars().all(|c| c.is_ascii_digit()) {
                    return Err(format!(
                        "开播提醒：直播间号只能是数字（{} = {}）",
                        streamer.name, streamer.rid
                    ));
                }
                if !rooms.insert(&streamer.rid) {
                    return Err(format!(
                        "开播提醒：群 {group} 里的直播间 {} 重复了",
                        streamer.rid
                    ));
                }
            }
        }
        Ok(())
    }
}

fn load_config(ctx: &Context) -> Config {
    get_config_or_default::<Config>(ctx)
}

fn render(template: &str, name: &str) -> String {
    template.replace("{name}", name)
}

/// 后台插件，没有群指令；开关走 `ctl on/off live_remind` 或控制台开关。
pub fn handle(
    ctx: Context,
    _writer: LockedWriter,
) -> BoxFuture<'static, Result<Option<Context>, PluginError>> {
    Box::pin(async { Ok(Some(ctx)) })
}

// ==================== 抖音直播状态 ====================

/// 访问直播间首页拿到的 ttwid。抖音的风控会让它失效，失败或空响应时清掉重取。
static TTWID: Mutex<Option<String>> = Mutex::new(None);

async fn refresh_ttwid() -> Result<String, PluginError> {
    let resp = crate::http::client()
        .get("https://live.douyin.com/")
        .header(reqwest::header::USER_AGENT, UA)
        .header(reqwest::header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9")
        .send()
        .await?;
    let mut found = None;
    for value in &resp.headers().get_all(reqwest::header::SET_COOKIE) {
        let Ok(header) = value.to_str() else {
            continue;
        };
        for cookie in header.split(';') {
            if let Some((key, value)) = cookie.trim().split_once('=')
                && key == "ttwid"
            {
                found = Some(value.to_string());
            }
        }
    }
    found.ok_or_else(|| "抖音首页未返回 ttwid".into())
}

fn clear_ttwid() {
    *TTWID.lock().unwrap() = None;
}

async fn current_ttwid() -> Result<String, PluginError> {
    if let Some(value) = TTWID.lock().unwrap().clone() {
        return Ok(value);
    }
    let value = refresh_ttwid().await?;
    *TTWID.lock().unwrap() = Some(value.clone());
    Ok(value)
}

/// 一次房间查询拿到的全部信息：在播状态、主播昵称、直播标题。
/// 控制台「检查开播状态 / 识别主播」用得到，轮询只取 `live`。
#[derive(Debug, Clone)]
pub struct RoomInfo {
    /// 是否正在直播。
    pub live: bool,
    /// 抖音上的主播昵称（用来自动填写提醒里的名字）。
    pub nickname: Option<String>,
    /// 当前直播标题。
    pub title: Option<String>,
}

/// 查一个直播间。`browser_*` 那几个参数不能少，少了抖音会回一个 200 空串。
/// 失败（风控 / 空响应 / 坏 JSON）时清掉 ttwid 重取，最多两次。
pub async fn probe_room(rid: &str) -> Result<RoomInfo, PluginError> {
    for _ in 0..2 {
        let cookie = current_ttwid().await?;
        let url = format!(
            "https://live.douyin.com/webcast/room/web/enter/?aid=6383&app_name=douyin_web&live_id=1&device_platform=web&language=zh-CN&browser_language=zh-CN&browser_platform=Win32&browser_name=Chrome&browser_version=120.0.0.0&enter_from=web_page&web_rid={rid}"
        );
        let resp = crate::http::client()
            .get(&url)
            .header(reqwest::header::USER_AGENT, UA)
            .header(reqwest::header::REFERER, "https://live.douyin.com/")
            .header(reqwest::header::COOKIE, format!("ttwid={cookie}"))
            .send()
            .await?;
        let bytes = resp.error_for_status()?.bytes().await?;
        if bytes.is_empty() {
            clear_ttwid();
            continue;
        }
        let Ok(json) = serde_json::from_slice::<Value>(&bytes) else {
            clear_ttwid();
            continue;
        };
        if json.get("status_code").and_then(Value::as_i64) != Some(0) {
            clear_ttwid();
            continue;
        }
        let Some(room) = json
            .get("data")
            .and_then(|d| d.get("data"))
            .and_then(|rooms| rooms.get(0))
        else {
            return Err(format!("直播间 {rid} 没有返回房间数据").into());
        };
        let live = match room.get("status").and_then(Value::as_i64) {
            Some(2) => true,
            Some(4) => false,
            status => return Err(format!("直播间 {rid} 返回未知状态：{status:?}").into()),
        };
        let nickname = json
            .pointer("/data/user/nickname")
            .and_then(|v| v.as_str())
            .map(String::from);
        let title = room.get("title").and_then(|v| v.as_str()).map(String::from);
        return Ok(RoomInfo {
            live,
            nickname,
            title,
        });
    }
    Err(format!("直播间 {rid} 的状态查询连续两次失败").into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Live {
    Yes,
    No,
}

async fn query_live(rid: &str) -> Result<Live, PluginError> {
    Ok(if probe_room(rid).await?.live {
        Live::Yes
    } else {
        Live::No
    })
}

// ==================== 状态与轮询 ====================

struct RoomState {
    confirmed: Live,
    pending: Option<Live>,
}

impl RoomState {
    /// 查询失败或回到原状态时中断确认，避免接口短暂抖动产生反复开播/下播。
    fn observe(&mut self, live: Option<Live>) -> Option<Live> {
        let next = live.filter(|&live| live != self.confirmed);
        if let Some(live) = next
            && self.pending == next
        {
            self.confirmed = live;
            self.pending = None;
            return Some(live);
        }
        self.pending = next;
        None
    }
}

/// 每个直播间的确认状态。键是直播间号，所以多个群盯同一间也只记一份。
static STATES: OnceLock<Mutex<HashMap<String, RoomState>>> = OnceLock::new();

fn states() -> &'static Mutex<HashMap<String, RoomState>> {
    STATES.get_or_init(|| Mutex::new(HashMap::new()))
}

static SCHEDULED: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);
static LAST_POLL: AtomicI64 = AtomicI64::new(0);

struct RunGuard;

impl Drop for RunGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// 后台任务没有事件可回，借现成的一条登录线路发消息（与潜水清理同法）。
fn link(ctx: &Context) -> Option<(Context, LockedWriter)> {
    let (bot, writer) = crate::adapters::satori::logins().into_iter().next()?;
    let mut send_ctx = ctx.clone();
    send_ctx.bot = bot;
    Some((send_ctx, writer))
}

/// 往指定群发一条提醒。轮询与控制台「试发」共用，出去前统一过发送流水线与路由。
pub async fn send_to(ctx: &Context, group: &str, text: String) -> Result<(), PluginError> {
    let Some((send_ctx, writer)) = link(ctx) else {
        return Err("还没有连上的账号，提醒暂时发不出去".into());
    };
    send_msg(&send_ctx, writer, Some(group), None, text).await
}

/// 通知留在本机，同一直播间的最新状态替换旧通知，不启动抖音。
async fn notify_phone(rid: &str, text: &str) -> Result<(), PluginError> {
    let mut command = tokio::process::Command::new("termux-notification");
    command
        .args([
            "--id",
            &format!("acumen-live-{rid}"),
            "--title",
            "知微 · 开播提醒",
            "--content",
            text,
        ])
        .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(4), command.output())
        .await
        .map_err(|_| "Termux:API 没有响应，请确认已安装同源的 Termux:API 应用并允许通知")?
        .map_err(|error| {
            format!("无法运行 termux-notification（请先 pkg install termux-api）：{error}")
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() || !stdout.trim().is_empty() || !stderr.trim().is_empty() {
        return Err(format!(
            "Termux 通知失败（{}）：{} {}",
            output.status,
            stdout.trim(),
            stderr.trim()
        )
        .into());
    }
    Ok(())
}

pub async fn test_phone_notification() -> Result<(), PluginError> {
    notify_phone("preview", "通知测试：不需要打开抖音。").await
}

/// 在 `on_init` 注册轮询任务，而不是 `on_connected`：
/// 后者只在连接建立时对「当时已启用」的插件触发一次，运行时才打开的插件不会补跑；
/// 前者由框架在运行时启用时（`ctl on` / 控制台开关）补跑，改配置或半路启用都能立即生效。
pub fn on_init(ctx: Context) -> BoxFuture<'static, Result<(), PluginError>> {
    Box::pin(async move {
        if SCHEDULED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let config = load_config(&ctx);
        info!(
            target: LOG_TARGET,
            "开播提醒已就位：每 {} 秒查一次，推送目标 {} 个群，手机通知{}",
            config.poll_seconds.max(MIN_POLL_SECONDS),
            config.targets.len(),
            if config.phone_notifications { "已开启" } else { "未开启" }
        );

        let poll_ctx = ctx.clone();
        ctx.scheduler
            .clone()
            .add_interval(Duration::from_secs(TICK_SECONDS), move || {
                let ctx = poll_ctx.clone();
                async move { tick(ctx).await }
            });
        Ok(())
    })
}

async fn tick(ctx: Context) {
    let config = load_config(&ctx);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _guard = RunGuard;
    if !config.enabled
        || config
            .targets
            .iter()
            .all(|target| target.streamers.is_empty())
    {
        states().lock().unwrap().clear();
        return;
    }

    let now = chrono::Utc::now().timestamp();
    let elapsed = (now - LAST_POLL.load(Ordering::Relaxed)).max(0) as u64;
    if elapsed < config.poll_seconds.max(MIN_POLL_SECONDS) {
        return;
    }
    LAST_POLL.store(now, Ordering::Relaxed);

    // 即使查失败，同一直播间也只查一次；失败不会当成下播。
    let mut results = HashMap::new();
    for streamer in config.targets.iter().flat_map(|target| &target.streamers) {
        let rid = streamer.rid.as_str();
        if results.contains_key(rid) {
            continue;
        }
        let live = match query_live(rid).await {
            Ok(live) => Some(live),
            Err(error) => {
                warn!(target: LOG_TARGET, "查询「{}」({rid}) 失败：{error}", streamer.name);
                None
            }
        };
        results.insert(rid, live);
    }

    let changes = confirm_changes(&mut states().lock().unwrap(), &results);
    for (rid, live) in &changes {
        info!(target: LOG_TARGET, "直播间 {rid} 已确认{}", if *live == Live::Yes { "开播" } else { "下播" });
    }
    let notices = build_notices(&config, &changes);
    // 两条投递链路互不等待，群聊没连上也能照常发手机通知。
    tokio::join!(
        async {
            for (rid, text) in notices.phone {
                if let Err(error) = notify_phone(rid, &text).await {
                    warn!(target: LOG_TARGET, "直播间 {rid} 手机通知失败：{error}");
                }
            }
        },
        async {
            for (group, rid, text) in notices.groups {
                if let Err(error) = send_to(&ctx, group, text).await {
                    warn!(target: LOG_TARGET, "向群 {group} 推送直播间 {rid} 的状态失败：{error}");
                }
            }
        },
    );
}

fn confirm_changes<'a>(
    states: &mut HashMap<String, RoomState>,
    results: &HashMap<&'a str, Option<Live>>,
) -> HashMap<&'a str, Live> {
    states.retain(|rid, _| results.contains_key(rid.as_str()));
    let mut changes = HashMap::new();
    for (&rid, &live) in results {
        if let Some(state) = states.get_mut(rid) {
            if let Some(confirmed) = state.observe(live) {
                changes.insert(rid, confirmed);
            }
        } else if let Some(confirmed) = live {
            // 第一次看到只记基线，不推送。
            states.insert(
                rid.into(),
                RoomState {
                    confirmed,
                    pending: None,
                },
            );
        }
    }
    changes
}

#[derive(Default)]
struct Notices<'a> {
    groups: Vec<(&'a str, &'a str, String)>,
    phone: Vec<(&'a str, String)>,
}

fn build_notices<'a>(config: &'a Config, changes: &HashMap<&str, Live>) -> Notices<'a> {
    let mut notices = Notices::default();
    let mut seen_groups = HashSet::new();
    let mut seen_rooms = HashSet::new();
    for target in &config.targets {
        let group = target.group.trim();
        for streamer in &target.streamers {
            let rid = streamer.rid.as_str();
            let Some(&live) = changes.get(rid) else {
                continue;
            };
            let template = if live == Live::Yes {
                &config.start_text
            } else {
                &config.end_text
            };
            let name = if streamer.name.trim().is_empty() {
                rid
            } else {
                &streamer.name
            };
            let text = render(template, name);
            if text.trim().is_empty() {
                continue;
            }
            if config.phone_notifications && seen_rooms.insert(rid) {
                notices.phone.push((rid, text.clone()));
            }
            if seen_groups.insert((group, rid)) {
                notices.groups.push((group, rid, text));
            }
        }
    }
    notices
}

// ==================== 控制台接口 ====================

/// 控制台面板的读数：当前配置、默认值、上次轮询时间与各直播间上次查到的状态。
pub fn panel_data(ctx: &Context) -> Value {
    let config = load_config(ctx);
    let (last_poll, states) = snapshot();
    let defaults = Config::default();
    json!({
        "enabled": config.enabled,
        "phone_notifications": config.phone_notifications,
        "poll_seconds": config.poll_seconds,
        "start_text": config.start_text,
        "end_text": config.end_text,
        "targets": config.targets,
        "min_poll_seconds": MIN_POLL_SECONDS,
        "tick_seconds": TICK_SECONDS,
        "defaults": {
            "phone_notifications": defaults.phone_notifications,
            "poll_seconds": defaults.poll_seconds,
            "start_text": defaults.start_text,
            "end_text": defaults.end_text,
        },
        "sample_name": "大司马解说",
        "states": states,
        "last_poll": last_poll,
        "now": chrono::Utc::now().timestamp(),
    })
}

/// 每个直播间上次查到的状态，以及上次轮询时间。给面板画「现在的情况」用，不额外联网。
pub fn snapshot() -> (i64, Value) {
    let states = states().lock().unwrap();
    let map: serde_json::Map<String, Value> = states
        .iter()
        .map(|(rid, state)| {
            (
                rid.clone(),
                Value::from(if state.confirmed == Live::Yes {
                    "live"
                } else {
                    "off"
                }),
            )
        })
        .collect();
    (LAST_POLL.load(Ordering::Relaxed), Value::Object(map))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_text_replaces_name() {
        assert_eq!(
            render("🔴 {name} 开播了", "大司马解说"),
            "🔴 大司马解说 开播了"
        );
        assert_eq!(render("", "大司马"), "");
    }

    #[test]
    fn config_rejects_non_numeric_rid() {
        let config = Config {
            enabled: true,
            targets: vec![Target {
                group: "123".into(),
                streamers: vec![Streamer {
                    name: "主播".into(),
                    rid: "abc".into(),
                }],
            }],
            ..Config::default()
        };
        assert!(config.check().is_err());
    }

    #[test]
    fn each_group_and_the_phone_get_one_notice_for_a_shared_room() {
        let streamer = Streamer {
            name: "大司马".into(),
            rid: "627".into(),
        };
        let config = Config {
            phone_notifications: true,
            targets: vec![
                Target {
                    group: "群A".into(),
                    streamers: vec![streamer.clone(), streamer.clone()],
                },
                Target {
                    group: "群B".into(),
                    streamers: vec![streamer.clone()],
                },
            ],
            ..Config::default()
        };
        assert!(config.check().is_err());
        let changes = HashMap::from([("627", Live::No)]);
        let notices = build_notices(&config, &changes);
        assert_eq!(
            notices.groups.iter().map(|n| n.0).collect::<Vec<_>>(),
            ["群A", "群B"]
        );
        assert_eq!(notices.phone, [("627", "⚪ 大司马 下播了".into())]);
        let disabled = Config {
            phone_notifications: false,
            ..config
        };
        let notices = build_notices(&disabled, &changes);
        assert_eq!(notices.groups.len(), 2);
        assert!(notices.phone.is_empty());
    }

    #[test]
    fn only_two_consecutive_new_readings_emit_a_transition() {
        let mut states = HashMap::new();
        let mut poll = |live| confirm_changes(&mut states, &HashMap::from([("627", live)]));
        for live in [
            Some(Live::Yes),
            Some(Live::No),
            None,
            Some(Live::No),
            Some(Live::Yes),
            Some(Live::No),
        ] {
            assert!(poll(live).is_empty());
        }
        assert_eq!(poll(Some(Live::No)), HashMap::from([("627", Live::No)]));
        for live in [
            Some(Live::No),
            Some(Live::Yes),
            Some(Live::No),
            Some(Live::No),
        ] {
            assert!(poll(live).is_empty());
        }
        assert!(poll(Some(Live::Yes)).is_empty());
        assert_eq!(poll(Some(Live::Yes)), HashMap::from([("627", Live::Yes)]));
    }

    /// 真接口冒烟：默认不跑，`cargo test plugins::live_remind::tests::real_douyin_status -- --ignored --nocapture`。
    #[tokio::test]
    #[ignore = "需要访问抖音，手工跑"]
    async fn real_douyin_status() {
        for rid in ["627858614", "39719844720"] {
            let info = probe_room(rid).await.expect("查抖音直播状态失败");
            println!(
                "直播间 {rid}：在播={} 主播={:?} 标题={:?}",
                info.live, info.nickname, info.title
            );
        }
    }
}
