use crate::config::{AppConfig, BotConfig};
use crate::event::{BotStatus, Context, Event, EventType, LoginUser, SendGuard, SendPacket};
use crate::matcher::Matcher;
use crate::scheduler::Scheduler;
use crate::{debug, error, info, plugins, warn};
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use sea_orm::DatabaseConnection;
use serde::Serialize;
use serde_json::{Value, json};
use simd_json::base::ValueAsScalar;
use simd_json::derived::{ValueObjectAccess, ValueObjectAccessAsScalar};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::sync::Mutex as AsyncMutex;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{client::IntoClientRequest, protocol::Message as WsMessage},
};

pub mod api;
pub mod forward;
pub mod guilds;
pub mod inline;
pub mod message;
mod module;
#[allow(dead_code)]
pub mod qq;
pub mod roles;

const LOG_TARGET: &str = "Bot";

pub type BotError = Box<dyn std::error::Error + Send + Sync>;
pub type LockedWriter = Arc<SatoriClient>;

/// 一条已经交到实现端手上的消息：发去哪儿、大致是什么。
///
/// 只用来回答「刚才那条指令到底说出去了什么」。智能体替人按指令（见
/// [`crate::plugins::oai::agent::command`]）时，插件的回复是它自己发的，工具这一侧
/// 拿不到返回值；于是把真实落地的每一条都记一份，工具再把这一段交回给模型。
pub struct Outbound {
    /// 全局递增序号，用作「从这一刻起」的标记。
    pub seq: u64,
    /// 落在哪个频道（群号，或 `private:<QQ号>`）。
    pub channel: String,
    /// 消息的文字形态（图片、文件这类元素写成占位符）。
    pub text: String,
    /// 发出的时刻（Unix 秒）。
    pub at: i64,
}

/// 最近发出去的消息。环形保 256 条：只够核对刚才那一条指令发了几句话。
fn outbound_log() -> &'static std::sync::Mutex<(u64, std::collections::VecDeque<Outbound>)> {
    static LOG: std::sync::OnceLock<std::sync::Mutex<(u64, std::collections::VecDeque<Outbound>)>> =
        std::sync::OnceLock::new();
    LOG.get_or_init(Default::default)
}

/// 现在的序号。之后 [`outbound_since`] 传它，就只拿到这之后发出去的。
pub fn outbound_mark() -> u64 {
    outbound_log()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .0
}

/// 序号大于 `mark` 的那些发送，按时间顺序。
pub fn outbound_since(mark: u64) -> Vec<Outbound> {
    let log = outbound_log()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    log.1
        .iter()
        .filter(|sent| sent.seq > mark)
        .map(|sent| Outbound {
            seq: sent.seq,
            channel: sent.channel.clone(),
            text: sent.text.clone(),
            at: sent.at,
        })
        .collect()
}

/// 记一条真发出去了的消息。`message` 为空（纯 BeforeSend 包）时只记目标。
fn record_outbound(channel: &str, message: Option<&crate::message::Message>) {
    let text = message
        .map(plugins::oai::chat::plain_text)
        .unwrap_or_default();
    let text: String = text.chars().take(600).collect();
    let mut log = outbound_log()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    log.0 += 1;
    let seq = log.0;
    log.1.push_back(Outbound {
        seq,
        channel: channel.to_string(),
        text,
        at: chrono::Local::now().timestamp(),
    });
    while log.1.len() > 256 {
        log.1.pop_front();
    }
}

/// QQ has accepted a send, but its final receipt is missing. Retrying may duplicate it.
pub fn delivery_uncertain(error: &(dyn std::error::Error + 'static)) -> bool {
    if error.to_string().contains("send outcome unknown") {
        return true;
    }
    // A lost HTTP response also cannot prove that QQ rejected the submission.
    error.downcast_ref::<reqwest::Error>().is_some_and(|e| {
        (e.is_timeout() || e.is_body() || e.is_decode() || e.is_request()) && !e.is_connect()
    })
}

/// `message.create` 的可选时效条件（satori-qq 扩展）。
///
/// 实现端在拿到出站队列的发送权、以及媒体转换与重试等待之后，才把消息交给 QQ
/// 内核；这中间是 acumen 完全看不见的一段时间。条件成立要求锚点消息仍是实现端
/// 最近推送给本应用的该频道消息，条件不成立就整条跳过并返回 `[]`——不算发送
/// 失败，也不触发熔断。用它，「话说晚了」就变成「这句话干脆没说」。
#[derive(Debug, Clone)]
pub struct Freshness {
    /// 锚点消息 ID：发送前它必须仍是该频道最新的一条。
    pub message_id: String,
    /// Unix 毫秒截止时间。
    pub expires_at: u64,
}

/// 每个群最近一条**入站**消息的 ID。
///
/// 时效条件的锚点必须和实现端的记账一致，而实现端记的是「推送给本应用的每一条
/// 消息」——包括被指令消费掉、被过滤器拦掉、以及根本没走到某个插件的那些。所以
/// 这笔账只能记在流水线之前的适配器层，不能由某个插件自己攒。
fn latest_inbound() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static LATEST: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, String>>,
    > = std::sync::OnceLock::new();
    LATEST.get_or_init(Default::default)
}

/// 记下一条入站群消息，供时效条件取锚点。自己发出的消息不会作为事件回来
/// （实现端按出站 ID 去重），因此连着发几条不会把自己的条件顶掉。
pub fn note_inbound(event: &Event) {
    if event.get_str("satori_type") != Some("message-created") {
        return;
    }
    let Some(group) = event.get_str("group_id").filter(|id| !id.is_empty()) else {
        return;
    };
    let Some(id) = event
        .get_str("message_id")
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
    else {
        return;
    };
    let mut guard = latest_inbound()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // 群数量本来就有限，但配置改动和退群都可能留下条目，给个上限兜底。
    if guard.len() > 512 {
        guard.clear();
    }
    guard.insert(group.to_string(), id);
}

/// 取一个群的时效锚点；从未收到过消息时没有可锚定的对象。
pub fn freshness_for(group_id: &str, valid_for: Duration) -> Option<Freshness> {
    if valid_for.is_zero() {
        return None;
    }
    let message_id = latest_inbound()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(group_id)
        .cloned()?;
    Some(Freshness {
        message_id,
        expires_at: (std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            + valid_for)
            .as_millis() as u64,
    })
}

/// Satori 的事件和 API 使用两条独立通道：WS 只收事件，HTTP 负责所有调用。
pub struct SatoriClient {
    endpoint: String,
    token: Option<String>,
    http: reqwest::Client,
    console: bool,
    /// 这条 writer 对应的事件会话仍然在线；后台敏感操作不能使用目录里保留的旧连接。
    events_live: AtomicBool,
    /// 事件通道可以先于账号上线，也可以在掉登录时继续应答 PING。
    login_online: AtomicBool,
    /// `READY` / `META` 下发的代理路由前缀，决定哪些平台链接要经 `/v1/proxy` 取。
    proxy_urls: RwLock<Arc<Vec<String>>>,
    /// 登录声明的标准方法（`login.features`）。还没拿到（或实现端没声明）时为空，
    /// 空表示「不知道」而不是「都不支持」，不据此拒绝任何调用。
    features: RwLock<Arc<std::collections::HashSet<String>>>,
    /// 实现端经 `internal/capabilities` 声明的收发限额；没声明的项为 `None`。
    limits: RwLock<Limits>,
    /// 实现端经 `internal/capabilities` 的 `actions` 声明的扩展方法（`internal/` 之后那段）。
    /// 与 `features` 一样，空表示「不知道」，不拦。
    actions: RwLock<Arc<std::collections::HashSet<String>>>,
}

/// 实现端声明的限额。取不到就是「不设防」，调用方照旧自己兜底。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// 单个上传文件的字节上限（`upload.create`）。
    pub upload_bytes: Option<u64>,
}

pub(crate) fn is_loopback_http(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint).is_ok_and(|url| {
        url.scheme() == "http"
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none()
            && match url.host() {
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                _ => false,
            }
    })
}

struct LiveSession(LockedWriter);

impl Drop for LiveSession {
    fn drop(&mut self) {
        self.0.events_live.store(false, Ordering::Release);
    }
}

impl SatoriClient {
    pub(crate) fn new(endpoint: String, token: Option<String>) -> Self {
        // 本机模块不经系统代理，也不跟随重定向（账号、令牌和消息不能被带离回环地址）。
        let http = if is_loopback_http(&endpoint) {
            static LOCAL: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
            LOCAL
                .get_or_init(|| {
                    reqwest::Client::builder()
                        .no_proxy()
                        .redirect(reqwest::redirect::Policy::none())
                        .retry(reqwest::retry::never())
                        .connect_timeout(Duration::from_secs(5))
                        .build()
                        .expect("本机 Satori HTTP 客户端")
                })
                .clone()
        } else {
            crate::http::client()
        };
        Self {
            endpoint,
            token: token.filter(|value| !value.trim().is_empty()),
            http,
            console: false,
            events_live: AtomicBool::new(false),
            login_online: AtomicBool::new(false),
            proxy_urls: RwLock::new(Arc::new(Vec::new())),
            features: RwLock::default(),
            limits: RwLock::default(),
            actions: RwLock::default(),
        }
    }

    pub fn console() -> Self {
        Self {
            endpoint: String::new(),
            token: None,
            http: crate::http::client(),
            console: true,
            events_live: AtomicBool::new(false),
            login_online: AtomicBool::new(false),
            proxy_urls: RwLock::new(Arc::new(Vec::new())),
            features: RwLock::default(),
            limits: RwLock::default(),
            actions: RwLock::default(),
        }
    }

    pub fn set_proxy_urls(&self, urls: Vec<String>) {
        *self.proxy_urls.write().unwrap() = Arc::new(urls);
    }

    /// 记下登录声明的标准方法（`READY` 的 `logins[]` 与 `login-updated` 的 `login` 同一份结构）。
    /// 没带 `features` 的快照保持原样。
    pub fn set_features(&self, login: &Value) {
        let Some(list) = login.get("features").and_then(Value::as_array) else {
            return;
        };
        let set = list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        *self.features.write().unwrap() = Arc::new(set);
    }

    /// 实现端是否提供这个标准方法。没声明过任何方法时说「提供」：不知道就不拦。
    /// 扩展方法（`internal/…`）不在 `features` 里，不归这里管。
    pub fn supports(&self, method: &str) -> bool {
        let features = self.features.read().unwrap();
        features.is_empty() || features.contains(method)
    }

    /// 实现端是否提供这个扩展方法（`at_all_quota`，不带 `internal/`）。没声明过就说「提供」。
    pub fn supports_internal(&self, action: &str) -> bool {
        let actions = self.actions.read().unwrap();
        actions.is_empty() || actions.contains(action)
    }

    pub fn set_actions(&self, capabilities: &Value) {
        let Some(list) = capabilities.get("actions").and_then(Value::as_array) else {
            return;
        };
        let set = list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        *self.actions.write().unwrap() = Arc::new(set);
    }

    pub fn limits(&self) -> Limits {
        *self.limits.read().unwrap()
    }

    pub fn set_limits(&self, limits: Limits) {
        *self.limits.write().unwrap() = limits;
    }

    /// 把调用方想要的上传字节上限收窄到实现端声明的上限之内。
    pub fn fit_upload_cap(&self, wanted: u64) -> u64 {
        self.limits()
            .upload_bytes
            .map_or(wanted, |limit| wanted.min(limit))
    }

    fn check_declared(&self, method: &str) -> Result<(), BotError> {
        let declared = match method.strip_prefix("internal/") {
            // capabilities 本身是用来问清单的，永远放行。知言（satori-wx）的扩展路由
            // 带点（message.search / contact.search），不在 QQ 风格的 actions 名单里，
            // 也放行给实现端自己判 404/405，避免新路由被客户端旧名单挡在门外。
            Some(action) => {
                action == "capabilities"
                    || action.contains('.')
                    || matches!(
                        action,
                        "message.search"
                            | "message.context"
                            | "contact.search"
                            | "request.list"
                            | "guild.announcement"
                            | "conversation.list"
                    )
                    || self.supports_internal(action)
            }
            None => self.supports(method),
        };
        if declared {
            return Ok(());
        }
        Err(Box::new(SatoriApiError {
            method: method.into(),
            status: 404,
            code: Some("unsupported_method".into()),
            message: format!("实现端没有声明 {method}"),
        }))
    }

    /// 发一次请求并读完响应体；非 2xx 变成 [`SatoriApiError`]。
    ///
    /// 503 / 429 加 `Retry-After` 是实现端在说「现在处理不了，过几秒再来」（satori-qq 的会话稳定期、
    /// 每分钟发送额度）：请求没有被执行，重来是安全的。等一等再试，累计不超过 [`UNAVAILABLE_PATIENCE`]，
    /// 要等得更久的就原样报错，让调用方自己决定。
    async fn round_trip(
        &self,
        method: &str,
        build: impl Fn() -> reqwest::RequestBuilder,
    ) -> Result<Vec<u8>, BotError> {
        let mut waited = Duration::ZERO;
        loop {
            let (status, retry_after, bytes) = read_reply(build().send().await?).await?;
            if status.is_success() {
                return Ok(bytes);
            }
            if matches!(
                status,
                reqwest::StatusCode::SERVICE_UNAVAILABLE | reqwest::StatusCode::TOO_MANY_REQUESTS
            ) && let Some(wait) = retry_after
                && waited + wait <= UNAVAILABLE_PATIENCE
            {
                // 让出一点余量：「还剩 1 秒」到点那一刻服务端可能还差几十毫秒。
                let wait = wait + Duration::from_millis(300);
                warn!(target: LOG_TARGET, "Satori {method} 暂不可用，{:.1} 秒后重试", wait.as_secs_f32());
                tokio::time::sleep(wait).await;
                waited += wait;
                continue;
            }
            return Err(api_error(method, status, &bytes));
        }
    }

    /// 解析消息元素里 `src` 的取件方式，交给 `message` 模块使用。
    pub fn resources(&self) -> message::ResourceProxy {
        message::ResourceProxy::new(
            self.endpoint.clone(),
            self.proxy_urls.read().unwrap().clone(),
        )
    }

    pub fn connection_key(&self) -> &str {
        if self.console {
            "console"
        } else {
            &self.endpoint
        }
    }

    pub(crate) fn events_live(&self) -> bool {
        self.events_live.load(Ordering::Acquire)
    }

    pub(crate) fn online(&self) -> bool {
        self.events_live() && self.login_online.load(Ordering::Acquire)
    }

    fn update_online(&self, login: &Value) {
        if let Some(status) = login.get("status").and_then(Value::as_i64) {
            self.login_online.store(status == 1, Ordering::Release);
        }
    }

    /// 在已绑定线路上发一次，不查全局 ID 目录，不自动重试。
    pub(crate) async fn post_once(
        &self,
        bot: &BotStatus,
        method: &str,
        params: Value,
    ) -> Result<Value, BotError> {
        self.post_inner(bot, method, params, false).await
    }

    pub async fn call<P, R>(&self, ctx: &Context, method: &str, params: P) -> Result<R, BotError>
    where
        P: Serialize,
        R: serde::de::DeserializeOwned,
    {
        let params = serde_json::to_value(params)?;
        // 目标属于另一个实现端（定时推送是拿先连上的那条连接注册的）就交给它。
        if let Some(route) = route_for(self, &params) {
            return route.client.post(&route.bot, method, params).await;
        }
        self.post(&ctx.bot, method, params).await
    }

    /// 需要绑定已复核账号的操作，不按全局 ID 目录换线路。
    pub(crate) async fn post<R>(
        &self,
        bot: &BotStatus,
        method: &str,
        params: Value,
    ) -> Result<R, BotError>
    where
        R: serde::de::DeserializeOwned,
    {
        self.post_inner(bot, method, params, true).await
    }

    /// 已复核的移出动作只发一次；即使服务端请稍后重试，也不能跳过重新复核。
    pub(crate) async fn kick_reviewed(
        &self,
        bot: &BotStatus,
        account: &str,
        group: &str,
        user: &str,
    ) -> Result<Value, BotError> {
        let identity = bot.login_user.get();
        if identity.id != account {
            return Err("登录账号已变化，拒绝移出".into());
        }
        let bot = BotStatus {
            login_user: identity.as_ref().clone().into(),
            ..bot.clone()
        };
        self.post_inner(
            &bot,
            "guild.member.kick",
            json!({"guild_id": group, "user_id": user, "permanent": false}),
            false,
        )
        .await
    }

    async fn post_inner<R>(
        &self,
        bot: &BotStatus,
        method: &str,
        params: Value,
        retry: bool,
    ) -> Result<R, BotError>
    where
        R: serde::de::DeserializeOwned,
    {
        if self.console {
            return match method {
                "message.create" => {
                    println!(
                        "\x1b[36m[Bot Reply] > \x1b[0m{}",
                        params.get("content").and_then(Value::as_str).unwrap_or("")
                    );
                    Ok(serde_json::from_value(Value::Array(Vec::new()))?)
                }
                // 控制台没有私聊频道这回事，拿用户 ID 充当即可。
                "user.channel.create" => Ok(serde_json::from_value(
                    json!({"id": params.get("user_id"), "type": 1}),
                )?),
                _ => Err(format!("控制台模式不支持 Satori API: {method}").into()),
            };
        }
        self.check_declared(method)?;
        let url = format!("{}/v1/{}", self.endpoint, method);
        // QQ/Satori 主进程若被 OEM freezer 暂停，loopback HTTP 也可能无限等待。
        // message.create 留出 30 秒排队、45 秒媒体确认/重试及转换余量。
        let timeout = Duration::from_secs(if method == "message.create" { 100 } else { 65 });
        let request = || {
            let mut request = self
                .http
                .post(&url)
                .header("Satori-Platform", &bot.platform)
                .header("Satori-User-ID", &bot.login_user.get().id)
                .json(&params);
            if let Some(token) = &self.token {
                request = request.bearer_auth(token);
            }
            request.timeout(timeout)
        };
        let bytes = if retry {
            self.round_trip(method, request).await?
        } else {
            let (status, _, bytes) = read_reply(request().send().await?).await?;
            if !status.is_success() {
                return Err(api_error(method, status, &bytes));
            }
            bytes
        };
        let value = decode_response(method, &bytes)?;
        Ok(serde_json::from_value(value)?)
    }

    /// 使用标准 `upload.create` multipart 把 acumen 侧文件传给实现端。
    pub async fn upload(
        &self,
        ctx: &Context,
        data: Vec<u8>,
        name: &str,
        mime: &str,
    ) -> Result<Value, BotError> {
        self.upload_as(&ctx.bot, data, name, mime).await
    }

    /// 以指定登录上传。发送经路由换到另一条连接时，上传也要跟着走：`internal:` 链接只在
    /// 签发它的实现端里解析得开。
    pub async fn upload_as(
        &self,
        bot: &BotStatus,
        data: impl Into<axum::body::Bytes>,
        name: &str,
        mime: &str,
    ) -> Result<Value, BotError> {
        if self.console {
            return Err("控制台模式不支持文件上传".into());
        }
        self.check_declared("upload.create")?;
        let data = data.into();
        // 实现端声明了上限就别白传一遍：明知会被拒的大文件在这里直接报错。
        if let Some(limit) = self.limits().upload_bytes
            && data.len() as u64 > limit
        {
            return Err(Box::new(SatoriApiError {
                method: "upload.create".into(),
                status: 413,
                code: Some("payload_too_large".into()),
                message: format!("文件 {} 字节，超过实现端上限 {limit} 字节", data.len()),
            }));
        }
        // 上传的表单整份压在内存里、不能重放，所以不走 `round_trip` 的等待重试：失败原样交给调用方。
        let size = data.len() as u64;
        let part = reqwest::multipart::Part::stream_with_length(data, size)
            .file_name(name.to_string())
            .mime_str(mime)?;
        let mut request = self
            .http
            .post(format!("{}/v1/upload.create", self.endpoint))
            .header("Satori-Platform", &bot.platform)
            .header("Satori-User-ID", &bot.login_user.get().id)
            .multipart(reqwest::multipart::Form::new().part("file", part));
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request.timeout(Duration::from_secs(65)).send().await?;
        let (status, _, bytes) = read_reply(response).await?;
        if !status.is_success() {
            return Err(api_error("upload.create", status, &bytes));
        }
        Ok(serde_json::from_slice(&bytes)?)
    }
}

/// 同时连着几个实现端（satori-qq、satori-wx）时，每条连接都登记在这里。
#[derive(Clone)]
struct Route {
    module: Option<String>,
    client: Arc<SatoriClient>,
    bot: Arc<BotStatus>,
}

fn routes() -> std::sync::MutexGuard<'static, Vec<Route>> {
    static ROUTES: std::sync::OnceLock<std::sync::Mutex<Vec<Route>>> = std::sync::OnceLock::new();
    ROUTES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 连上（或重连上）一个实现端时登记；同一地址只留最新的一份。
fn register_route(client: Arc<SatoriClient>, bot: Arc<BotStatus>, module: Option<String>) {
    let mut routes = routes();
    routes.retain(|route| {
        route.client.connection_key() != client.connection_key()
            && (module.is_none() || route.module != module)
    });
    routes.push(Route {
        client,
        bot,
        module,
    });
}

/// 已安装的模块可能还没收到第一帧 READY，不能因为另一个账号在线就报双端正常。
pub(crate) fn connection_snapshot() -> (Vec<&'static str>, Vec<(Arc<BotStatus>, LockedWriter)>) {
    let routes = routes();
    let pending = module::expected()
        .filter(|id| {
            !routes
                .iter()
                .any(|route| route.module.as_deref() == Some(*id))
        })
        .collect();
    (pending, route_logins(&routes))
}

fn route_logins(routes: &[Route]) -> Vec<(Arc<BotStatus>, LockedWriter)> {
    routes
        .iter()
        .map(|route| (route.bot.clone(), route.client.clone()))
        .collect()
}

/// 现在连着的每条连接及其登录：不等收到事件就要往外发的（控制台试发）用它挑线路。
pub fn logins() -> Vec<(Arc<BotStatus>, LockedWriter)> {
    route_logins(&routes())
}

/// 目录：每个频道、群、用户 ID 是在哪条连接上见到的（值是 `connection_key`）。
///
/// Satori 的 ID 只在各自平台内唯一，插件手里却只有 ID。回话时事件自带的连接就是对的；
/// 定时推送这类拿着先连上的那条连接、目标却在另一个平台的调用，要靠目录找回主人。
/// 目录从入站事件和连上时的 `guild.list` 学来，不落盘：重启后第一次 `guild.list` 就补齐了。
fn directory() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, String>> {
    static DIRECTORY: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, String>>,
    > = std::sync::OnceLock::new();
    DIRECTORY
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn note_owner<'a>(client: &SatoriClient, ids: impl IntoIterator<Item = &'a str>) {
    let owner = client.connection_key();
    let mut directory = directory();
    for id in ids.into_iter().filter(|id| !id.is_empty()) {
        if directory.get(id).is_none_or(|known| known != owner) {
            directory.insert(id.to_string(), owner.to_string());
        }
    }
}

/// 参数里的目标 ID 属于另一条连接时，找出那条连接；属于当前连接或没见过就返回 None。
fn route_for(current: &SatoriClient, params: &Value) -> Option<Route> {
    let owner = {
        let directory = directory();
        ["channel_id", "guild_id", "user_id"]
            .iter()
            .filter_map(|key| params.get(*key)?.as_str())
            .find_map(|id| directory.get(id).cloned())?
    };
    if owner == current.connection_key() {
        return None;
    }
    routes()
        .iter()
        .find(|route| route.client.connection_key() == owner)
        .cloned()
}

/// 把连接上的群登记进路由目录与群目录（[`guilds`]）。`guild.list` 按 `next` 翻页；
/// 失败只记一笔，入站事件照样会补。翻到底了才算整份名单，群目录据此删掉已经退了的群。
async fn learn_guilds(client: Arc<SatoriClient>, bot: Arc<BotStatus>) {
    let mut next: Option<String> = None;
    let mut all: Vec<Value> = Vec::new();
    let mut complete = false;
    for _ in 0..50 {
        let params = match &next {
            Some(next) => json!({ "next": next }),
            None => json!({}),
        };
        let page: Value = match client.post(&bot, "guild.list", params).await {
            Ok(page) => page,
            Err(error) => {
                debug!(target: LOG_TARGET, "guild.list 失败，目录只能靠入站事件补：{error}");
                break;
            }
        };
        let guilds = page.get("data").and_then(Value::as_array);
        note_owner(
            &client,
            guilds
                .into_iter()
                .flatten()
                .filter_map(|guild| guild.get("id")?.as_str()),
        );
        all.extend(guilds.into_iter().flatten().cloned());
        next = page
            .get("next")
            .and_then(Value::as_str)
            .filter(|next| !next.is_empty())
            .map(str::to_owned);
        if next.is_none() {
            complete = true;
            break;
        }
    }
    guilds::learn_list(&bot.self_id(), &all, complete);
}

/// 控制台名单编辑器要挑选的名册：已加入的群，或好友（私聊对象）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Roster {
    Groups,
    Friends,
}

impl Roster {
    fn method(self) -> &'static str {
        match self {
            Roster::Groups => "guild.list",
            Roster::Friends => "friend.list",
        }
    }
}

/// 名册里的一条：ID、名字，以及它是在哪个平台上的。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RosterEntry {
    pub account: String,
    pub id: String,
    pub name: String,
    /// 另一个叫法（好友的昵称或备注，与 `name` 不同时才有），搜索时也认它。
    #[serde(skip_serializing_if = "String::is_empty")]
    pub alias: String,
    /// `login.platform`，如 `red`（QQ）、`wechat`。两个平台同时在线时，页面靠它区分同名的人。
    pub platform: String,
}

/// 一条分页数据读成 [`RosterEntry`]。
///
/// `guild.list` 给的是 `{id, name}`；`friend.list` 在两个实现端里都是 `{user: {id, name, nick}, nick}`
/// （与群成员同形），标准里的裸 `User` 也兼容。好友的 `name` 与 `nick` 谁是备注、谁是昵称
/// 各平台说法不一，所以取一个作名字、不同的那个留作别名，两个都能搜到。
fn roster_entry(kind: Roster, item: &Value, platform: &str) -> Option<RosterEntry> {
    let user = item.get("user").unwrap_or(item);
    let id = user
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())?;
    let text = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let (name, alias) = match kind {
        Roster::Groups => (text(item.get("name")), String::new()),
        Roster::Friends => {
            let name = text(user.get("name"));
            let nick = Some(text(user.get("nick")))
                .filter(|nick| !nick.is_empty())
                .unwrap_or_else(|| text(item.get("nick")));
            match (name.is_empty(), nick == name) {
                (true, _) => (nick, String::new()),
                (false, true) => (name, String::new()),
                (false, false) => (name, nick),
            }
        }
    };
    Some(RosterEntry {
        account: String::new(),
        id: id.to_string(),
        name,
        alias,
        platform: platform.to_string(),
    })
}

/// 把每条在线连接的名册都翻到底（`guild.list` / `friend.list` 都是标准分页列表）。
///
/// 只读，也不进目录：这是给人挑选用的，和 [`learn_guilds`] 的路由学习是两件事。某条连接离线、
/// 不支持或翻页异常就跳过它——一个坏连接不该让整张表空着。第二项是没问成的连接数，
/// 页面据此说明「这张表可能不全」。
pub(crate) async fn list_roster(kind: Roster) -> (Vec<RosterEntry>, usize) {
    const MAX_PAGES: usize = 64;
    let connected: Vec<Route> = routes()
        .iter()
        .filter(|route| !route.client.console && route.client.events_live())
        .cloned()
        .collect();
    let mut out: Vec<RosterEntry> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut failed = 0;
    for route in connected {
        let platform = route.bot.platform.clone();
        let account = route.bot.self_id();
        let mut next: Option<String> = None;
        let mut cursors = std::collections::HashSet::new();
        let mut complete = false;
        for _ in 0..MAX_PAGES {
            let params = match &next {
                Some(cursor) => json!({ "next": cursor }),
                None => json!({}),
            };
            let page: Value = match route.client.post(&route.bot, kind.method(), params).await {
                Ok(page) => page,
                Err(error) => {
                    debug!(target: LOG_TARGET, "控制台读 {} 失败（{platform}）：{error}", kind.method());
                    break;
                }
            };
            for item in page
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(mut entry) = roster_entry(kind, item, &platform) else {
                    continue;
                };
                entry.account.clone_from(&account);
                if seen.insert((platform.clone(), entry.account.clone(), entry.id.clone())) {
                    out.push(entry);
                }
            }
            next = page
                .get("next")
                .and_then(Value::as_str)
                .filter(|cursor| !cursor.is_empty())
                .map(str::to_owned);
            match &next {
                None => {
                    complete = true;
                    break;
                }
                Some(cursor) if !cursors.insert(cursor.clone()) => break,
                Some(_) => {}
            }
        }
        if !complete {
            failed += 1;
        }
    }
    (out, failed)
}

/// 向实现端问一次它声明的限额与扩展方法。两个实现端的 `internal/capabilities` 用同一份
/// `limits` / `actions` 口径；问不到不要紧，没有声明就不设防，调用方照旧自己兜底。
async fn learn_capabilities(client: Arc<SatoriClient>, bot: Arc<BotStatus>) {
    match client
        .post::<Value>(&bot, "internal/capabilities", json!({}))
        .await
    {
        Ok(capabilities) => {
            client.set_limits(limits_of(&capabilities));
            client.set_actions(&capabilities);
        }
        Err(error) => {
            debug!(target: LOG_TARGET, "internal/capabilities 失败，按没有声明限额处理：{error}");
        }
    }
}

fn limits_of(capabilities: &Value) -> Limits {
    Limits {
        upload_bytes: capabilities
            .pointer("/limits/upload_bytes")
            .and_then(Value::as_u64)
            .filter(|bytes| *bytes > 0),
    }
}

/// `login.status` 变化时记一笔。状态本身不拦调用：实现端离线时自己回 503，
/// 这里只是让日志里看得见「什么时候掉的线、什么时候回来」。
fn note_login_status(login: &Value, last: &mut Option<i64>) {
    let Some(status) = login.get("status").and_then(Value::as_i64) else {
        return;
    };
    if last.replace(status) == Some(status) {
        return;
    }
    let label = match status {
        0 => "离线",
        1 => "在线",
        2 => "连接中",
        3 => "正在断开",
        4 => "重连中",
        _ => "未知",
    };
    info!(target: LOG_TARGET, "Satori 登录状态：{label}（{status}）");
}

/// 用户自己的名字。协议里 `name` 是用户名、`nick` 是昵称，实现端各填各的：
/// satori-qq 的 `name` 是 QQ 昵称，satori-wx 的 `name` 多半缺席、昵称在 `nick`。两个都认，`name` 在前。
pub(crate) fn account_name(user: &Value) -> Option<String> {
    optional_string(user.get("name")).or_else(|| optional_string(user.get("nick")))
}

/// HTTP 成功只代表 RPC 已应答；QQ 内核可以在 JSON 中报告失败。
fn decode_response(method: &str, bytes: &[u8]) -> Result<Value, BotError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null); // Satori 的无返回值方法可以回 204。
    }
    let value: Value = serde_json::from_slice(bytes)?;
    if method.starts_with("internal/") && value.get("ok") == Some(&Value::Bool(false)) {
        return Err(format!("Satori API {method} 内核失败: {value}").into());
    }
    Ok(value)
}

/// 把非 2xx 的响应体变成错误。
///
/// 两个实现端的错误体都是 `{"code": "<机器可读的短名>", "message": "<给人看的>"}`：
/// 上游按 `code` 判断（例如 `removed_action`、`session_stabilizing`），不必去匹配会变的中文文案。
#[derive(Debug)]
pub struct SatoriApiError {
    pub method: String,
    pub status: u16,
    pub code: Option<String>,
    pub message: String,
}
impl std::fmt::Display for SatoriApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Satori API {} 失败 ({}): {}",
            self.method, self.status, self.message
        )?;
        if let Some(code) = &self.code {
            write!(f, " [code={code}]")?;
        }
        Ok(())
    }
}
impl std::error::Error for SatoriApiError {}

/// 503 / 429 之后愿意为「稍后再来」累计等待的时间。satori-qq 的会话稳定期默认 30 秒。
const UNAVAILABLE_PATIENCE: Duration = Duration::from_secs(45);

/// `Retry-After` 的秒数形式；HTTP 日期形式实现端不会发，不解析。
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(Duration::from_secs)
}

async fn read_reply(
    response: reqwest::Response,
) -> Result<(reqwest::StatusCode, Option<Duration>, Vec<u8>), BotError> {
    let status = response.status();
    let retry_after = retry_after(response.headers());
    let bytes = response.bytes().await?;
    Ok((status, retry_after, bytes.to_vec()))
}

fn api_error(method: &str, status: reqwest::StatusCode, bytes: &[u8]) -> BotError {
    let parsed = serde_json::from_slice::<Value>(bytes).ok();
    let text = |key: &str| {
        parsed
            .as_ref()
            .and_then(|v| v.get(key)?.as_str())
            .map(str::to_owned)
    };
    Box::new(SatoriApiError {
        method: method.into(),
        status: status.as_u16(),
        code: text("code"),
        message: text("message").unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned()),
    })
}

/// Tasks must also be stopped when READY or a connected hook returns early.
struct AbortTask(tokio::task::JoinHandle<()>);
impl Drop for AbortTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
struct EventCursor {
    sn: Option<i64>,
    session: Option<String>,
    account: Option<(String, String)>,
}
impl EventCursor {
    fn ready(&mut self, ready: &Value, platform: &str, user: &str) {
        let session = session_id(ready);
        let account = (platform.to_string(), user.to_string());
        if self.session != session || self.account.as_ref().is_some_and(|v| v != &account) {
            self.sn = None;
        }
        self.session = session;
        self.account = Some(account);
    }
    fn accept(&mut self, body: &Value) -> bool {
        // Login events do not participate in resumption.
        if body
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|t| t.starts_with("login-"))
        {
            return true;
        }
        let Some(sn) = body.get("sn").and_then(event_sn) else {
            return true;
        };
        if self.sn.is_some_and(|previous| sn <= previous) {
            return false;
        }
        self.sn = Some(sn);
        true
    }
}

/// 实现端进程的会话标识：各实现把它放在自己的扩展对象里（`satori_qq`、`satori_wx`），
/// 形如 `{"session_id": "...", "sn": ...}`。标识变了就是实现端重启过，旧游标不再作数。
fn session_id(ready: &Value) -> Option<String> {
    ready
        .get("body")?
        .as_object()?
        .values()
        .find_map(|extension| extension.get("session_id")?.as_str())
        .map(str::to_owned)
}

/// 事件序号是整数；容忍写成 `1.79e+15` 或 `123.0` 的浮点形态（整数值），否则游标会漏记这一条。
fn event_sn(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        value
            .as_f64()
            .filter(|float| float.fract() == 0.0 && float.abs() < 9_007_199_254_740_992.0)
            .map(|float| float as i64)
    })
}

fn belongs_to_login(body: &Value, bot: &BotStatus) -> bool {
    let platform = body.pointer("/login/platform").and_then(Value::as_str);
    let user = body.pointer("/login/user/id").map(|id| raw_id(Some(id)));
    platform.is_none_or(|p| p == bot.platform)
        && user
            .as_ref()
            .is_none_or(|id| id.is_empty() || *id == bot.login_user.get().id)
}

pub fn entry(
    bot_config: BotConfig,
    global_config: Arc<RwLock<AppConfig>>,
    db: DatabaseConnection,
    scheduler: Arc<Scheduler>,
    save_lock: Arc<AsyncMutex<()>>,
    config_path: Arc<str>,
) -> BoxFuture<'static, ()> {
    Box::pin(async move {
        run_bot_loop(
            bot_config,
            global_config,
            db,
            scheduler,
            save_lock,
            config_path,
        )
        .await;
    })
}

/// Satori 主循环：3 秒起指数退避，最长 60 秒。
pub async fn run_bot_loop(
    bot_config: BotConfig,
    global_config: Arc<RwLock<AppConfig>>,
    db: DatabaseConnection,
    scheduler: Arc<Scheduler>,
    save_lock: Arc<AsyncMutex<()>>,
    config_path: Arc<str>,
) {
    let mut backoff = Duration::from_secs(3);
    // 最后一个收到的事件序列号。重连时带上它，实现端会补推断线期间的事件。
    let mut session_sn = EventCursor::default();
    loop {
        // 跟随模块的连接每轮现读端口与令牌：模块管理页里改了，下次重连就换过来。
        let config = match module::resolve(&bot_config).await {
            Ok(config) => config,
            Err(module::Unavailable::Skip(reason)) => {
                info!(target: LOG_TARGET, "{reason}。");
                return;
            }
            Err(module::Unavailable::Retry(reason)) => {
                warn!(target: LOG_TARGET, "{reason}，{backoff:?} 后重试。");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_mins(1));
                continue;
            }
        };
        let endpoint = config.url.clone().unwrap_or_default();
        let connected_at = std::time::Instant::now();
        let result = connect_and_listen(
            &config,
            global_config.clone(),
            db.clone(),
            scheduler.clone(),
            save_lock.clone(),
            config_path.clone(),
            &mut session_sn,
        )
        .await;
        // 连上过一阵（≥60 秒）才断的，是网络或对端的一次抖动：带着 sn 马上恢复就行，不必按失败累计的
        // 间隔等。先重置再打日志，日志里的间隔才是真正要等的那个。
        if connected_at.elapsed() >= Duration::from_secs(60) {
            backoff = Duration::from_secs(1);
        }
        match result {
            Ok(()) => {
                warn!(target: LOG_TARGET, "Satori [{}] 连接断开，{:?} 后重连...", endpoint, backoff);
            }
            Err(err) => {
                error!(target: LOG_TARGET, "Satori [{}] 连接失败: {}。{:?} 后重试...", endpoint, err, backoff);
            }
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

/// 协议规定应用每 10 秒发一次 `PING`，实现端回 `PONG`。
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);

const OP_EVENT: i64 = 0;
const OP_PING: i64 = 1;
const OP_PONG: i64 = 2;
const OP_IDENTIFY: i64 = 3;
const OP_READY: i64 = 4;
const OP_META: i64 = 5;

#[allow(clippy::too_many_arguments)]
async fn connect_and_listen(
    config: &BotConfig,
    global_config: Arc<RwLock<AppConfig>>,
    db: DatabaseConnection,
    scheduler: Arc<Scheduler>,
    save_lock: Arc<AsyncMutex<()>>,
    config_path: Arc<str>,
    session_sn: &mut EventCursor,
) -> Result<(), BotError> {
    let endpoint = normalize_endpoint(config.url.as_deref().ok_or("Satori URL 未配置")?)?;
    let events_url = events_url(&endpoint)?;
    let request = events_url.into_client_request()?;
    // 冻结的进程仍能完成 TCP 握手，却不会处理 WebSocket 升级。
    // READY 的超时只覆盖 IDENTIFY 之后，这里单独覆盖 DNS、TCP、TLS 与升级。
    let handshake = if is_loopback_http(&endpoint) { 8 } else { 30 };
    let (stream, _) = tokio::time::timeout(Duration::from_secs(handshake), connect_async(request))
        .await
        .map_err(|_| "Satori WebSocket 握手超时")??;
    let (mut ws_write, mut ws_read) = stream.split();

    // 出站帧统一走一条队列：心跳任务和事件循环都只是往队列里投递。
    let (outbound, mut outbound_rx) = tokio::sync::mpsc::channel::<String>(8);
    let _writer_task = AbortTask(tokio::spawn(async move {
        while let Some(text) = outbound_rx.recv().await {
            if ws_write.send(WsMessage::Text(text.into())).await.is_err() {
                break;
            }
        }
        let _ = ws_write.close().await;
    }));

    let token = effective_token(config);
    let mut identify_body = json!({});
    if let Some(token) = token.as_deref() {
        identify_body["token"] = json!(token);
    }
    // 省略 sn 表示开新会话；带上 sn 则请求补推断线期间的事件。
    if let Some(sn) = session_sn.sn {
        identify_body["sn"] = json!(sn);
        info!(target: LOG_TARGET, "Satori [{}] 尝试从 sn={} 恢复会话。", endpoint, sn);
    }
    outbound.try_send(json!({"op": OP_IDENTIFY, "body": identify_body}).to_string())?;

    let ready = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(frame) = ws_read.next().await {
            let frame = frame?;
            if let WsMessage::Text(text) = frame {
                let packet: Value = serde_json::from_str(&text)?;
                if packet.get("op").and_then(Value::as_i64) == Some(OP_READY) {
                    return Ok::<Value, BotError>(packet);
                }
            }
        }
        Err("Satori 在 READY 前关闭连接".into())
    })
    .await
    // 超时可能只是宿主正在恢复，保留游标供下轮补推。
    .map_err(|_| BotError::from("等待 Satori READY 超时"))?;
    let ready = match ready {
        Ok(ready) => ready,
        Err(error) => {
            // 带着旧游标恢复被拒（对方在 IDENTIFY 后直接关连接）：这个游标再也用不上了，
            // 不丢掉的话每次重连都带着它被拒，永远连不上。丢掉后新会话只会漏掉断线期间的事件。
            if session_sn.sn.take().is_some() {
                warn!(target: LOG_TARGET, "Satori [{}] 会话恢复没有成功（{error}），丢弃旧游标，下次重新开始。", endpoint);
            }
            return Err(error);
        }
    };

    let login = ready
        .pointer("/body/logins/0")
        .ok_or("Satori READY 未提供登录信息")?;
    let user = login.get("user").unwrap_or(&Value::Null);
    let bot_status = Arc::new(BotStatus {
        adapter: login
            .get("adapter")
            .and_then(Value::as_str)
            .unwrap_or("satori-qq")
            .to_string(),
        platform: login
            .get("platform")
            .and_then(Value::as_str)
            .unwrap_or("red")
            .to_string(),
        login_user: login_user_of(user).into(),
    });
    session_sn.ready(
        &ready,
        &bot_status.platform,
        &bot_status.login_user.get().id,
    );
    let writer = Arc::new(SatoriClient::new(endpoint.clone(), token));
    writer.set_proxy_urls(proxy_urls(&ready));
    writer.set_features(login);
    // 部分第三方实现端不声明 status，保留它们以 READY 表示在线的约定。
    writer.login_online.store(true, Ordering::Release);
    writer.update_online(login);
    writer.events_live.store(true, Ordering::Release);
    let _live = LiveSession(writer.clone());
    register_route(writer.clone(), bot_status.clone(), config.module.clone());
    // 有些实现端的登录快照不带头像（旧版知言就是其中之一）。账号自己就是一个可查的
    // User，连上后补一次即可；查不到、没声明 user.get 或地址不是 http(s) 时静默作罢，
    // 登录快照不受影响。拿到后控制台与头像缓存会自然跟上。
    if bot_status.login_user.get().avatar.is_none() {
        let client = writer.clone();
        let bot = bot_status.clone();
        tokio::spawn(async move {
            let id = bot.login_user.get().id.clone();
            if id.is_empty() {
                return;
            }
            if let Ok(user) = client
                .post::<Value>(&bot, "user.get", json!({"user_id": id}))
                .await
                && let Some(avatar) = optional_string(user.get("avatar"))
                    .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
            {
                let current = bot.login_user.get();
                if current.id == id && current.avatar.is_none() {
                    bot.login_user.set(LoginUser {
                        avatar: Some(avatar),
                        ..current.as_ref().clone()
                    });
                }
            }
        });
    }
    tokio::spawn(learn_guilds(writer.clone(), bot_status.clone()));
    tokio::spawn(learn_capabilities(writer.clone(), bot_status.clone()));
    let matcher = Arc::new(Matcher::new());

    info!(
        target: LOG_TARGET,
        "Bot [{}] 连接成功！(Satori {}/{}, login={})",
        endpoint,
        bot_status.adapter,
        bot_status.platform,
        bot_status.login_user.get().id
    );

    let connected_ctx = Context {
        event: EventType::Init,
        config: global_config.clone(),
        config_save_lock: save_lock.clone(),
        db: db.clone(),
        scheduler: scheduler.clone(),
        matcher: matcher.clone(),
        config_path: config_path.clone(),
        bot: bot_status.clone(),
        agent_command: false,
    };
    let _heartbeat = AbortTask(tokio::spawn({
        let outbound = outbound.clone();
        async move {
            let ping = json!({"op": OP_PING, "body": {}}).to_string();
            loop {
                tokio::time::sleep(HEARTBEAT_INTERVAL).await;
                if outbound.try_send(ping.clone()).is_err() {
                    break;
                }
            }
        }
    }));

    plugins::do_connected(connected_ctx, writer.clone()).await?;

    listen(
        &mut ws_read,
        &outbound,
        &writer,
        &bot_status,
        &global_config,
        &db,
        &scheduler,
        &save_lock,
        &config_path,
        &matcher,
        session_sn,
    )
    .await
}

/// 最近一次从实现端收到帧（事件或 PONG）的时刻（Unix 秒），0 = 还没连上过。
static HEARD_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

/// 事件连接上一次有动静是什么时候：心跳每隔几十秒就有一个 PONG，久没动静就是断了。
/// 清理潜水据此记下机器人哪些时候在收消息，断开的那几段里谁说过话它不知道。
pub fn heard_at() -> i64 {
    HEARD_AT.load(Ordering::Relaxed)
}

/// 事件循环：`EVENT` 进插件流水线，`META` 刷新代理路由，`PING` 回 `PONG`。
#[allow(clippy::too_many_arguments)]
async fn listen(
    ws_read: &mut futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    >,
    outbound: &tokio::sync::mpsc::Sender<String>,
    writer: &LockedWriter,
    bot_status: &Arc<BotStatus>,
    global_config: &Arc<RwLock<AppConfig>>,
    db: &DatabaseConnection,
    scheduler: &Arc<Scheduler>,
    save_lock: &Arc<AsyncMutex<()>>,
    config_path: &Arc<str>,
    matcher: &Arc<Matcher>,
    session_sn: &mut EventCursor,
) -> Result<(), BotError> {
    let mut pong_deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut login_status = None;
    loop {
        let frame = tokio::select! {
            frame = ws_read.next() => match frame { Some(frame) => frame?, None => return Ok(()) },
            _ = tokio::time::sleep_until(pong_deadline) => return Err("Satori PONG 超时".into()),
        };
        HEARD_AT.store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
        match frame {
            WsMessage::Text(text) => {
                let packet: Value = match serde_json::from_str(&text) {
                    Ok(packet) => packet,
                    Err(err) => {
                        warn!(target: LOG_TARGET, "忽略无效 Satori 帧: {}", err);
                        continue;
                    }
                };
                match packet.get("op").and_then(Value::as_i64) {
                    Some(OP_EVENT) => {
                        let Some(body) = packet.get("body") else {
                            continue;
                        };
                        // Cursor belongs to this login, not to the entire WS stream. A foreign
                        // login's higher sn must never cause our replayed messages to be lost.
                        if !belongs_to_login(body, bot_status) {
                            if matches!(
                                body.get("type").and_then(Value::as_str),
                                Some("login-updated" | "login-removed")
                            ) && bot_status.adapter == "satori-qq"
                            {
                                return Ok(()); // same slot changed account; obtain a fresh READY
                            }
                            continue;
                        }
                        if !session_sn.accept(body) {
                            continue;
                        }
                        if let Some("login-added" | "login-updated" | "login-removed") =
                            body.get("type").and_then(Value::as_str)
                        {
                            if body["type"] == "login-removed" {
                                return Ok(());
                            }
                            if let Some(login) = body.get("login") {
                                writer.set_features(login);
                                writer.update_online(login);
                                note_login_status(login, &mut login_status);
                            }
                            apply_login_update(body, bot_status);
                            continue;
                        }
                        let event = match normalize_event(body, bot_status, &writer.resources()) {
                            Ok(event) => event,
                            Err(err) => {
                                warn!(target: LOG_TARGET, "Satori 事件转换失败: {}", err);
                                continue;
                            }
                        };
                        // 时效锚点要和实现端的记账一致，必须先于插件流水线记下。
                        note_inbound(&event);
                        plugins::lurker::purge::observe(&event);
                        note_owner(
                            writer,
                            ["group_id", "user_id", "channel_id"]
                                .into_iter()
                                .filter_map(|key| event.get_str(key)),
                        );
                        note_direct_channel(writer, &event);
                        let writer = writer.clone();
                        let config = global_config.clone();
                        let db = db.clone();
                        let scheduler = scheduler.clone();
                        let save_lock = save_lock.clone();
                        let config_path = config_path.clone();
                        let matcher = matcher.clone();
                        let bot = bot_status.clone();
                        let processing = process_event(
                            event,
                            writer,
                            config,
                            db,
                            scheduler,
                            save_lock,
                            config_path,
                            matcher,
                            bot,
                        );
                        tokio::spawn(async move {
                            let _busy = plugins::restart::busy();
                            if let Err(err) = processing.await {
                                error!(target: LOG_TARGET, "Satori event processing error: {}", err);
                            }
                        });
                    }
                    // 协议里 PING 由应用发出，这里回 PONG 只是兼容反向心跳的实现端。
                    Some(OP_PING) => {
                        outbound.try_send(json!({"op": OP_PONG, "body": {}}).to_string())?;
                    }
                    Some(OP_PONG) => {
                        pong_deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                    }
                    Some(OP_META) => {
                        if let Some(body) = packet.get("body") {
                            writer.set_proxy_urls(proxy_urls(body));
                        }
                    }
                    _ => {}
                }
            }
            WsMessage::Close(_) => return Ok(()),
            _ => {}
        }
    }
}

/// `login-updated` 的 `login` 是实现端当前认定的登录。账号变了就把共享账号换过去，
/// 出站请求的选择器与插件的自我识别都跟着走；否则实现端会把请求判成指向另一个登录。
fn apply_login_update(body: &Value, bot: &BotStatus) {
    let Some(login) = body.get("login") else {
        return;
    };
    let updated = login_user_of(login.get("user").unwrap_or(&Value::Null));
    if updated.id.is_empty() || updated.id != bot.login_user.get().id {
        // 账号未知的快照给不出可用账号，保留现有值。
        return;
    }
    let previous = bot.login_user.get();
    if previous.id == updated.id
        && previous.name == updated.name
        && previous.nick == updated.nick
        && previous.avatar == updated.avatar
    {
        return;
    }
    info!(
        target: LOG_TARGET,
        "Satori 登录账号更新：{} → {}",
        previous.id,
        updated.id
    );
    bot.login_user.set(updated);
}

/// `READY` 的 `logins[].user` 与 `login-updated` 的 `login.user` 是同一份结构。
fn login_user_of(user: &Value) -> LoginUser {
    LoginUser {
        // 原样保留：satori-wx 的账号是 wxid，按数字解析会变成空账号。
        id: raw_id(user.get("id")),
        name: optional_string(user.get("name")),
        nick: optional_string(user.get("nick")),
        avatar: optional_string(user.get("avatar")),
    }
}

/// `READY` 与 `META` 的 body 都带 `proxy_urls`，取值规则一致。
fn proxy_urls(packet: &Value) -> Vec<String> {
    packet
        .pointer("/body/proxy_urls")
        .or_else(|| packet.get("proxy_urls"))
        .and_then(Value::as_array)
        .map(|urls| {
            urls.iter()
                .filter_map(Value::as_str)
                .filter(|url| !url.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn effective_token(config: &BotConfig) -> Option<String> {
    std::env::var("ACUMEN_SATORI_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            config
                .access_token
                .clone()
                .filter(|value| !value.trim().is_empty())
        })
}

fn normalize_endpoint(raw: &str) -> Result<String, BotError> {
    let mut url = url::Url::parse(raw.trim())?;
    match url.scheme() {
        "ws" => url.set_scheme("http").map_err(|_| "无法转换 Satori URL")?,
        "wss" => url.set_scheme("https").map_err(|_| "无法转换 Satori URL")?,
        "http" | "https" => {}
        scheme => return Err(format!("不支持的 Satori URL scheme: {scheme}").into()),
    }
    let path = url.path().trim_end_matches('/').to_string();
    let base_path = path.strip_suffix("/v1/events").unwrap_or(&path).to_string();
    url.set_path(&base_path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url.as_str().trim_end_matches('/').to_string())
}

fn events_url(endpoint: &str) -> Result<String, BotError> {
    let mut url = url::Url::parse(endpoint)?;
    match url.scheme() {
        "http" => url
            .set_scheme("ws")
            .map_err(|_| "无法转换 Satori events URL")?,
        "https" => url
            .set_scheme("wss")
            .map_err(|_| "无法转换 Satori events URL")?,
        _ => return Err("Satori endpoint 必须是 http(s) URL".into()),
    }
    url.set_path(&format!("{}/v1/events", url.path().trim_end_matches('/')));
    Ok(url.into())
}

/// Prepare conversation state synchronously in receive order; only then spawn/poll
/// the returned future. Serializing the entire pipeline would block interactive commands.
#[allow(clippy::too_many_arguments)]
pub fn process_event(
    event: Event,
    writer: LockedWriter,
    config: Arc<RwLock<AppConfig>>,
    db: DatabaseConnection,
    scheduler: Arc<Scheduler>,
    save_lock: Arc<AsyncMutex<()>>,
    config_path: Arc<str>,
    matcher: Arc<Matcher>,
    bot: Arc<BotStatus>,
) -> BoxFuture<'static, Result<(), BotError>> {
    if let Some(group_id) = event.get_str("group_id").filter(|id| !id.is_empty()) {
        let allowed = config.read().unwrap().global_filter.allows(group_id);
        if !allowed {
            return Box::pin(async { Ok(()) });
        }
    }

    let mut ctx = Context {
        event: EventType::Satori(event),
        config,
        config_save_lock: save_lock,
        db,
        scheduler,
        matcher,
        config_path,
        bot,
        agent_command: false,
    };
    // Matcher dispatch only uses a synchronous mutex. Consume interactive input in
    // receive order as well, and let consumed messages interrupt pending repeats.
    if let EventType::Satori(event) = &ctx.event
        && event.get_str("post_type") == Some("message")
    {
        if let Some(event) = ctx.matcher.dispatch(event.clone()) {
            ctx.event = EventType::Satori(event);
        } else {
            plugins::consumed(&ctx, &writer);
            return Box::pin(async { Ok(()) });
        }
    }
    let before_pipeline = plugins::receive(&mut ctx, &writer);
    Box::pin(async move {
        before_pipeline.await;
        plugins::run(ctx, writer).await?;
        Ok(())
    })
}

pub async fn send_msg<M>(
    ctx: &Context,
    writer: LockedWriter,
    group_id: Option<&str>,
    user_id: Option<&str>,
    message: M,
) -> Result<(), BotError>
where
    M: Serialize,
{
    dispatch_send(ctx, writer, group_id, user_id, message, None)
        .await
        .map(|_| ())
}

/// 发送消息并返回实现端分配的第一条消息 ID。
///
/// AI News 等需要让后续引用回复精确关联原消息的功能应使用此接口；普通发送
/// 仍使用 [`send_msg`]，无需关心回执内容。
pub async fn send_msg_id<M>(
    ctx: &Context,
    writer: LockedWriter,
    group_id: Option<&str>,
    user_id: Option<&str>,
    message: M,
) -> Result<Option<String>, BotError>
where
    M: Serialize,
{
    Ok(dispatch_send(ctx, writer, group_id, user_id, message, None)
        .await?
        .into_iter()
        .next())
}

/// 发送一条「群聊已经往前走了就不必再说」的消息，并返回实现端分配的消息 ID。
///
/// 搭话用它：模型思考加上模拟打字往往要十几秒，中间群里又说了话的话，这句就
/// 不该再落地了。acumen 自己已经在发送前查过一次窗口，但请求交给实现端之后还要
/// 排队，那一段只有实现端看得见——所以把同一个判断也交给它。
pub async fn send_fresh_msg_id<M>(
    ctx: &Context,
    writer: LockedWriter,
    group_id: Option<&str>,
    user_id: Option<&str>,
    message: M,
    freshness: Option<Freshness>,
) -> Result<Option<String>, BotError>
where
    M: Serialize,
{
    Ok(
        dispatch_send_with(ctx, writer, group_id, user_id, message, None, freshness)
            .await?
            .into_iter()
            .next(),
    )
}

/// 发送一条「时过境迁就不发」的消息：过完 `BeforeSend` 之后适配器还会再问一次 `guard`，
/// 对话已经往前走了就丢弃（复读用它）。
pub async fn send_guarded_msg<M: Serialize>(
    ctx: &Context,
    writer: LockedWriter,
    group_id: Option<&str>,
    user_id: Option<&str>,
    message: M,
    guard: Arc<dyn SendGuard>,
) -> Result<(), BotError> {
    dispatch_send(ctx, writer, group_id, user_id, message, Some(guard))
        .await
        .map(|_| ())
}

async fn dispatch_send<M>(
    ctx: &Context,
    writer: LockedWriter,
    group_id: Option<&str>,
    user_id: Option<&str>,
    message: M,
    guard: Option<Arc<dyn SendGuard>>,
) -> Result<Vec<String>, BotError>
where
    M: Serialize,
{
    dispatch_send_with(ctx, writer, group_id, user_id, message, guard, None).await
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_send_with<M>(
    ctx: &Context,
    writer: LockedWriter,
    group_id: Option<&str>,
    user_id: Option<&str>,
    message: M,
    guard: Option<Arc<dyn SendGuard>>,
    freshness: Option<Freshness>,
) -> Result<Vec<String>, BotError>
where
    M: Serialize,
{
    let (message_type, group_id, user_id) = if let Some(id) = group_id.filter(|id| !id.is_empty()) {
        ("group", Some(id), None)
    } else if let Some(id) = user_id.filter(|id| !id.is_empty()) {
        ("private", None, Some(id))
    } else {
        return Ok(Vec::new());
    };
    // 带文件/视频/语音的消息由实现端拆开发（顺媒体在 QQ 里必须单独成条，同条的
    // 引用、@、文字会把它顶成空气泡）。这里原样交给它：一次调用可能真发出几条，
    // 回执数组里就是多个 ID。见 satori-qq 的 `docs/SATORI_SUPPORT.md`。
    let params = simd_json::serde::to_owned_value(json!({
        "message_type": message_type,
        "group_id": group_id,
        "user_id": user_id,
        "message": serde_json::to_value(message)?,
    }))?;
    let original_event = match &ctx.event {
        EventType::Satori(event) => Some(event.clone()),
        EventType::BeforeSend(packet) => packet.original_event.clone(),
        EventType::Init => None,
    };
    let receipt_message_ids = Arc::new(std::sync::Mutex::new(Vec::new()));
    let packet = SendPacket {
        action: "message.create".to_string(),
        guard,
        freshness,
        params,
        original_event,
        receipt_message_ids: receipt_message_ids.clone(),
    };
    let next = Context {
        event: EventType::BeforeSend(packet),
        config: ctx.config.clone(),
        config_save_lock: ctx.config_save_lock.clone(),
        db: ctx.db.clone(),
        scheduler: ctx.scheduler.clone(),
        matcher: ctx.matcher.clone(),
        config_path: ctx.config_path.clone(),
        bot: ctx.bot.clone(),
        agent_command: ctx.agent_command,
    };
    plugins::run(next, writer).await?;
    Ok(receipt_message_ids
        .lock()
        .map_err(|_| "发送回执锁已损坏")?
        .clone())
}

/// 执行插件修改后的发送包。
pub async fn dispatch_packet(
    ctx: &Context,
    writer: LockedWriter,
    packet: &SendPacket,
) -> Result<(), BotError> {
    let group_id = packet.group_id();
    let user_id = packet.user_id();
    if group_id.is_none() && user_id.is_none() {
        return Ok(());
    }
    // 目标不在当前连接上（定时推送拿的是先连上的那条）就换到它所在的连接。
    let (client, bot) = match route_for(&writer, &json!({"guild_id": group_id, "user_id": user_id}))
    {
        Some(route) => (route.client, route.bot),
        None => (writer.clone(), ctx.bot.clone()),
    };
    let channel_id = match (group_id, user_id) {
        (Some(group_id), _) => group_id.to_string(),
        (None, Some(user_id)) => {
            direct_channel(&client, &bot, packet.original_event.as_ref(), user_id).await?
        }
        (None, None) => unreachable!(),
    };
    if let Some(guard) = &packet.guard
        && !guard.is_current()
    {
        debug!(target: LOG_TARGET, "发送前丢弃已过时的条件发送");
        return Ok(());
    }
    // 内联的 base64 / data: 媒体先 upload.create 换成 internal: 链接（资源指南的推荐做法）。
    let content = match packet.message() {
        Some(message) => message::to_content(&inline::externalize(&client, &bot, message).await),
        None => String::new(),
    };
    let mut params = json!({"channel_id": &channel_id, "content": content});
    // 被动请求：来源事件带 referrer 的话，原样交还给发出它的那个登录。
    if let Some(referrer) = referrer_for(packet.original_event.as_ref(), &bot) {
        params["referrer"] = referrer;
    }
    // 条件发送（复读）的闸自带一份时效条件；其余调用方（搭话）自己带一份来。
    let freshness = packet
        .guard
        .as_ref()
        .and_then(|guard| guard.freshness())
        .or_else(|| packet.freshness.clone());
    if let Some(freshness) = freshness
        && bot.adapter == "satori-qq"
    {
        params["satori_qq"] = json!({
            "if_latest_message_id": freshness.message_id,
            "expires_at": freshness.expires_at,
        });
    }
    let created: Vec<Value> = client.post(&bot, "message.create", params).await?;
    // 消息真的落地了才记账：失手的那条不算「说出去了」，工具那边也就不该报告它。
    // `message()` 交回来的是打包后的元素值；这里要看的是它落地的文字形态。
    let summary = packet.message().and_then(|value| {
        simd_json::serde::from_owned_value::<crate::message::Message>(value.clone()).ok()
    });
    record_outbound(&channel_id, summary.as_ref());
    let ids: Vec<String> = created
        .iter()
        .map(|message| raw_id(message.get("id")))
        .filter(|id| !id.is_empty())
        .collect();
    *packet
        .receipt_message_ids
        .lock()
        .map_err(|_| "发送回执锁已损坏")? = ids.clone();
    let receipt = plugins::Receipt {
        packet,
        bot: &bot,
        channel_id: &channel_id,
        message_ids: &ids,
    };
    plugins::delivered(ctx, &writer, &receipt).await;
    Ok(())
}

/// 被动请求（[`referrer`](https://satori.chat/advanced/passive.html)）：实现端在事件里下发的
/// 来源上下文，回复时要原样作为 `message.create` 的参数传回，平台才认得这是对那次触发的响应。
/// 内容由适配器定义，不解读。只交还给发出它的登录：事件的 `login` 与这次发送用的登录不是
/// 同一个（比如定时推送换到了另一条连接）就不带。
fn referrer_for(event: Option<&Event>, bot: &BotStatus) -> Option<Value> {
    let body = event?.get("_satori")?;
    let referrer = body.get("referrer").filter(|value| {
        !matches!(
            value,
            simd_json::OwnedValue::Static(simd_json::StaticNode::Null)
        )
    })?;
    let platform = body
        .get("login")
        .and_then(|login| login.get_str("platform"));
    let user = body
        .get("login")
        .and_then(|login| login.get("user"))
        .and_then(|user| user.get_str("id"));
    let same_login = platform.is_none_or(|platform| platform == bot.platform)
        && user.is_none_or(|user| user.is_empty() || user == bot.self_id());
    if !same_login {
        return None;
    }
    serde_json::to_value(referrer).ok()
}

/// 私聊频道：`(connection_key, user_id) → channel.id`。
fn direct_channels()
-> std::sync::MutexGuard<'static, std::collections::HashMap<(String, String), String>> {
    static CHANNELS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<(String, String), String>>,
    > = std::sync::OnceLock::new();
    CHANNELS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// 别人发来的私聊顺手记下它的频道；自己发的不记（那是对方的频道，不是自己的）。
fn note_direct_channel(client: &SatoriClient, event: &Event) {
    if event.get_str("message_type") != Some("private") {
        return;
    }
    let (Some(user), Some(channel)) = (event.get_str("user_id"), event.get_str("channel_id"))
    else {
        return;
    };
    if user.is_empty() || channel.is_empty() || Some(user) == event.get_str("self_id") {
        return;
    }
    direct_channels().insert(
        (client.connection_key().to_string(), user.to_string()),
        channel.to_string(),
    );
}

/// Satori 里消息发往频道；私聊要先知道和这个人的私聊频道。
///
/// 回话时触发事件本身就在那个频道里（包括自己在「文件传输助手」这类频道里发的指令），
/// 直接用；否则查缓存，再不行问实现端 `user.channel.create`。
async fn direct_channel(
    client: &SatoriClient,
    bot: &BotStatus,
    original: Option<&Event>,
    user_id: &str,
) -> Result<String, BotError> {
    if let Some(event) = original
        && event.get_str("message_type") == Some("private")
        && let Some(channel) = event.get_str("channel_id").filter(|id| !id.is_empty())
        && [Some(user_id), event.get_str("self_id")].contains(&event.get_str("user_id"))
    {
        return Ok(channel.to_string());
    }
    let key = (client.connection_key().to_string(), user_id.to_string());
    if let Some(channel) = direct_channels().get(&key) {
        return Ok(channel.clone());
    }
    let channel: Value = client
        .post(bot, "user.channel.create", json!({ "user_id": user_id }))
        .await?;
    let id = raw_id(channel.get("id"));
    if id.is_empty() {
        return Err(format!("user.channel.create 没给出频道：{channel}").into());
    }
    direct_channels().insert(key, id.clone());
    Ok(id)
}

fn normalize_event(
    body: &Value,
    bot: &BotStatus,
    proxy: &message::ResourceProxy,
) -> Result<Event, BotError> {
    let event_type = body.get("type").and_then(Value::as_str).unwrap_or("");
    let timestamp = body
        .get("timestamp")
        .and_then(Value::as_i64)
        .unwrap_or_default()
        / 1000;
    let guild = body.get("guild").unwrap_or(&Value::Null);
    let channel = body.get("channel").unwrap_or(&Value::Null);
    let user = body.get("user").unwrap_or(&Value::Null);
    let member = body.get("member").unwrap_or(&Value::Null);
    let guild_id = raw_id(guild.get("id"));
    let group_id = if !guild_id.is_empty() {
        guild_id
    } else if channel.get("type").and_then(Value::as_i64) == Some(0) {
        raw_id(channel.get("id"))
    } else {
        String::new()
    };
    // satori-qq 给 QQ 客户端手发的消息挂虚拟作者 `qq-client:{uin}`，真实账号在扩展字段里。
    let user_id = body
        .pointer("/satori_qq/actual_user_id")
        .map(|id| raw_id(Some(id)))
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| raw_id(user.get("id").or_else(|| member.pointer("/user/id"))));
    // 协议规定每个事件都自带 login 资源，多登录场景下它才是这条事件的归属账号；
    // 缺失时退回当前记录的登录号。
    let self_id = Some(raw_id(body.pointer("/login/user/id")))
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| bot.self_id());
    guilds::observe(&self_id, &group_id, event_type, body);
    let mut out = json!({
        "time": timestamp,
        "self_id": self_id,
        "satori_type": event_type,
        "channel_id": raw_id(channel.get("id")),
        "_satori": body,
    });

    if event_type == "message-created" {
        let message = body.get("message").unwrap_or(&Value::Null);
        let content = message.get("content").and_then(Value::as_str).unwrap_or("");
        let chain = message::from_content_with(content, proxy);
        let raw_message = chain
            .0
            .iter()
            .filter(|segment| segment.type_ == "text")
            .filter_map(|segment| segment.data.get("text").and_then(|value| value.as_str()))
            .collect::<String>();
        let group = !group_id.is_empty();
        out["post_type"] = json!("message");
        out["message_type"] = json!(if group { "group" } else { "private" });
        out["sub_type"] = json!(if group { "normal" } else { "friend" });
        if group {
            let pick = |key: &str| {
                guild
                    .get(key)
                    .or_else(|| channel.get(key))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            };
            out["group_id"] = json!(group_id);
            out["group_name"] = json!(pick("name"));
            out["group_avatar"] = json!(pick("avatar"));
        }
        out["user_id"] = json!(user_id);
        // 号主手发的消息：satori-qq 挂在 `satori_qq`，satori-wx 挂在 `satori_wx`。
        out["manual_self"] = json!(
            ["/satori_qq/manual_self", "/satori_wx/manual_self"]
                .iter()
                .any(|path| body.pointer(path).and_then(Value::as_bool) == Some(true))
        );
        out["message_id"] = json!(raw_id(message.get("id")));
        out["raw_message"] = json!(raw_message);
        out["message"] = serde_json::to_value(chain)?;
        let role = roles::role_of(member).unwrap_or("member");
        // 发言者明说是群主或管理员就记下：成员表没拉下来时实现端会把身份写成普通成员，
        // 所以反过来的「member」不拿来覆盖查到的结果。
        if group && api::is_staff(role) {
            roles::learn(&self_id, &group_id, &user_id, role);
        }
        out["sender"] = json!({
            "user_id": user_id,
            "nickname": account_name(user).unwrap_or_default(),
            "card": member.get("nick").or_else(|| member.get("name")).and_then(Value::as_str).unwrap_or(""),
            "avatar": member.get("avatar").or_else(|| user.get("avatar")).and_then(Value::as_str).unwrap_or(""),
            "role": role,
        });
    } else {
        let (post_type, notice_type, request_type, sub_type) = match event_type {
            "message-deleted" => ("notice", "message_recall", "", ""),
            "guild-member-added" => ("notice", "group_increase", "", "approve"),
            "guild-member-removed" => ("notice", "group_decrease", "", "leave"),
            "guild-member-updated"
                if body.get("_type").and_then(Value::as_str) == Some("satori-qq/mute") =>
            {
                ("notice", "group_ban", "", "ban")
            }
            "guild-member-updated" => ("notice", "group_member_update", "", ""),
            "friend-request" => ("request", "", "friend", ""),
            "guild-request" => ("request", "", "group", "invite"),
            "guild-member-request" => ("request", "", "group", "add"),
            "internal" if body.get("_type").and_then(Value::as_str) == Some("satori-qq/poke") => {
                ("notice", "notify", "", "poke")
            }
            _ => ("satori", "", "", ""),
        };
        // 禁言与解禁共用 guild-member-updated，靠 _data.duration 区分；实现端给的是毫秒。
        let ban_duration = body
            .pointer("/_data/duration")
            .and_then(value_id)
            .map(|value| value / 1000);
        let sub_type = match (notice_type, ban_duration) {
            ("group_ban", Some(0)) => "lift_ban",
            _ => sub_type,
        };
        out["post_type"] = json!(post_type);
        out["notice_type"] = json!(notice_type);
        out["request_type"] = json!(request_type);
        out["sub_type"] = json!(sub_type);
        if !group_id.is_empty() {
            out["group_id"] = json!(group_id);
        }
        out["user_id"] = json!(user_id);
        // 申请类事件的 message.id 是审批 flag。
        let message_id = raw_id(body.pointer("/message/id"));
        out["message_id"] = json!(message_id);
        if post_type == "request" {
            out["flag"] = json!(message_id);
            out["comment"] = json!(
                body.pointer("/message/content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
            );
        }
        if let Some(duration) = ban_duration {
            out["duration"] = json!(duration);
        }
        out["operator_id"] = json!(raw_id(body.pointer("/operator/id")));
        // 身份变了（设为或取消管理员）：实现端在成员资源里带着新身份，直接换掉记着的。
        if event_type == "guild-member-updated"
            && let Some(role) = body.get("member").and_then(roles::role_of)
        {
            roles::learn(&self_id, &group_id, &user_id, role);
        }
        if let Some(data) = body.get("_data") {
            out["satori_data"] = data.clone();
        }
    }

    let bytes = serde_json::to_vec(&out)?;
    let mut bytes = bytes;
    Ok(simd_json::to_owned_value(&mut bytes)?)
}

fn optional_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// 原样保留实现端给的 ID：申请类事件的 `message.id` 是审批 flag，不是数字。
fn raw_id(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(value)) => value.clone(),
        Some(value) => value_id(value)
            .map(|value| value.to_string())
            .unwrap_or_default(),
        None => String::new(),
    }
}

fn value_id(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_u64().and_then(|value| i64::try_from(value).ok()))
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
}

/// 一条纯文本的安全上限。微信实现端按 UTF-8 **字节** 算 4000，按字符切会
/// 把中文算成三倍长度，`!排序统计` 这种整段中文因此常在发出时被拒。
/// 留 400 字节给实现端包装与分页标记。
pub const TEXT_BYTES: usize = 3600;

/// 图片没出成时的等价文本；分段限制单条长度，长内容不撞实现端的单条上限。
#[allow(dead_code)]
pub async fn send_text_chunks(
    ctx: &Context,
    writer: LockedWriter,
    group: Option<&str>,
    user: Option<&str>,
    text: &str,
) -> Result<(), BotError> {
    for chunk in readable_chunks(text, TEXT_BYTES) {
        send_msg(
            ctx,
            writer.clone(),
            group,
            user,
            crate::message::Message::new().text(chunk),
        )
        .await?;
    }
    Ok(())
}

/// 长文本分页发送。每页顶上加「（1/3）」这样的页码，读者一眼知道还没完；
/// 底层仍按字节切，绝不把中文拆成半个字符。
pub async fn send_text_pages(
    ctx: &Context,
    writer: LockedWriter,
    group: Option<&str>,
    user: Option<&str>,
    text: &str,
) -> Result<(), BotError> {
    let chunks = readable_chunks(text, TEXT_BYTES.saturating_sub(24));
    let total = chunks.len();
    for (index, chunk) in chunks.into_iter().enumerate() {
        let chunk = if total > 1 {
            format!("（{}/{total}）\n{chunk}", index + 1)
        } else {
            chunk
        };
        send_msg(
            ctx,
            writer.clone(),
            group,
            user,
            crate::message::Message::new().text(chunk),
        )
        .await?;
    }
    Ok(())
}

/// 按 UTF-8 字节预算切段，优先落在换行或空白处。`limit` 是字节数，不是字符数。
pub(crate) fn readable_chunks(text: &str, limit: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + limit.max(1)).min(text.len());
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = text[start..]
                .chars()
                .next()
                .map_or(text.len(), |c| start + c.len_utf8());
        }
        if end < text.len() {
            // 优先落在段落/分组之间的空行，其次换行，最后空白；超长无空白内容才硬分段。
            // 空行只有落在后半段才用，免得为了一个很远的段首把本条切得过短。
            let slice = &text[start..end];
            let floor = slice.len() * 3 / 5;
            let split = slice
                .rfind("\n\n")
                .filter(|at| *at >= floor)
                .map(|at| at + 2)
                .or_else(|| slice.rfind('\n').map(|at| at + 1))
                .or_else(|| {
                    slice
                        .char_indices()
                        .rev()
                        .find(|(_, c)| c.is_whitespace())
                        .map(|(at, c)| at + c.len_utf8())
                });
            if let Some(at) = split {
                end = start + at;
            }
        }
        chunks.push(text[start..end].to_string());
        start = end;
    }
    chunks
}

#[test]
fn readable_chunks_measure_utf8_bytes_and_preserve_unicode() {
    let url = "https://example.com/source?id=123";
    let text = format!("{}\n{}", "汉".repeat(2785), url);
    let chunks = readable_chunks(&text, 2800);
    assert_eq!(chunks.concat(), text);
    assert!(chunks.iter().all(|chunk| chunk.len() <= 2800));
    assert!(chunks.iter().any(|chunk| chunk.contains(url)));
    assert!(readable_chunks("", 2800).is_empty());
}

#[test]
fn readable_chunks_prefer_group_boundaries_over_mid_line_spaces() {
    let text = format!(
        "{}\n\n{}\n\n{}",
        "甲".repeat(600),
        "乙".repeat(600),
        "丙".repeat(600)
    );
    let chunks = readable_chunks(&text, 3000);
    assert_eq!(chunks.concat(), text);
    assert!(chunks.len() > 1);
    assert!(chunks[0].ends_with("\n\n"), "第一页应停在分组空行");
    assert!(chunks.iter().all(|chunk| chunk.len() <= 3000));
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn online_requires_a_live_session_and_login() {
        let writer = Arc::new(SatoriClient::new("http://127.0.0.1:3001".into(), None));
        writer.update_online(&json!({"status": 1}));
        assert!(!writer.online());
        let session = LiveSession(writer.clone());
        writer.events_live.store(true, Ordering::Release);
        assert!(writer.online());
        writer.update_online(&json!({"status": 0}));
        assert!(!writer.online());
        writer.update_online(&json!({"status": 1}));
        assert!(writer.online());
        drop(session);
        assert!(!writer.online());
    }

    fn bot() -> BotStatus {
        BotStatus {
            adapter: "satori-qq".into(),
            platform: "red".into(),
            login_user: LoginUser {
                id: "1".into(),
                ..Default::default()
            }
            .into(),
        }
    }

    fn reply(status: &str, headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    /// 只会按剧本答话的本地服务：每个元素是对下一个请求的一整段原始响应。
    async fn script(replies: Vec<String>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            for reply in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let _ = socket.read(&mut buf).await;
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn unavailable_with_retry_after_waits_and_retries_once() {
        let endpoint = script(vec![
            reply(
                "503 Service Unavailable",
                "Retry-After: 1\r\n",
                r#"{"code":"session_stabilizing","message":"QQ session stabilizing; retry after 1s"}"#,
            ),
            reply("200 OK", "", r#"[{"id":"m1"}]"#),
        ])
        .await;
        let client = SatoriClient::new(endpoint, None);
        let started = std::time::Instant::now();
        let created: Vec<Value> = client
            .post(
                &bot(),
                "message.create",
                json!({"channel_id": "1", "content": "x"}),
            )
            .await
            .unwrap();
        assert_eq!(created[0]["id"], "m1");
        assert!(started.elapsed() >= Duration::from_secs(1));
    }

    #[tokio::test]
    async fn unavailable_without_a_promise_or_beyond_patience_is_reported_as_is() {
        let endpoint = script(vec![
            reply(
                "503 Service Unavailable",
                "",
                r#"{"code":"login_offline","message":"登录离线"}"#,
            ),
            reply(
                "503 Service Unavailable",
                "Retry-After: 120\r\n",
                r#"{"code":"session_stabilizing","message":"later"}"#,
            ),
        ])
        .await;
        let client = SatoriClient::new(endpoint, None);
        for expected in ["login_offline", "session_stabilizing"] {
            let error = client
                .post::<Value>(&bot(), "message.create", json!({}))
                .await
                .unwrap_err();
            let error = error.downcast_ref::<SatoriApiError>().unwrap();
            assert_eq!(error.status, 503);
            assert_eq!(error.code.as_deref(), Some(expected));
        }
    }

    #[test]
    fn undeclared_standard_methods_fail_before_the_wire() {
        let client = SatoriClient::new("http://127.0.0.1:1".into(), None);
        // 没拿到 features 之前什么都不拦。
        assert!(client.check_declared("reaction.create").is_ok());
        client.set_features(&json!({"features": ["message.create", "login.get"]}));
        assert!(client.check_declared("message.create").is_ok());
        assert!(client.check_declared("internal/typing").is_ok());
        let error = client.check_declared("reaction.create").unwrap_err();
        let error = error.downcast_ref::<SatoriApiError>().unwrap();
        assert_eq!(error.code.as_deref(), Some("unsupported_method"));
        // 缺 features 的快照不会把已知的表清空。
        client.set_features(&json!({"status": 1}));
        assert!(client.check_declared("reaction.create").is_err());
    }

    #[test]
    fn declared_upload_limit_narrows_what_callers_ask_for() {
        let client = SatoriClient::new("http://127.0.0.1:1".into(), None);
        assert_eq!(client.fit_upload_cap(80 << 20), 80 << 20);
        client.set_limits(limits_of(&json!({"limits": {"upload_bytes": 67_108_864}})));
        assert_eq!(client.fit_upload_cap(80 << 20), 64 << 20);
        assert_eq!(client.fit_upload_cap(8 << 20), 8 << 20);
        assert_eq!(
            limits_of(&json!({"limits": {"upload_bytes": 0}})),
            Limits::default()
        );
        assert_eq!(limits_of(&json!({})), Limits::default());
    }

    #[test]
    fn account_name_reads_name_or_nick() {
        // satori-qq：`name` 是 QQ 昵称；satori-wx：只有 `nick`。
        assert_eq!(
            account_name(&json!({"name": "甲", "nick": "群名片"})).as_deref(),
            Some("甲")
        );
        assert_eq!(account_name(&json!({"nick": "mi"})).as_deref(), Some("mi"));
        assert_eq!(account_name(&json!({"id": "x"})), None);
    }

    fn entry(kind: Roster, item: Value) -> (String, String, String) {
        let found = roster_entry(kind, &item, "red").expect("有 ID 就该读得出");
        (found.id, found.name, found.alias)
    }

    #[test]
    fn roster_reads_groups_and_both_friend_shapes() {
        let strings = |(id, name, alias): (&str, &str, &str)| {
            (id.to_string(), name.to_string(), alias.to_string())
        };
        // 群：只有名字。
        assert_eq!(
            entry(Roster::Groups, json!({"id": "1", "name": " 白虎 "})),
            strings(("1", "白虎", ""))
        );
        // satori-qq 的好友：`nick` 为空，只有 `name`。
        let qq = json!({"user": {"id": "2", "name": "Aloe"}, "nick": ""});
        assert_eq!(entry(Roster::Friends, qq), strings(("2", "Aloe", "")));
        // satori-wx 的好友：备注与昵称都在，一个作名字、另一个留作别名。
        let wx = json!({"user": {"id": "wxid_a", "name": "陈师傅", "nick": "渡一场风"}, "nick": "渡一场风"});
        assert_eq!(
            entry(Roster::Friends, wx),
            strings(("wxid_a", "陈师傅", "渡一场风"))
        );
        // 只有昵称：昵称就是名字，没有别名；两个相同也不重复。
        let only_nick = json!({"user": {"id": "3", "nick": "mi"}});
        assert_eq!(entry(Roster::Friends, only_nick), strings(("3", "mi", "")));
        let same = json!({"user": {"id": "4", "name": "同名", "nick": "同名"}});
        assert_eq!(entry(Roster::Friends, same), strings(("4", "同名", "")));
        // 标准里的裸 User 也认；没有 ID 的条目直接丢掉。
        assert_eq!(
            entry(Roster::Friends, json!({"id": "5", "name": "乙"})),
            strings(("5", "乙", ""))
        );
        assert!(roster_entry(Roster::Friends, &json!({"user": {"name": "无名"}}), "red").is_none());
        assert!(roster_entry(Roster::Groups, &json!({"id": "", "name": "空"}), "red").is_none());
    }
}
