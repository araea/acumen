//! Benchmark: adapter HTTP capability fetch vs host/SDK cached snapshot lookup.
use acumen_contract::Capability;
use acumen_proto::satori_contract::capability_digest_value;
use serde_json::Value;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let raw: Value = serde_json::from_str(include_str!(
        "../../../contracts/satori-link/v1/fixtures/ready-qq.json"
    ))
    .expect("ready fixture");
    let payload = raw
        .pointer("/payload/capabilities")
        .expect("capabilities")
        .clone();
    let cached: Capability = acumen_adapter::normalize_capability(&payload, None).expect("cap");
    assert_eq!(
        capability_digest_value(&serde_json::to_value(&cached).unwrap()),
        cached.digest.clone().unwrap_or_default()
    );
    let body = serde_json::to_string(&payload).unwrap();

    // A minimal adapter HTTP endpoint serving the capability snapshot.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let body = std::sync::Arc::new(body);
    let body_server = body.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let body = body_server.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = stream.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });

    let client = reqwest::Client::new();
    let url = format!("http://{addr}/v1/internal/capabilities");
    // Warm-up.
    for _ in 0..3 {
        let text = client
            .post(&url)
            .header("Satori-Platform", "red")
            .header("Satori-User-ID", "10001")
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let _: Value = serde_json::from_str(&text).unwrap();
    }
    let http_rounds = 120usize;
    let start = Instant::now();
    for _ in 0..http_rounds {
        let text = client
            .post(&url)
            .header("Satori-Platform", "red")
            .header("Satori-User-ID", "10001")
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let parsed: Value = serde_json::from_str(&text).unwrap();
        let cap = acumen_adapter::normalize_capability(&parsed, None).expect("cap");
        std::hint::black_box(cap);
    }
    let http_parse_ms = start.elapsed().as_secs_f64() * 1000.0 / http_rounds as f64;

    // Cached path used by the host registry and plugin SDK local cache: clone snapshot value
    // and answer a capability question without any adapter roundtrip, parsing or hashing.
    let hot_rounds = 200_000usize;
    let start = Instant::now();
    for _ in 0..hot_rounds {
        let cap = cached.clone();
        std::hint::black_box(cap.supports_method("message.create"));
    }
    let cached_lookup_ms = start.elapsed().as_secs_f64() * 1000.0 / hot_rounds as f64;
    let speedup = http_parse_ms / cached_lookup_ms.max(1e-9);
    println!(
        "{{\n  \"name\": \"capability_snapshot_http_fetch_vs_cached_lookup\",\n  \"http_fetch_parse_digest_ms\": {:.6},\n  \"cached_lookup_ms\": {:.6},\n  \"speedup_x\": {:.1},\n  \"http_rounds\": {},\n  \"hot_rounds\": {}\n}}",
        http_parse_ms, cached_lookup_ms, speedup, http_rounds, hot_rounds
    );
}
