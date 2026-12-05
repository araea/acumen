//! Shared read-only warehouse collector, local register and opt-in WeChat delivery.
pub(crate) mod ledger_view;
mod card;
mod register;
mod sequence;
pub(crate) mod shift_report;
mod warehouse;
mod wechat;

use crate::adapters::satori::LockedWriter;
use crate::event::Context;
use crate::plugins::{PluginConfig, PluginError, get_config_or_default};
use chrono::{DateTime, Utc};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Mutex as AsyncMutex;
use warehouse::Warehouse;

const LOG: &str = "Plugin/GLES";
// Deliberately retained: existing private source files, SQLite, scan.lock and seen state.
const DATA_DIR: &str = "kanban_remind";
const TICK: Duration = Duration::from_secs(10);
const SCAN_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_SENDS: usize = 10;
const STATE_ERROR: Failure = Failure("无法读写去重状态；已暂停发送");
const BUSY: Failure = Failure("另一次查询正在进行");
const CANCELLED: Failure = Failure("配置已变化或已停用，本轮停止发送");
const UNCONFIRMED: Failure = Failure("请在本机配置唯一微信目标，并确认其获准接收");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Failure(pub &'static str);
pub(super) type Result<T> = std::result::Result<T, Failure>;

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    enabled: bool,
    reminders_enabled: bool,
    ledger_enabled: bool,
    shift_report_enabled: bool,
    trial_mode: bool,
    poll_seconds: u64,
    lookback_hours: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            reminders_enabled: true,
            ledger_enabled: false,
            shift_report_enabled: false,
            trial_mode: false,
            poll_seconds: 120,
            lookback_hours: 24,
        }
    }
}

impl PluginConfig for Config {
    const NAME: &'static str = "gles";

    fn check(&self) -> std::result::Result<(), String> {
        if self.enabled && !self.trial_mode && !self.ledger_enabled && !self.reminders_enabled {
            return Err("GLES：至少启用台账或微信提醒".into());
        }
        if self.shift_report_enabled && !self.ledger_enabled {
            return Err("GLES：班报需要开启自动记录到台账".into());
        }
        if !(30..=3600).contains(&self.poll_seconds) || !(1..=72).contains(&self.lookback_hours) {
            return Err("GLES：poll_seconds 须为 30–3600，lookback_hours 须为 1–72".into());
        }
        Ok(())
    }
}

impl Config {
    fn sends_reminders(&self) -> bool {
        self.enabled && self.reminders_enabled && !self.trial_mode
    }
    fn sends_shift(&self) -> bool {
        self.enabled && self.ledger_enabled && self.shift_report_enabled && !self.trial_mode
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    base_url: String,
    factory: String,
    storage: String,
    wifi_ssid: String,
    wifi_bssid: String,
    #[serde(default = "wlan0")]
    wifi_interface: String,
    suppliers: [Supplier; 3],
    #[serde(default)]
    demand_time_field: String,
    #[serde(default)]
    wechat: Wechat,
}

fn wlan0() -> String {
    "wlan0".to_string()
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Supplier {
    code: String,
    label: String,
}

#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Wechat {
    sender_id: String,
    channel_id: String,
    recipient_id: String,
    confirmed: bool,
}

impl Wechat {
    fn validate(&self) -> Result<()> {
        let group = !self.channel_id.is_empty();
        let direct = !self.recipient_id.is_empty();
        if !self.confirmed
            || group == direct
            || !wx_id(&self.sender_id)
            || self.sender_id.contains('@')
            || (group && (!wx_id(&self.channel_id) || !self.channel_id.ends_with("@chatroom")))
            || (direct && (!wx_id(&self.recipient_id) || self.recipient_id.contains('@')))
        {
            return Err(UNCONFIRMED);
        }
        Ok(())
    }
}

fn wx_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 120
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.@".contains(&b))
}

impl Profile {
    fn origin(&self) -> Result<reqwest::Url> {
        let bad = Failure("base_url 须为仓库私网 IPv4 的 HTTP(S) 基址，不含路径或凭据");
        let url = reqwest::Url::parse(&self.base_url).map_err(|_| bad)?;
        if !matches!(url.scheme(), "http" | "https")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
            || !matches!(url.host(), Some(url::Host::Ipv4(ip)) if ip.is_private())
        {
            return Err(bad);
        }
        Ok(url)
    }

    fn validate(&self) -> Result<()> {
        self.origin()?;
        let codes: std::collections::BTreeSet<_> = self.suppliers.iter().map(|s| &s.code).collect();
        let numeric =
            |value: &str, len| value.len() == len && value.bytes().all(|b| b.is_ascii_digit());
        let word = |value: &str| {
            !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        };
        if !numeric(&self.factory, 4)
            || !word(&self.storage)
            || codes.len() != 3
            || self.suppliers.iter().any(|s| {
                !numeric(&s.code, 6)
                    || s.label.trim().is_empty()
                    || s.label.len() > 96
                    || s.label.contains(char::is_control)
            })
            || (!self.demand_time_field.is_empty()
                && (!word(&self.demand_time_field) || self.demand_time_field == "createDatetime"))
        {
            return Err(Failure("仓库工厂、仓库代码、供应商或需求时间字段配置无效"));
        }
        if self.wifi_ssid.trim().is_empty()
            || self.wifi_ssid == "<unknown ssid>"
            || self.wifi_bssid.eq_ignore_ascii_case("02:00:00:00:00:00")
            || self.wifi_bssid == "00:00:00:00:00:00"
            || self.wifi_bssid.split(':').count() != 6
            || !self
                .wifi_bssid
                .split(':')
                .all(|byte| byte.len() == 2 && byte.bytes().all(|b| b.is_ascii_hexdigit()))
            || !word(&self.wifi_interface)
            || self.wifi_interface.len() > 15
        {
            return Err(Failure("需绑定可信仓库 Wi-Fi 的 SSID、BSSID 和接口"));
        }
        Ok(())
    }

    fn check_scope(&self) -> Result<()> {
        if self.factory != "1081"
            || self.storage != "YT01"
            || !["574452", "280088", "576075"]
                .iter()
                .all(|code| self.suppliers.iter().any(|supplier| supplier.code == *code))
        {
            return Err(Failure("GLES 仅允许 1081 / YT01 的三家指定供应商"));
        }
        Ok(())
    }

    fn state_name(&self) -> Result<String> {
        Ok(format!(
            "seen-{}.json",
            digest(&json!([self.origin()?.as_str(), self.factory, self.storage]).to_string())
        ))
    }
}

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Credentials {
    user: String,
    password: String,
}

fn data(file: &str) -> Result<PathBuf> {
    Ok(crate::storage::data_path(DATA_DIR)
        .map_err(|_| STATE_ERROR)?
        .join(file))
}

async fn private_toml<T: DeserializeOwned>(path: PathBuf, error: Failure) -> Result<T> {
    let meta = tokio::fs::symlink_metadata(&path)
        .await
        .map_err(|_| error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o777 != 0o600 {
            return Err(error);
        }
    }
    if !meta.is_file() || meta.len() > 16_384 {
        return Err(error);
    }
    let text = tokio::fs::read_to_string(path).await.map_err(|_| error)?;
    toml::from_str(&text).map_err(|_| error)
}

async fn profile() -> Result<Profile> {
    read_profile(data("warehouse.toml")?).await
}

async fn read_profile(path: PathBuf) -> Result<Profile> {
    let profile: Profile =
        private_toml(path, Failure("请填写本机 warehouse.toml 并设权限 0600")).await?;
    profile.validate()?;
    profile.check_scope()?;
    Ok(profile)
}

async fn read_credentials(path: PathBuf) -> Result<Credentials> {
    let error = Failure("请在本机填写有效的 credentials.toml 并设权限 0600");
    let credentials: Credentials = private_toml(path, error).await?;
    if credentials.user.trim().is_empty()
        || credentials.user.len() > 128
        || credentials.password.is_empty()
        || credentials.password.len() > 512
    {
        return Err(error);
    }
    Ok(credentials)
}

pub(super) fn digest(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

// Baseline and every receipt are persisted before proceeding. An interrupted or indeterminate
// request is left in InFlight, not marked sent and never retried automatically.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Text {
    Baseline,
    InFlight,
    Receipt(String),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    through: Option<DateTime<Utc>>,
    text: BTreeMap<String, Text>,
}

impl Ledger {
    async fn load(path: &PathBuf) -> Result<Self> {
        match tokio::fs::read(path).await {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| STATE_ERROR),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(_) => Err(STATE_ERROR),
        }
    }
    async fn save(&self, path: PathBuf) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(|_| STATE_ERROR)?;
        crate::storage::write_atomic_private_async(path, bytes)
            .await
            .map_err(|_| STATE_ERROR)
    }
    fn baseline(&mut self, now: DateTime<Utc>, keys: impl IntoIterator<Item = String>) -> bool {
        if self.through.is_some() {
            return false;
        }
        self.through = Some(now);
        self.text
            .extend(keys.into_iter().map(|key| (key, Text::Baseline)));
        true
    }
}

// Share with authenticated manual probes; a second process pointed at the same data root also
// cannot query or send while this one holds the advisory file lock.
fn scan_lock() -> Result<File> {
    lock_file(data("scan.lock")?)
}

fn lock_file(path: PathBuf) -> Result<File> {
    std::fs::create_dir_all(path.parent().ok_or(STATE_ERROR)?).map_err(|_| STATE_ERROR)?;
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|_| STATE_ERROR)?;
    file.try_lock().map_err(|_| BUSY)?;
    Ok(file)
}

#[derive(Default)]
struct Runtime {
    session: Option<Warehouse>,
    profile: Option<Profile>,
    next: Option<Instant>,
    failures: u32,
    register_issue: Option<Failure>,
    delivery_next: Option<Instant>,
    delivery_failures: u32,
    shifts: shift_report::Schedule,
}

#[derive(Default)]
struct Status {
    matched: Option<usize>,
    queried_at: Option<DateTime<Utc>>,
    uncertain: usize,
    reason: Option<&'static str>,
    delivery_reason: Option<&'static str>,
}

static SCHEDULED: AtomicBool = AtomicBool::new(false);
static RUNTIME: AsyncMutex<Runtime> = AsyncMutex::const_new(Runtime {
    session: None,
    profile: None,
    next: None,
    failures: 0,
    register_issue: None,
    delivery_next: None,
    delivery_failures: 0,
    shifts: shift_report::Schedule::new(),
});
static STATUS: Mutex<Status> = Mutex::new(Status {
    matched: None,
    queried_at: None,
    uncertain: 0,
    reason: None,
    delivery_reason: None,
});

pub fn handle(
    ctx: Context,
    _writer: LockedWriter,
) -> BoxFuture<'static, std::result::Result<Option<Context>, PluginError>> {
    Box::pin(async { Ok(Some(ctx)) })
}

pub fn on_init(ctx: Context) -> BoxFuture<'static, std::result::Result<(), PluginError>> {
    Box::pin(async move {
        if !SCHEDULED.swap(true, Ordering::SeqCst) {
            ctx.scheduler.clone().add_interval(TICK, move || {
                let ctx = ctx.clone();
                async move { tick(&ctx).await }
            });
        }
        Ok(())
    })
}

async fn tick(ctx: &Context) {
    let Ok(mut runtime) = RUNTIME.try_lock() else {
        return;
    };
    let config = get_config_or_default::<Config>(ctx);
    if !config.enabled {
        *runtime = Runtime::default();
        return;
    }
    let shift = runtime.shifts.tick(config.sends_shift(), Utc::now());
    if config.trial_mode && !config.ledger_enabled {
        runtime.session = None;
        return;
    }
    if shift.is_none() && runtime.next.is_some_and(|next| next > Instant::now()) {
        return;
    }
    let result = run(ctx, &config, &mut runtime, shift).await;
    let mut status = STATUS.lock().unwrap();
    if let Err(reason) = result {
        runtime.failures = (runtime.failures + 1).min(4);
        if status.reason != Some(reason.0) {
            crate::warn!(target: LOG, "{}；将退避重试", reason.0);
        }
        status.reason = Some(reason.0);
    } else {
        runtime.failures = 0;
        status.reason = None;
    }
    runtime.next = Some(Instant::now() + retry_delay(&config, runtime.failures));
}

fn retry_delay(config: &Config, failures: u32) -> Duration {
    let interval = Duration::from_secs(config.poll_seconds.clamp(30, 3600));
    interval
        .saturating_mul(1 << failures)
        .min(interval.max(Duration::from_mins(15)))
}

async fn run(
    ctx: &Context,
    config: &Config,
    runtime: &mut Runtime,
    shift: Option<shift_report::Window>,
) -> Result<()> {
    config.check().map_err(|_| Failure("轮询配置无效"))?;
    let _file = scan_lock()?;
    let reminders = config.sends_reminders();
    let register = if config.ledger_enabled {
        match register::Register::open(&data("register/ledger.sqlite3")?).await {
            Ok(db) => Some(db),
            Err(reason) => {
                note_register(runtime, Some(reason));
                if !reminders {
                    return Err(reason);
                }
                None
            }
        }
    } else {
        note_register(runtime, None);
        None
    };
    let profile_now = match profile().await {
        Ok(profile) => profile,
        Err(reason) => {
            if let Some(db) = &register {
                let _ = db.failure(reason).await;
            }
            return Err(reason);
        }
    };
    let scope = profile_now.state_name()?;
    let register_through = if let Some(db) = &register {
        let result = db.through(&scope).await;
        match result {
            Ok(through) => Some(through),
            Err(reason) => {
                let _ = db.failure(reason).await;
                note_register(runtime, Some(reason));
                if !reminders {
                    return Err(reason);
                }
                None
            }
        }
    } else {
        None
    };
    let collect = register_through.is_some();
    let delivery_waiting = collect
        && runtime
            .delivery_next
            .is_some_and(|next| next > Instant::now());
    let delivery = async {
        if !reminders || delivery_waiting {
            return Ok(None);
        }
        profile_now.wechat.validate()?;
        wechat::Route::resolve(&profile_now.wechat).await?;
        let path = data(&scope)?;
        let ledger = Ledger::load(&path).await?;
        Ok(Some((path, ledger)))
    }
    .await;
    if !collect && let Err(reason) = delivery {
        return Err(reason);
    }
    if !collect && !reminders {
        return Err(register::ERROR);
    }
    if runtime.profile.as_ref() != Some(&profile_now) {
        runtime.session = None;
        runtime.profile = Some(profile_now.clone());
    }
    let now = Utc::now();
    let from_for = |through| warehouse::query_start(now, config.lookback_hours, through);
    // One query, wide enough for all active consumers. Do not advance either consumer
    // past a window that was not queried; the reminder baseline and keys are unchanged.
    let from = delivery
        .as_ref()
        .ok()
        .and_then(|v| v.as_ref())
        .map(|(_, ledger)| from_for(ledger.through))
        .into_iter()
        .chain(register_through.map(from_for))
        .chain(shift.filter(|_| collect).map(|shift| shift.start))
        .min()
        .unwrap_or_else(|| from_for(None));
    let observed = tokio::time::timeout(
        SCAN_TIMEOUT,
        warehouse::scan(
            &mut runtime.session,
            &profile_now,
            data("credentials.toml")?,
            from,
            now,
            collect,
        ),
    )
    .await
    .unwrap_or(Err(Failure("仓库查询超时（未更新基线）")));
    if collect {
        let db = register.as_ref().unwrap();
        let sync_ok = match &observed {
            Err(reason) => {
                runtime.session = None;
                if db.failure(*reason).await.is_err() {
                    note_register(runtime, Some(register::ERROR));
                }
                false
            }
            Ok(scan) => match db.save(&scope, now, scan).await {
                Ok(()) => {
                    note_register(runtime, None);
                    true
                }
                Err(reason) => {
                    let _ = db.failure(reason).await;
                    note_register(runtime, Some(reason));
                    false
                }
            },
        };
        if let Some(window) = shift {
            shift_report::deliver(ctx, db, &profile_now, window, sync_ok).await;
        }
        if !sync_ok && !reminders && observed.is_ok() {
            return Err(runtime.register_issue.unwrap_or(register::ERROR));
        }
    }
    let mut docs = observed?.reminders;
    if let Ok(Some((_, ledger))) = &delivery {
        let reminder_from = from_for(ledger.through);
        if from < reminder_from {
            // Rows in the union that cannot be dated are not safe to send as new reminders.
            docs.retain(|doc| doc.created.is_some_and(|at| at >= reminder_from));
        }
    }
    {
        let mut status = STATUS.lock().unwrap();
        status.queried_at = Some(now);
        status.matched = Some(docs.len());
    }
    if reminders && !delivery_waiting {
        let result = match delivery {
            Ok(Some((path, ledger))) => {
                send_reminders(ctx, &profile_now, path, ledger, now, docs).await
            }
            Err(reason) => Err(reason),
            Ok(None) => unreachable!("delivery was enabled and due"),
        };
        if !collect {
            return result;
        }
        // Preserve the reminder retry cadence without delaying a successful ledger's next poll.
        let mut status = STATUS.lock().unwrap();
        status.delivery_reason = match result {
            Ok(()) => {
                runtime.delivery_failures = 0;
                runtime.delivery_next = None;
                None
            }
            Err(reason) => {
                if status.delivery_reason != Some(reason.0) {
                    crate::warn!(target: LOG, "{}；仅微信提醒退避", reason.0);
                }
                runtime.delivery_failures = (runtime.delivery_failures + 1).min(4);
                runtime.delivery_next =
                    Some(Instant::now() + retry_delay(config, runtime.delivery_failures));
                Some(reason.0)
            }
        };
    } else if !reminders {
        runtime.delivery_next = None;
        runtime.delivery_failures = 0;
        STATUS.lock().unwrap().delivery_reason = None;
    }
    Ok(())
}

async fn send_reminders(
    ctx: &Context,
    profile_now: &Profile,
    path: PathBuf,
    mut ledger: Ledger,
    now: DateTime<Utc>,
    docs: Vec<warehouse::Document>,
) -> Result<()> {
    STATUS.lock().unwrap().uncertain = ledger
        .text
        .values()
        .filter(|state| **state == Text::InFlight)
        .count();
    if ledger.baseline(now, docs.iter().map(|doc| doc.key.clone())) {
        ledger.save(path).await?;
        return Ok(());
    }
    let mut sends = 0;
    let mut send_route = None;
    for doc in docs {
        if ledger.text.contains_key(&doc.key) {
            continue;
        }
        // Leave the previous high-water mark so the catch-up window still covers the unsent rows.
        if sends >= MAX_SENDS {
            return Ok(());
        }
        let current = get_config_or_default::<Config>(ctx);
        if !current.sends_reminders() || &profile().await? != profile_now {
            return Err(CANCELLED);
        }
        // The warehouse lookup can take a while; re-check login, readiness and target before
        // beginning deliveries, and use this one bound event session throughout the batch.
        if send_route.is_none() {
            send_route = Some(wechat::Route::resolve(&profile_now.wechat).await?);
        }
        let route = send_route.as_ref().unwrap();
        sends += 1;
        ledger.text.insert(doc.key.clone(), Text::InFlight);
        ledger.save(path.clone()).await?;
        if !get_config_or_default::<Config>(ctx).sends_reminders() {
            return Err(CANCELLED);
        }
        match route.send(&doc.text()).await {
            wechat::Sent::Receipt(id) => {
                ledger.text.insert(doc.key, Text::Receipt(id));
                ledger.save(path.clone()).await?;
            }
            wechat::Sent::Retry => {
                ledger.text.remove(&doc.key);
                ledger.save(path.clone()).await?;
                return Err(Failure("微信未接受提醒；稍后重新查单再发送"));
            }
            wechat::Sent::Uncertain => {
                STATUS.lock().unwrap().uncertain += 1;
                return Err(Failure("微信回执不明确；该单暂停自动重发，请核对微信"));
            }
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    }
    ledger.through = Some(now);
    ledger.save(path).await
}

fn note_register(runtime: &mut Runtime, reason: Option<Failure>) {
    if runtime.register_issue != reason
        && let Some(reason) = reason
    {
        crate::warn!(target: LOG, "{}；台账同步未更新", reason.0);
    }
    runtime.register_issue = reason;
}

pub(crate) fn status(ctx: &Context) -> Value {
    let status = STATUS.lock().unwrap();
    let config = get_config_or_default::<Config>(ctx);
    json!({ "enabled": config.enabled, "ledger_enabled": config.enabled && config.ledger_enabled,
        "reminders_enabled": config.sends_reminders(),
        "shift_report_enabled": config.sends_shift(),
        "trial_mode": config.trial_mode,
        "matched": status.matched, "queried_at": status.queried_at,
        "uncertain_text_receipts": status.uncertain,
        "paused_reason": if config.enabled { status.reason.or(status.delivery_reason) } else { None } })
}

pub(crate) async fn probe(ctx: &Context) -> std::result::Result<Probe, &'static str> {
    let config = get_config_or_default::<Config>(ctx);
    async {
        let _runtime = RUNTIME.try_lock().map_err(|_| BUSY)?;
        let _file = scan_lock()?;
        probe_list(
            profile().await?,
            data("credentials.toml")?,
            config.lookback_hours,
        )
        .await
    }
    .await
    .map_err(|error: Failure| error.0)
}

async fn probe_list(profile: Profile, credential_path: PathBuf, hours: u64) -> Result<Probe> {
    let now = Utc::now();
    let from = warehouse::query_start(now, hours.clamp(1, 72), None);
    // Probe never touches WeChat or SQLite or the reminder baseline.
    let scan = tokio::time::timeout(
        SCAN_TIMEOUT,
        warehouse::scan(&mut None, &profile, credential_path, from, now, true),
    )
    .await
    .map_err(|_| Failure("仓库试查超时"))??;
    Ok(Probe {
        matched: scan.reminders.len(),
        heads: scan.heads.values().flatten().count(),
        skipped: scan.missing_ids + scan.heads.values().filter(|head| head.is_none()).count(),
    })
}

#[derive(Serialize)]
pub(crate) struct Probe {
    matched: usize,
    heads: usize,
    skipped: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TestPush {
    Reminder,
    Shift,
}

pub(crate) async fn test_push(
    ctx: &Context,
    kind: TestPush,
) -> std::result::Result<(), &'static str> {
    static ONE_TEST: AsyncMutex<()> = AsyncMutex::const_new(());
    async {
        let _test = ONE_TEST
            .try_lock()
            .map_err(|_| Failure("另一次合成试发正在进行"))?;
        let check_mode = || {
            if get_config_or_default::<Config>(ctx).trial_mode {
                Ok(())
            } else {
                Err(Failure("请先在 GLES 设置开启试运行模式；未发送"))
            }
        };
        check_mode()?;
        let file = data("wechat-test.toml")?;
        let missing = Failure("请在本机填写权限 0600 的 wechat-test.toml 并确认测试接收授权");
        let target: Wechat = private_toml(file.clone(), missing).await?;
        target.validate()?;
        let route = wechat::Route::resolve(&target).await?;
        check_mode()?;
        if private_toml::<Wechat>(file, missing).await? != target {
            return Err(CANCELLED);
        }
        match route.send(kind.message()).await {
            wechat::Sent::Receipt(_) => Ok(()),
            wechat::Sent::Retry => Err(Failure("微信未接受合成试发；不会自动重试")),
            wechat::Sent::Uncertain => {
                Err(Failure("合成试发回执不明确；请先核对微信，不会自动重试"))
            }
        }
    }
    .await
    .map_err(|reason: Failure| reason.0)
}

impl TestPush {
    fn message(&self) -> &'static str {
        match self {
            Self::Reminder => "【GLES 合成测试】新排序单｜示例供应商｜看板号：DEMO（非生产单据）",
            Self::Shift => {
                "【GLES 合成测试】交班摘要\n上海时间 [2000-01-01 19:00，2000-01-02 07:00)\n出单：示例 1 单｜实际排序：待确认｜仓库出库：未核实\n此消息无生产数据。"
            }
        }
    }
}

#[cfg(test)]
fn test_profile() -> Profile {
    toml::from_str(r#"
        base_url = "http://192.168.10.4"
        factory = "1000"
        storage = "DEMO"
        wifi_ssid = "test"
        wifi_bssid = "de:ad:be:ef:01:02"
        suppliers = [{code="100001", label="样例"}, {code="100002", label="示例"}, {code="100003", label="测试"}]
    "#).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_baseline_and_receipts_survive_restart() {
        let mut ledger = Ledger::default();
        assert!(ledger.baseline(Utc::now(), ["existing".into()]));
        assert_eq!(ledger.text.get("existing"), Some(&Text::Baseline));
        assert!(!ledger.baseline(Utc::now(), ["new".into()]));
        assert!(!ledger.text.contains_key("new"));
        ledger.text.insert("new".into(), Text::Receipt("42".into()));
        ledger.text.insert("lost_reply".into(), Text::InFlight);
        let restarted: Ledger =
            serde_json::from_slice(&serde_json::to_vec(&ledger).unwrap()).unwrap();
        assert_eq!(restarted.text, ledger.text);
    }

    #[tokio::test]
    #[ignore = "requires explicit local warehouse data directory and the trusted WLAN"]
    async fn gles_live_readonly_probe() {
        let dir = PathBuf::from(
            std::env::var_os("GLES_LOCAL_DATA").expect("set GLES_LOCAL_DATA in the local shell"),
        );
        assert!(dir.is_absolute());
        let profile = read_profile(dir.join("warehouse.toml")).await.unwrap();
        let _lock = lock_file(dir.join("scan.lock")).unwrap();
        // Same guard and list as the console, with no SQLite open or WeChat route at all.
        probe_list(profile, dir.join("credentials.toml"), 24)
            .await
            .unwrap();
    }

    #[test]
    fn trial_blocks_both_production_paths_and_has_only_static_samples() {
        let config = Config {
            enabled: true,
            ledger_enabled: true,
            shift_report_enabled: true,
            trial_mode: true,
            ..Config::default()
        };
        assert!(!config.sends_reminders());
        assert!(!config.sends_shift());
        for push in [TestPush::Reminder, TestPush::Shift] {
            assert!(push.message().starts_with("【GLES 合成测试】"));
        }
    }

    #[test]
    fn one_explicit_confirmed_target_required() {
        let mut wx = Wechat {
            sender_id: "wxid_sender".into(),
            ..Default::default()
        };
        assert!(wx.validate().is_err());
        wx.recipient_id = "wxid_recipient".into();
        assert!(wx.validate().is_err());
        wx.confirmed = true;
        assert!(wx.validate().is_ok());
        wx.channel_id = "123456789@chatroom".into();
        assert!(wx.validate().is_err());
        wx.recipient_id.clear();
        assert!(wx.validate().is_ok());
    }
}
