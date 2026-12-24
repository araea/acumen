//! 整页截图：通过 Chromium DevTools Protocol 量取文档高度、拉大视口并一次截取整页。
//! 供 webshot 的整页截图/切片/压缩链路使用；普通卡片与短图仍走原有 CLI 截图路径。
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::net::TcpStream;

pub struct FullPageShot {
    pub png: Vec<u8>,
    pub page_height: u32,
    pub height: u32,
    pub width: u32,
    pub truncated: bool,
    /// 页面里没有文字行盒/媒体外框覆盖的纵向空隙 [[top, bottom], ...]（CSS px）。
    pub gaps: Vec<(f64, f64)>,
}

const PAGE_GAPS_JS: &str = r#"(() => {
  const rects = [];
  const floating = (el) => {
    const cs = getComputedStyle(el);
    return cs.display === 'none' || cs.visibility === 'hidden'
      || cs.position === 'fixed' || cs.position === 'sticky';
  };
  const push = (r) => {
    if (r.width > 0 && r.height > 0) rects.push([r.top + window.scrollY, r.bottom + window.scrollY]);
  };
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  for (let n = walker.nextNode(); n && rects.length < 60000; n = walker.nextNode()) {
    if (!n.nodeValue || !n.nodeValue.trim()) continue;
    if (n.parentElement && floating(n.parentElement)) continue;
    range.selectNodeContents(n);
    for (const r of range.getClientRects()) push(r);
  }
  const boxes = 'img,video,canvas,svg,iframe,picture,input,textarea,select,button,hr';
  for (const el of document.querySelectorAll(boxes)) {
    if (!floating(el)) push(el.getBoundingClientRect());
  }
  rects.sort((a, b) => a[0] - b[0]);
  const gaps = [];
  let end = 0;
  for (const [top, bottom] of rects) {
    if (top > end + 1) gaps.push([end, top]);
    if (bottom > end) end = bottom;
  }
  return gaps.slice(0, 20000);
})()"#;

struct Cdp {
    ws: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    async fn connect(url: &str) -> Result<Self, String> {
        let (ws, _) = tokio_tungstenite::connect_async(url).await.map_err(|e| format!("cdp websocket connect: {e}"))?;
        Ok(Self { ws, next_id: 1 })
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let text = json!({"id": id, "method": method, "params": params}).to_string();
        self.ws.send(tokio_tungstenite::tungstenite::Message::Text(text.into())).await.map_err(|e| format!("cdp send: {e}"))?;
        loop {
            let frame = self.ws.next().await.ok_or_else(|| "cdp closed".to_string())?.map_err(|e| format!("cdp read: {e}"))?;
            match frame {
                tokio_tungstenite::tungstenite::Message::Text(text) => {
                    let value: Value = serde_json::from_str(text.as_str()).map_err(|e| format!("cdp bad json: {e}"))?;
                    if value.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        return Err(format!("cdp {method}: {error}"));
                    }
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                tokio_tungstenite::tungstenite::Message::Ping(payload) => {
                    let _ = self.ws.send(tokio_tungstenite::tungstenite::Message::Pong(payload)).await;
                }
                tokio_tungstenite::tungstenite::Message::Close(_) => return Err("cdp connection closed".into()),
                _ => {}
            }
        }
    }

    async fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let result = self.call("Runtime.evaluate", json!({
            "expression": expression, "returnByValue": true, "awaitPromise": true
        })).await?;
        if let Some(exception) = result.get("exceptionDetails") {
            return Err(format!("cdp evaluate: {exception}"));
        }
        Ok(result.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }
}

async fn http_get(port: u16, path: &str) -> Result<String, String> {
    let client = crate::http::builder().no_proxy().timeout(Duration::from_millis(900)).build()
        .map_err(|e| format!("debug http client: {e}"))?;
    let response = client.get(format!("http://127.0.0.1:{port}{path}")).send().await
        .map_err(|e| format!("debug endpoint request: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("debug endpoint status {}", response.status()));
    }
    response.text().await.map_err(|e| format!("debug endpoint body: {e}"))
}

fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("bind debug port: {e}"))?;
    listener.local_addr().map(|a| a.port()).map_err(|e| format!("debug port addr: {e}"))
}

async fn run_cdp(port: u16, target: &str, width: u32, scale: f64, min_height: u32, max_height: u32, format: &str, quality: u8, measure_gaps: bool) -> Result<FullPageShot, String> {
    // 等调试端口就绪并取页面 websocket 地址
    let mut ws_url: Option<String> = None;
    for _ in 0..120 {
        if let Ok(body) = http_get(port, "/json/list").await {
            if let Ok(items) = serde_json::from_str::<Vec<Value>>(&body) {
                let found = items.iter().find(|item| item.get("type").and_then(Value::as_str) == Some("page"))
                    .or_else(|| items.first())
                    .and_then(|item| item.get("webSocketDebuggerUrl").and_then(Value::as_str).map(str::to_string));
                if let Some(url) = found {
                    ws_url = Some(url);
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    let ws_url = ws_url.ok_or_else(|| "chromium debug endpoint not ready".to_string())?;
    let mut cdp = Cdp::connect(&ws_url).await?;
    cdp.call("Emulation.setDeviceMetricsOverride", json!({
        "width": width, "height": min_height.max(600), "deviceScaleFactor": scale, "mobile": false
    })).await?;
    let nav = cdp.call("Page.navigate", json!({"url": target})).await?;
    if let Some(error) = nav.get("errorText").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return Err(format!("navigate failed: {error}"));
    }
    // 等文档加载完成，再等布局/懒加载内容稳定
    for _ in 0..160 {
        if let Ok(value) = cdp.evaluate("document.readyState").await {
            if value.as_str() == Some("complete") {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    // 整页高度按正文内容量，不计入浏览器视口留白；否则短卡片会被
    // 初始视口 600px 撑高，图片底部出现一大排空白。
    let height_expr = "(function(){var b=document.body;if(!b)return 600;var r=b.getBoundingClientRect();var h=Math.max(b.scrollHeight||0,b.offsetHeight||0,r?r.height:0);var s=document.querySelector('.shot');if(s){var sr=s.getBoundingClientRect();h=Math.max(h,sr.bottom+(window.scrollY||0));}return Math.ceil(h)||1;})()";
    let mut page_height = cdp.evaluate(height_expr).await.ok().and_then(|v| v.as_f64()).unwrap_or(600.0).max(1.0).ceil() as u32;
    // 懒加载图片可能撑高页面：再量一次取较大值
    tokio::time::sleep(Duration::from_millis(200)).await;
    if let Ok(v) = cdp.evaluate(height_expr).await {
        if let Some(h) = v.as_f64() {
            page_height = page_height.max(h.ceil().max(1.0) as u32);
        }
    }
    // 像素预算：限制整页位图内存（默认约 32M 像素，可由环境覆盖）
    let budget = std::env::var("ACUMEN2_SCREENSHOT_PIXELS").ok().and_then(|v| v.parse::<f64>().ok()).filter(|v| (1_000_000.0..=120_000_000.0).contains(v)).unwrap_or(32_000_000.0);
    let pixel_cap = (budget / (f64::from(width) * scale * scale)).floor().max(600.0) as u32;
    let capped = page_height.min(max_height).min(pixel_cap).max(min_height.min(max_height)).max(1);
    let truncated = page_height > capped;
    cdp.call("Emulation.setDeviceMetricsOverride", json!({
        "width": width, "height": capped, "deviceScaleFactor": scale, "mobile": false
    })).await?;
    tokio::time::sleep(Duration::from_millis(350)).await;
    let gaps = if measure_gaps {
        match cdp.evaluate(PAGE_GAPS_JS).await {
            Ok(value) => value.as_array().map(|rows| rows.iter().filter_map(|row| {
                Some((row.get(0)?.as_f64()?, row.get(1)?.as_f64()?))
            }).collect()).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    } else { Vec::new() };
    let shot_params = if format == "jpeg" {
        json!({"format": "jpeg", "quality": quality.clamp(30, 100), "fromSurface": true, "captureBeyondViewport": true})
    } else {
        json!({"format": "png", "fromSurface": true, "captureBeyondViewport": true})
    };
    let shot = cdp.call("Page.captureScreenshot", shot_params).await?;
    let data = shot.get("data").and_then(Value::as_str).ok_or_else(|| "captureScreenshot no data".to_string())?;
    let png = base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| format!("decode screenshot: {e}"))?;
    Ok(FullPageShot { png, page_height, height: capped, width, truncated, gaps })
}

pub async fn capture(
    html: Option<&str>, url: Option<&str>, width: u32, scale: f64,
    min_height: u32, max_height: u32, timeout: Duration, cache_dir: &Path,
) -> Result<FullPageShot, String> {
    capture_formatted(html, url, width, scale, min_height, max_height, "png", 90, false, timeout, cache_dir).await
}

pub async fn capture_formatted(
    html: Option<&str>, url: Option<&str>, width: u32, scale: f64,
    min_height: u32, max_height: u32, format: &str, quality: u8, measure_gaps: bool, timeout: Duration, cache_dir: &Path,
) -> Result<FullPageShot, String> {
    let small = width.clamp(200, 2000);
    let scale = scale.clamp(1.0, 4.0);
    let stamp = crate::util::random_hex(6);
    let user_dir = cache_dir.join(format!("cdp-{stamp}"));
    std::fs::create_dir_all(&user_dir).map_err(|e| format!("create cdp dir: {e}"))?;
    let mut temp_html: Option<PathBuf> = None;
    let target = if let Some(url) = url {
        url.to_string()
    } else {
        let html = html.unwrap_or("");
        let path = cache_dir.join(format!("cdp-shot-{stamp}.html"));
        std::fs::write(&path, html.as_bytes()).map_err(|e| format!("write temp html: {e}"))?;
        let target = url::Url::from_file_path(&path).map_err(|_| "bad html file url".to_string())?.to_string();
        temp_html = Some(path);
        target
    };
    let port = free_port()?;
    let bin = std::env::var("ACUMEN2_CHROMIUM_BIN").unwrap_or_else(|_| "chromium-browser".into());
    let mut command = tokio::process::Command::new(&bin);
    command
        .args(["--headless", "--disable-gpu", "--no-sandbox", "--hide-scrollbars", "--disable-dev-shm-usage", "--mute-audio", "--remote-allow-origins=*"])
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", user_dir.display()))
        .arg("about:blank")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .kill_on_drop(false);
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| { libc::setsid(); Ok(()) });
    }
    let mut child = command.spawn().map_err(|e| format!("cannot run {bin}: {e}"))?;
    let pid = child.id().unwrap_or(0) as i32;
    let result = tokio::time::timeout(timeout, run_cdp(port, &target, small, scale, min_height, max_height, format, quality, measure_gaps)).await;
    #[cfg(unix)]
    if pid > 0 {
        unsafe { libc::kill(-pid, libc::SIGKILL); }
    }
    #[cfg(not(unix))]
    let _ = child.kill();
    #[cfg(not(unix))]
    let _ = pid;
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    let _ = std::fs::remove_dir_all(&user_dir);
    if let Some(path) = temp_html { let _ = std::fs::remove_file(path); }
    match result {
        Ok(Ok(shot)) => Ok(shot),
        Ok(Err(error)) => Err(error),
        Err(_) => Err("cdp screenshot timed out".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 手动验短卡片不会按 600px 视口留下底部空白：
    /// cargo test -p acumen-host short_page_height -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn short_page_height_matches_content_not_viewport() {
        let dir = std::env::temp_dir().join(format!("acumen-cdp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = "<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}body{width:608px}.shot{padding:20px;background:#eee}.card{padding:20px;height:180px;background:#fff}</style></head><body><div class=.shot><div class=card>x</div></div></body></html>";
        let shot = capture(Some(html), None, 608, 1.0, 1, 20_000, Duration::from_secs(20), &dir)
            .await
            .expect("short page captures");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(shot.height < 400, "expected content height, got {} (page {})", shot.height, shot.page_height);
        assert!(shot.page_height < 400, "measured page height {}", shot.page_height);
    }
}
