//! 原生请求与下载器共用公共地址检查。DNS 解析出的地址就是实际用于连接的地址，
//! 不在放行后让另一个解析器再查一次。

use anyhow::{Result, anyhow, bail};
use base64::Engine as _;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use url::{Host, Url};

#[derive(Clone, Copy)]
pub(super) struct Network(pub bool);

pub(super) fn test_bypass() -> bool {
    std::env::var("ACUMEN_ALLOW_PRIVATE_HTTP").ok().as_deref() == Some("1")
}

fn build(network: Network) -> reqwest::Client {
    crate::tls::builder()
        .no_proxy()
        // 不自动改写 Referer：B 站主站与 CDN 跨域，下载分片经 302 跳到第三方
        // CDN 后必须保留原始的 https://www.bilibili.com，被换成本地镜像地址会被 403。
        .referer(false)
        // 下载大文件可能持续几分钟，真正的总时限由每次取片的预算控制。
        .timeout(Duration::from_mins(30))
        .dns_resolver(Arc::new(network))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 6 || !public_shape(attempt.url()) {
                return attempt.error("视频链接跳转超限或目标地址不受支持");
            }
            attempt.follow()
        }))
        .build()
        .expect("valid video client")
}

impl Network {
    pub fn client(self) -> &'static reqwest::Client {
        static STRICT: LazyLock<reqwest::Client> = LazyLock::new(|| build(Network(false)));
        static FAKE_IP: LazyLock<reqwest::Client> = LazyLock::new(|| build(Network(true)));
        if self.0 { &FAKE_IP } else { &STRICT }
    }
}

pub(super) fn public_shape(url: &Url) -> bool {
    if !crate::links::http_url(url) {
        return false;
    }
    if test_bypass() {
        return true;
    }
    match url.host() {
        Some(Host::Domain(host)) => public_name(host),
        Some(Host::Ipv4(ip)) => public_ip(ip.into()),
        Some(Host::Ipv6(ip)) => public_ip(ip.into()),
        None => false,
    }
}

fn public_name(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host.contains('.')
        && ![".localhost", ".local", ".lan", ".internal", ".home.arpa"]
            .iter()
            .any(|suffix| host.ends_with(suffix))
}

fn v4_is_internal(ip: Ipv4Addr) -> bool {
    let first = ip.octets()[0];
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || first == 0
        || first >= 240
}

fn v6_is_internal(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return v4_is_internal(v4);
    }
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (ip.segments()[0] & 0xfe00) == 0xfc00
        || (ip.segments()[0] & 0xffc0) == 0xfe80
}

fn ip_is_internal(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4_is_internal(v4),
        IpAddr::V6(v6) => v6_is_internal(v6),
    }
}

fn public_ip(ip: IpAddr) -> bool {
    if ip_is_internal(ip) {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [100, 64..=127, ..]
                | [192, 0, 0 | 2, _]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        // 只收全局单播，排除 v4 映射、NAT64、链路本地与转接地址。
        IpAddr::V6(ip) => {
            matches!(ip.segments(), [first, ..] if first & 0xe000 == 0x2000)
                && !matches!(ip.segments(), [0x2002, ..] | [0x2001, 0 | 0xdb8, ..])
        }
    }
}

fn fake_ip(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if matches!(v4.octets(), [198, 18 | 19, ..]))
}

/// 过滤 DNS 返回的地址，只保留可连接的公共地址；允许时额外保留域名解析得到的
/// Fake-IP 池（198.18.0.0/15）。URL 里的字面 Fake-IP/内网地址永远拒绝。
fn classify_addrs(
    host: &str,
    addrs: Vec<SocketAddr>,
    allow_fake: bool,
) -> Result<Vec<SocketAddr>, &'static str> {
    if addrs.is_empty() {
        return Err("DNS 没有返回可用地址（请检查网络或 DNS）");
    }
    let literal_host = host.parse::<IpAddr>().is_ok();
    let allow_fake = allow_fake && !literal_host && public_name(host);
    let mut accepted = Vec::with_capacity(addrs.len());
    let mut saw_fake = false;
    for addr in addrs {
        if public_ip(addr.ip()) || (allow_fake && fake_ip(addr.ip())) {
            accepted.push(addr);
        } else if fake_ip(addr.ip()) {
            saw_fake = true;
        }
    }
    if !accepted.is_empty() {
        return Ok(accepted);
    }
    if saw_fake && !allow_fake {
        if literal_host {
            return Err("字面 Fake-IP 地址不受支持");
        }
        return Err(
            "DNS 返回了 Fake-IP（198.18.0.0/15，常见于本机 VPN/TUN）；请开启「允许 Fake-IP DNS」",
        );
    }
    Err("不是公共地址")
}

async fn public_addrs(host: &str, port: u16, network: Network) -> std::io::Result<Vec<SocketAddr>> {
    let addrs = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        if !public_name(host) {
            return Err(std::io::Error::other("不是公共地址"));
        }
        tokio::net::lookup_host((host, port))
            .await?
            .collect::<Vec<_>>()
    };
    if test_bypass() {
        if addrs.is_empty() {
            return Err(std::io::Error::other("DNS 没有返回可用地址"));
        }
        return Ok(addrs);
    }
    classify_addrs(host, addrs, network.0).map_err(std::io::Error::other)
}

impl Resolve for Network {
    fn resolve(&self, name: Name) -> Resolving {
        let network = *self;
        Box::pin(async move {
            let addrs = public_addrs(name.as_str(), 0, network).await?;
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

pub(super) async fn page(
    network: Network,
    url: &Url,
    ua: &str,
    budget: Duration,
) -> Result<reqwest::Response> {
    if !public_shape(url) {
        bail!("视频页面地址不受支持");
    }
    Ok(network
        .client()
        .get(url.clone())
        .header(reqwest::header::USER_AGENT, ua)
        .timeout(budget)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?
        .error_for_status()
        .map_err(reqwest::Error::without_url)?)
}

/// 只跟随短链重定向，拿最终落地地址；不要求落地页本身返回 2xx。
/// B 站主站页偶尔对匿名请求回 412/403，但跳转后的地址仍然已经给出了作品号。
pub(super) async fn landing_url(
    network: Network,
    url: &Url,
    ua: &str,
    budget: Duration,
) -> Result<Url> {
    if !public_shape(url) {
        bail!("视频页面地址不受支持");
    }
    let response = network
        .client()
        .get(url.clone())
        .header(reqwest::header::USER_AGENT, ua)
        .timeout(budget)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    Ok(response.url().clone())
}

pub(super) async fn html(response: reqwest::Response) -> Result<String> {
    const LIMIT: usize = 6 * 1024 * 1024;
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        if bytes.len() + chunk.len() > LIMIT {
            bail!("视频落地页超过大小上限");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// 每单一个带随机口令的回环 CONNECT 代理，只接 HTTPS 标准端口。yt-dlp 由平台
/// extractor 驱动，但落地页/CDN/重定向仍不可信。工具退出后也一起关掉所有连接。
pub(super) struct Tunnel {
    pub proxy: String,
    task: JoinHandle<()>,
}

impl Tunnel {
    pub async fn start(network: Network) -> Result<Self> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let password = format!("{:032x}", rand_u128());
        let token = base64::engine::general_purpose::STANDARD.encode(format!("video:{password}"));
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    next = listener.accept() => {
                        let Ok((stream, _)) = next else { break; };
                        if connections.len() < 24 {
                            let token = token.clone();
                            connections.spawn(async move { let _ = tunnel(stream, &token, network).await; });
                        }
                    }
                    _ = connections.join_next(), if !connections.is_empty() => {}
                }
            }
        });
        Ok(Self {
            proxy: format!("http://video:{password}@{addr}"),
            task,
        })
    }
}

fn rand_u128() -> u128 {
    use std::io::Read;
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let mut buf = [0u8; 16];
        if f.read_exact(&mut buf).is_ok() {
            return u128::from_le_bytes(buf);
        }
    }
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut x = nanos ^ (pid << 64) ^ 0x9e37_79b9_7f4a_7c15u128;
    x ^= x >> 64;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 47;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 47;
    x
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn tunnel(stream: TcpStream, token: &str, network: Network) -> Result<()> {
    let mut client = BufReader::new(stream);
    let target = timeout(Duration::from_secs(8), connect_target(&mut client, token)).await?;
    // 目标站不在放行名单里：直接拒绝，不去连。
    let remote = match target {
        Err(_) => {
            client
                .write_all(b"HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n")
                .await?;
            return Ok(());
        }
        Ok((host, port)) => {
            timeout(Duration::from_secs(10), async {
                let addrs = public_addrs(&host, port, network).await?;
                TcpStream::connect(addrs.as_slice()).await
            })
            .await
        }
    };
    // 解析或连接失败：回 502，客户端会自己换源或报错。
    let Ok(Ok(mut remote)) = remote else {
        client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nConnection: close\r\n\r\n")
            .await?;
        return Ok(());
    };
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    tokio::io::copy_bidirectional(&mut client, &mut remote).await?;
    Ok(())
}

async fn connect_target(client: &mut BufReader<TcpStream>, token: &str) -> Result<(String, u16)> {
    let mut input = client.take(8192);
    let mut line = String::new();
    input.read_line(&mut line).await?;
    let mut request = line.split_ascii_whitespace();
    if request.next() != Some("CONNECT") {
        bail!("仅支持 HTTPS");
    }
    let target = request.next().ok_or_else(|| anyhow!("CONNECT 没有目标"))?;
    let url = Url::parse(&format!("https://{target}"))?;
    if url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.scheme() != "https"
        || !public_shape(&url)
    {
        bail!("不允许的 CONNECT 目标");
    }
    let port = url.port().unwrap_or(443);
    let host = match url.host() {
        Some(Host::Ipv6(ip)) => ip.to_string(),
        _ => url.host_str().unwrap_or_default().to_owned(),
    };
    let mut authorized = false;
    loop {
        line.clear();
        if input.read_line(&mut line).await? == 0 {
            bail!("CONNECT 请求头不完整");
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("Proxy-Authorization")
        {
            let mut value = value.split_ascii_whitespace();
            authorized = value
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("Basic"))
                && value.next() == Some(token);
        }
    }
    if !authorized {
        bail!("CONNECT 未认证");
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_public_addresses_are_not_allowed() {
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "10.0.0.9",
            "100.100.100.200",
            "::1",
            "::ffff:10.0.0.1",
            "fe80::1",
        ] {
            assert!(!public_ip(ip.parse().unwrap()), "{ip}");
        }
        assert!(public_ip("1.1.1.1".parse().unwrap()));
        assert!(public_ip("2606:4700::1111".parse().unwrap()));
        assert!(public_shape(
            &Url::parse("https://1.1.1.1:4483/video.mp4").unwrap()
        ));
        assert!(!public_shape(
            &Url::parse("http://127.0.0.1:4483/video.mp4").unwrap()
        ));
    }

    #[test]
    fn fake_ip_dns_is_allowed_for_domains_and_never_for_literal_addresses() {
        let fake = vec!["198.18.0.23:443".parse().unwrap()];
        // VPN/TUN 的 Fake-IP 池：默认策略允许域名解析结果通过。
        let allowed = classify_addrs("b23.tv", fake.clone(), true).unwrap();
        assert_eq!(allowed, fake);
        // 关闭选项时给出可操作的诊断，而不是含糊的“不是公共地址”。
        let err = classify_addrs("b23.tv", fake.clone(), false).unwrap_err();
        assert!(
            err.contains("Fake-IP") && err.contains("198.18.0.0/15"),
            "{err}"
        );
        // URL 里字面写 Fake-IP 永远拒绝，哪怕开了开关。
        let err = classify_addrs("198.18.0.23", fake, true).unwrap_err();
        assert!(err.contains("字面 Fake-IP"), "{err}");
        assert!(classify_addrs("127.0.0.1", vec!["127.0.0.1:443".parse().unwrap()], true).is_err());
        assert!(classify_addrs("b23.tv", Vec::new(), true).is_err());
    }

    #[test]
    fn mixed_dns_answers_drop_internal_entries_and_keep_public_ones() {
        let addrs = vec![
            "1.1.1.1:443".parse().unwrap(),
            "10.0.0.9:443".parse().unwrap(),
            "[2606:4700::1111]:443".parse().unwrap(),
        ];
        let kept = classify_addrs("api.bilibili.com", addrs.clone(), false).unwrap();
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|addr| public_ip(addr.ip())));
    }
}
