//! 统一 HTTP 客户端：Termux 纯 CLI 进程在 Android 上必须从系统 CA 装载根证书，
//! 否则 reqwest 的 rustls-platform-verifier 会因缺少 JVM 初始化而 panic。
use reqwest::{Certificate, ClientBuilder};
use std::time::Duration;

const CA_BUNDLES: &[&str] = &[
    "/data/data/com.termux/files/usr/etc/tls/cert.pem",
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/ssl/cert.pem",
    "/etc/pki/tls/certs/ca-bundle.crt",
];

#[cfg(target_os = "android")]
const CA_DIRS: &[&str] = &[
    "/apex/com.android.conscrypt/cacerts",
    "/system/etc/security/cacerts",
];

#[cfg(target_os = "android")]
fn ca_bundle() -> Option<Vec<u8>> {
    let single = std::env::var("SSL_CERT_FILE")
        .ok()
        .into_iter()
        .chain(CA_BUNDLES.iter().map(|p| (*p).to_string()))
        .find_map(|p| std::fs::read(&p).ok().filter(|b| !b.is_empty()));
    if single.is_some() {
        return single;
    }
    let mut joined = Vec::new();
    for dir in CA_DIRS {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let before = joined.len();
        for entry in entries.flatten() {
            if let Ok(bytes) = std::fs::read(entry.path()) {
                if !bytes.is_empty() {
                    joined.extend_from_slice(&bytes);
                    if !bytes.ends_with(b"\n") {
                        joined.push(b'\n');
                    }
                }
            }
        }
        if joined.len() > before {
            break;
        }
    }
    (!joined.is_empty()).then_some(joined)
}

pub fn builder() -> ClientBuilder {
    let builder = reqwest::Client::builder();
    #[cfg(target_os = "android")]
    {
        if let Some(bytes) = ca_bundle() {
            if let Ok(certs) = Certificate::from_pem_bundle(&bytes) {
                if !certs.is_empty() {
                    return builder
                        .tls_certs_only(certs)
                        .connect_timeout(Duration::from_secs(15));
                }
            }
        }
        eprintln!("acumen: warning: no system CA bundle found; HTTPS may fail");
    }
    builder.connect_timeout(Duration::from_secs(15))
}
