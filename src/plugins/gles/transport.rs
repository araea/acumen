//! 只处理 WMS 站点选择、Cookie 和 HTTP 传输。每个 origin 使用独立会话。
use anyhow::{Result, anyhow, ensure};
use reqwest::{
    Client, Method, StatusCode, Url,
    cookie::{CookieStore, Jar},
};
use serde::Deserialize;
use std::{
    error::Error,
    fmt,
    io::ErrorKind,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, OnceCell};

const LAN: &str = "http://10.186.54.32";
const PUBLIC: &str = "https://120.26.241.127:8443";

#[derive(Deserialize)]
pub(super) struct Credentials {
    base_url: Option<String>,
    base_urls: Option<Vec<String>>,
    gateway_key: Option<String>,
    pub user: String,
    pub password: String,
}

pub(super) struct Router {
    credentials: Credentials,
    origins: Vec<Url>,
    state: Mutex<State>,
}
struct State {
    preferred: usize,
    allow_lan: Option<bool>,
    sites: Vec<Option<Arc<Site>>>,
    unavailable: Vec<Option<(Instant, &'static str)>>,
}
static ROUTER: OnceCell<Router> = OnceCell::const_new();

pub(super) async fn router() -> Result<&'static Router> {
    ROUTER
        .get_or_try_init(|| async {
            let raw = tokio::fs::read_to_string(super::path("credentials.toml")?)
                .await
                .map_err(|_| anyhow!("未设置本机 GLES 仓库账号"))?;
            let mut credentials: Credentials =
                toml::from_str(&raw).map_err(|_| anyhow!("仓库账号文件格式不正确"))?;
            credentials.gateway_key = std::env::var("WMS_GATEWAY_KEY")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or(credentials.gateway_key.take())
                .filter(|s| !s.trim().is_empty());
            let mut origins = Vec::new();
            let configured = credentials.base_urls.take().unwrap_or_else(|| {
                vec![
                    credentials.base_url.take().unwrap_or_else(|| LAN.into()),
                    PUBLIC.into(),
                ]
            });
            for raw in configured {
                let url = Url::parse(raw.trim()).map_err(|_| anyhow!("WMS 地址格式错误"))?;
                ensure!(
                    matches!(url.scheme(), "http" | "https")
                        && url.has_host()
                        && url.path() == "/"
                        && url.query().is_none()
                        && url.fragment().is_none()
                        && url.username().is_empty()
                        && url.password().is_none(),
                    "WMS 地址只能填写 HTTP(S) 根地址"
                );
                if url.scheme() == "https" && credentials.gateway_key.is_none() {
                    continue;
                }
                if !origins.contains(&url) {
                    origins.push(url);
                }
            }
            ensure!(
                !origins.is_empty(),
                "没有可用的 WMS 地址；使用 HTTPS 公网入口须配置 WMS_GATEWAY_KEY"
            );
            Ok(Router {
                state: Mutex::new(State {
                    preferred: 0,
                    allow_lan: None,
                    sites: vec![None; origins.len()],
                    unavailable: vec![None; origins.len()],
                }),
                credentials,
                origins,
            })
        })
        .await
}

pub(super) async fn outside_enabled() -> bool {
    router()
        .await
        .is_ok_and(|r| r.origins.iter().any(|url| url.scheme() == "https"))
}

#[derive(Debug)]
pub(super) enum Failure {
    Connection(&'static str),
    ReadTimeout,
    GatewayAuth,
    Http(StatusCode),
    Redirect,
    Tls,
    Other,
}
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Connection(reason) => reason,
            Self::ReadTimeout => "WMS 读取超时",
            Self::GatewayAuth => "WMS 公网鉴权失败（HTTP 404 或缺少 wmsk），请核对网关密钥和入口",
            Self::Http(status) => return write!(f, "WMS HTTP {}", status.as_u16()),
            Self::Redirect => "WMS 重定向不安全或次数过多",
            Self::Tls => "WMS HTTPS 校验失败，请检查系统 CA 证书与设备时间",
            Self::Other => "WMS HTTP 请求失败",
        })
    }
}
impl Error for Failure {}
impl Failure {
    fn switch_reason(&self) -> Option<&'static str> {
        match self {
            Self::Connection(reason) => Some(reason),
            Self::ReadTimeout => Some("同一 GET 连续两次读取超时"),
            _ => None,
        }
    }
}

fn transport_error(e: reqwest::Error) -> Failure {
    // 不传播 reqwest 原始错误：其中可能包含 bootstrap URL、请求参数或响应头。
    let mut source = e.source();
    while let Some(err) = source {
        if e.is_connect() && err.to_string().starts_with("dns error") {
            return Failure::Connection("DNS 解析失败");
        }
        if let Some(io) = err.downcast_ref::<std::io::Error>() {
            match io.kind() {
                ErrorKind::ConnectionRefused => return Failure::Connection("连接被拒绝"),
                ErrorKind::NetworkUnreachable
                | ErrorKind::HostUnreachable
                | ErrorKind::NetworkDown => {
                    return Failure::Connection("网络不可达");
                }
                ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::BrokenPipe => {
                    return Failure::Connection("连接断开");
                }
                ErrorKind::InvalidData if e.is_connect() => return Failure::Tls,
                _ => {}
            }
        }
        source = err.source();
    }
    if e.is_timeout() {
        if e.is_connect() {
            Failure::Connection("连接超时")
        } else {
            Failure::ReadTimeout
        }
    } else if e.is_redirect() {
        Failure::Redirect
    } else {
        Failure::Other
    }
}

pub(super) struct Site {
    origin: Url,
    http: Client,
    jar: Arc<Jar>,
    gateway: Mutex<()>,
}
impl Site {
    fn new(origin: &Url) -> Result<Self> {
        let jar = Arc::new(Jar::default());
        let expected = origin.origin();
        let builder = if origin.scheme() == "https" {
            crate::http::system_ca_builder().ok_or(Failure::Tls)?
        } else {
            Client::builder()
        };
        let http = builder
            .no_proxy()
            .referer(false)
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                if attempt.previous().len() >= 8
                    || attempt.url().origin() != expected
                    || !attempt.url().username().is_empty()
                    || attempt.url().password().is_some()
                {
                    attempt.error("WMS redirect blocked")
                } else {
                    attempt.follow()
                }
            }))
            .cookie_provider(jar.clone())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(4))
            .read_timeout(Duration::from_secs(20))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(transport_error)?;
        Ok(Self {
            origin: origin.clone(),
            http,
            jar,
            gateway: Mutex::new(()),
        })
    }

    pub fn url(&self, path: &str) -> Url {
        self.origin.join(path).expect("static WMS path")
    }

    async fn send(
        &self,
        method: Method,
        url: Url,
        ajax: bool,
        form: Option<&[(&str, &str)]>,
    ) -> Result<Vec<u8>, Failure> {
        let mut retried = false;
        loop {
            let mut req = self.http.request(method.clone(), url.clone());
            if ajax {
                req = req.header("X-Requested-With", "XMLHttpRequest");
            }
            if let Some(form) = form {
                req = req.form(form);
            }
            let response = async {
                let r = req.send().await.map_err(transport_error)?;
                if !r.status().is_success() {
                    return Err(Failure::Http(r.status()));
                }
                Ok(r.bytes().await.map_err(transport_error)?.to_vec())
            }
            .await;
            match response {
                Err(Failure::ReadTimeout) if method == Method::GET && !retried => retried = true,
                // A login POST is not replayed on a read timeout (the server may have received it).
                Err(Failure::ReadTimeout) if method != Method::GET => return Err(Failure::Other),
                other => return other,
            }
        }
    }

    async fn bootstrap(&self, key: &str, refresh: bool) -> Result<bool, Failure> {
        let _guard = self.gateway.lock().await;
        let has_cookie = || {
            self.jar.cookies(&self.origin).is_some_and(|cookies| {
                cookies
                    .to_str()
                    .is_ok_and(|s| s.split(';').any(|c| c.trim_start().starts_with("wmsk=")))
            })
        };
        if !refresh && has_cookie() {
            return Ok(false);
        }
        let mut url = self.origin.clone();
        url.query_pairs_mut().append_pair("k", key);
        match self.send(Method::GET, url, false, None).await {
            Ok(_) if has_cookie() => Ok(true),
            Ok(_) | Err(Failure::Http(StatusCode::NOT_FOUND)) => Err(Failure::GatewayAuth),
            Err(e) => Err(e),
        }
    }

    pub async fn request(
        &self,
        url: Url,
        ajax: bool,
        form: Option<&[(&str, &str)]>,
        key: Option<&str>,
    ) -> Result<Vec<u8>, Failure> {
        let key = key.filter(|_| self.origin.scheme() == "https");
        let fresh = if let Some(key) = key {
            self.bootstrap(key, false).await?
        } else {
            false
        };
        let method = if form.is_some() {
            Method::POST
        } else {
            Method::GET
        };
        let result = self.send(method.clone(), url.clone(), ajax, form).await;
        if let (Some(key), Err(Failure::Http(StatusCode::NOT_FOUND))) = (key, &result) {
            if fresh {
                return Err(Failure::GatewayAuth);
            }
            self.bootstrap(key, true).await?;
            return match self.send(method, url, ajax, form).await {
                Err(Failure::Http(StatusCode::NOT_FOUND)) => Err(Failure::GatewayAuth),
                other => other,
            };
        }
        result
    }
}

impl Router {
    async fn site(&self, index: usize) -> Result<Arc<Site>> {
        let mut state = self.state.lock().await;
        if let Some((at, reason)) = state.unavailable[index]
            && at.elapsed() < Duration::from_secs(10)
        {
            return Err(Failure::Connection(reason).into());
        }
        if let Some(site) = &state.sites[index] {
            return Ok(site.clone());
        }
        let site = Arc::new(Site::new(&self.origins[index])?);
        if let Err(e) = super::warehouse::login(
            &site,
            &self.credentials,
            self.credentials.gateway_key.as_deref(),
        )
        .await
        {
            if let Some(reason) = e.downcast_ref::<Failure>().and_then(Failure::switch_reason) {
                // 并发查询共享登录失败结果，避免挨个等同一连接超时。
                state.unavailable[index] = Some((Instant::now(), reason));
            }
            return Err(e);
        }
        state.sites[index] = Some(site.clone());
        Ok(site)
    }

    pub async fn read(
        &self,
        allow_lan: bool,
        path: &str,
        params: &[(&str, &str)],
        page: usize,
    ) -> Result<(usize, Arc<Site>, Vec<u8>)> {
        let preferred = {
            let mut state = self.state.lock().await;
            if state.allow_lan.is_none()
                && let Some(first) = self
                    .origins
                    .iter()
                    .find(|url| allow_lan || url.scheme() == "https")
            {
                crate::info!(target:"Plugin/GLES", "WMS 首选地址：{}", first.origin().ascii_serialization());
            }
            let preferred = state.preferred;
            if state.allow_lan != Some(allow_lan) {
                state.unavailable.fill(None);
                state.allow_lan = Some(allow_lan);
            }
            preferred
        };
        let mut switch = None;
        let mut last = anyhow!("当前网络不允许访问所配置的 WMS 地址");
        for index in
            std::iter::once(preferred).chain((0..self.origins.len()).filter(|&i| i != preferred))
        {
            if !allow_lan && self.origins[index].scheme() == "http" {
                continue;
            }
            let attempt = async {
                let site = self.site(index).await?;
                let mut url = site.url(path);
                url.query_pairs_mut()
                    .extend_pairs(params)
                    .append_pair("page", &page.to_string())
                    .append_pair("rows", "100");
                match site
                    .request(url, true, None, self.credentials.gateway_key.as_deref())
                    .await
                {
                    Ok(body) => Ok((index, site, body)),
                    Err(e) => {
                        if let Some(reason) = e.switch_reason() {
                            self.state.lock().await.unavailable[index] =
                                Some((Instant::now(), reason));
                        }
                        if matches!(
                            e,
                            Failure::Http(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
                        ) {
                            self.invalidate(index, &site).await;
                        }
                        Err(anyhow!(e))
                    }
                }
            }
            .await;
            match attempt {
                Ok(result) => {
                    let mut state = self.state.lock().await;
                    if state.allow_lan == Some(allow_lan) && state.preferred != index {
                        let (from, why) =
                            switch.unwrap_or((state.preferred, "仓库 Wi-Fi 状态变化"));
                        if from != index {
                            crate::info!(target:"Plugin/GLES", "WMS 地址切换：{} -> {}（{}）", self.origins[from].origin().ascii_serialization(), self.origins[index].origin().ascii_serialization(), why);
                        }
                        state.preferred = index;
                    }
                    return Ok(result);
                }
                Err(e) => match e.downcast_ref::<Failure>().and_then(Failure::switch_reason) {
                    Some(reason) => {
                        switch = Some((index, reason));
                        last = e;
                    }
                    None => return Err(e),
                },
            }
        }
        Err(last)
    }

    pub async fn invalidate(&self, index: usize, site: &Arc<Site>) {
        let mut state = self.state.lock().await;
        if state.sites[index]
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(site, current))
        {
            state.sites[index] = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router as Mock,
        http::{HeaderMap, Uri},
        response::IntoResponse,
        routing::get,
    };
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn follows_absolute_redirect_with_cookies_and_fails_over_only_on_transport() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let location = target.join("login").unwrap();
        let app = Mock::new()
            .route(
                "/",
                get(move |uri: Uri| async move {
                    assert_eq!(uri.query(), Some("k=synthetic"));
                    (
                        StatusCode::FOUND,
                        [
                            ("location", location.to_string()),
                            ("set-cookie", "wmsk=test; Path=/".into()),
                        ],
                    )
                }),
            )
            .route(
                "/login",
                get(|uri: Uri, headers: HeaderMap| async move {
                    assert_eq!(uri.query(), None);
                    assert_eq!(headers["cookie"], "wmsk=test");
                    StatusCode::OK
                }),
            )
            .route(
                "/rows",
                get(|uri: Uri, headers: HeaderMap| async move {
                    assert_eq!(uri.query(), Some("page=1&rows=100"));
                    assert_eq!(headers["cookie"], "wmsk=test");
                    if headers.contains_key("x-requested-with") {
                        "[]".into_response()
                    } else {
                        StatusCode::BAD_REQUEST.into_response()
                    }
                }),
            );
        let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let down = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let primary = Url::parse(&format!("http://{}/", down.local_addr().unwrap())).unwrap();
        drop(down);
        let site = Arc::new(Site::new(&target).unwrap());
        assert!(site.bootstrap("synthetic", false).await.unwrap());
        assert!(!site.bootstrap("synthetic", false).await.unwrap());
        let router = Router {
            credentials: toml::from_str("user='test'\npassword='test'").unwrap(),
            origins: vec![primary.clone(), target],
            state: Mutex::new(State {
                preferred: 0,
                allow_lan: None,
                sites: vec![Some(Arc::new(Site::new(&primary).unwrap())), Some(site)],
                unavailable: vec![None; 2],
            }),
        };
        assert_eq!(router.read(true, "rows", &[], 1).await.unwrap().0, 1);
        assert_eq!(router.state.lock().await.preferred, 1);
        assert!(matches!(
            router
                .read(true, "missing", &[], 1)
                .await
                .err()
                .unwrap()
                .downcast_ref(),
            Some(Failure::Http(StatusCode::NOT_FOUND))
        ));
        assert_eq!(router.state.lock().await.preferred, 1);
        task.abort();
    }
}
