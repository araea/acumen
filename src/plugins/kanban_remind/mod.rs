//! Opt-in reminders; credentials, warehouse coordinates and the recipient are local-only.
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

const LOG: &str = "Plugin/KanbanRemind";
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
    poll_seconds: u64,
    lookback_hours: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            poll_seconds: 120,
            lookback_hours: 24,
        }
    }
}

impl PluginConfig for Config {
    const NAME: &'static str = "kanban_remind";

    fn check(&self) -> std::result::Result<(), String> {
        if !(30..=3600).contains(&self.poll_seconds) || !(1..=72).contains(&self.lookback_hours) {
            return Err("排序单提醒：poll_seconds 须为 30–3600，lookback_hours 须为 1–72".into());
        }
        Ok(())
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
    Ok(crate::storage::data_path(Config::NAME)
        .map_err(|_| STATE_ERROR)?
        .join(file))
}

async fn private_toml<T: DeserializeOwned>(file: &str, error: Failure) -> Result<T> {
    let path = data(file)?;
    let meta = tokio::fs::symlink_metadata(&path)
        .await
        .map_err(|_| error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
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
    let profile: Profile = private_toml(
        "warehouse.toml",
        Failure("请填写本机 warehouse.toml 并设权限 0600"),
    )
    .await?;
    profile.validate()?;
    Ok(profile)
}

pub(super) async fn credentials() -> Result<Credentials> {
    let error = Failure("未提供有效仓库账号；使用环境变量或权限 0600 的 credentials.toml");
    let credentials: Credentials = match (
        std::env::var("ACUMEN_KANBAN_USER"),
        std::env::var("ACUMEN_KANBAN_PASSWORD"),
    ) {
        (Ok(user), Ok(password)) => Credentials { user, password },
        (Err(std::env::VarError::NotPresent), Err(std::env::VarError::NotPresent)) => {
            private_toml("credentials.toml", error).await?
        }
        _ => return Err(error),
    };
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
    let path = data("scan.lock")?;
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
}

#[derive(Default)]
struct Status {
    matched: Option<usize>,
    queried_at: Option<DateTime<Utc>>,
    uncertain: usize,
    reason: Option<&'static str>,
}

static SCHEDULED: AtomicBool = AtomicBool::new(false);
static RUNTIME: AsyncMutex<Runtime> = AsyncMutex::const_new(Runtime {
    session: None,
    profile: None,
    next: None,
    failures: 0,
});
static STATUS: Mutex<Status> = Mutex::new(Status {
    matched: None,
    queried_at: None,
    uncertain: 0,
    reason: None,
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
    if runtime.next.is_some_and(|next| next > Instant::now()) {
        return;
    }
    let result = run(ctx, &config, &mut runtime).await;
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
    let interval = Duration::from_secs(config.poll_seconds.clamp(30, 3600));
    let delay = interval
        .saturating_mul(1 << runtime.failures)
        .min(interval.max(Duration::from_secs(900)));
    runtime.next = Some(Instant::now() + delay);
}

async fn run(ctx: &Context, config: &Config, runtime: &mut Runtime) -> Result<()> {
    config.check().map_err(|_| Failure("轮询配置无效"))?;
    let _file = scan_lock()?;
    let profile_now = profile().await?;
    profile_now.wechat.validate()?;
    if runtime.profile.as_ref() != Some(&profile_now) {
        runtime.session = None;
        runtime.profile = Some(profile_now.clone());
    }
    wechat::Route::resolve(&profile_now.wechat).await?;
    let path = data(&profile_now.state_name()?)?;
    let mut ledger = Ledger::load(&path).await?;
    let now = Utc::now();
    let from = warehouse::query_start(now, config.lookback_hours, ledger.through);
    let docs = tokio::time::timeout(
        SCAN_TIMEOUT,
        warehouse::scan(&mut runtime.session, &profile_now, from, now),
    )
    .await
    .map_err(|_| Failure("仓库查询超时（未更新基线）"))??;
    {
        let mut status = STATUS.lock().unwrap();
        status.queried_at = Some(now);
        status.matched = Some(docs.len());
        status.uncertain = ledger
            .text
            .values()
            .filter(|state| **state == Text::InFlight)
            .count();
    }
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
        if !get_config_or_default::<Config>(ctx).enabled || profile().await? != profile_now {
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

pub(crate) fn status(ctx: &Context) -> Value {
    let status = STATUS.lock().unwrap();
    let enabled = get_config_or_default::<Config>(ctx).enabled;
    json!({ "enabled": enabled, "matched": status.matched, "queried_at": status.queried_at,
        "uncertain_text_receipts": status.uncertain, "paused_reason": if enabled { status.reason } else { None },
        "pdf": "尚未确认仓库只读 PDF 接口，仅发文字" })
}

pub(crate) async fn probe(ctx: &Context) -> std::result::Result<usize, &'static str> {
    let config = get_config_or_default::<Config>(ctx);
    let inner = async {
        let _runtime = RUNTIME.try_lock().map_err(|_| BUSY)?;
        let _file = scan_lock()?;
        let profile = profile().await?;
        let now = Utc::now();
        let from = warehouse::query_start(now, config.lookback_hours.clamp(1, 72), None);
        // Probe does not resolve wechat, load/update the baseline, or send any message.
        let matched = tokio::time::timeout(
            SCAN_TIMEOUT,
            warehouse::scan(&mut None, &profile, from, now),
        )
        .await
        .map_err(|_| Failure("仓库试查超时"))??;
        Ok(matched.len())
    };
    inner.await.map_err(|error: Failure| error.0)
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
