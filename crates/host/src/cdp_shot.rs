//! 统一截图服务：通过 Chromium DevTools Protocol 量取文档高度，固定布局视口后用显式
//! clip 截取整页。所有请求共享一个离屏 Chromium 页面，普通卡片与网页长图走同一条链路。
#![allow(clippy::too_many_arguments, dead_code)]
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

pub const VERIFY_PAGE_PREFIX: &str = "verification_page:";

pub struct FullPageShot {
    pub png: Vec<u8>,
    pub page_height: u32,
    pub height: u32,
    pub width: u32,
    pub truncated: bool,
    /// 页面里没有文字行盒/媒体外框覆盖的纵向空隙 [[top, bottom], ...]（CSS px）。
    pub gaps: Vec<(f64, f64)>,
    pub landed_url: String,
}

#[derive(Clone, Copy, Default)]
pub struct ViewOptions<'a> {
    pub user_agent: Option<&'a str>,
    pub mobile: bool,
    pub wechat_rehydrate: bool,
    /// Internal HTML cards are self-contained and do not need lazy-load
    /// scrolling or the long settling window used by remote articles.
    pub fast: bool,
    /// 落点包含该路径（如微信验证页）时返回 VERIFY_PAGE_PREFIX 错误，不发布空白图。
    pub verify_path: Option<&'a str>,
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

/// 滚动一遍触发懒加载（不改变视口高度，避免 100vh 布局二次膨胀），等待图片完成解码但设上限。
const SCROLL_LOAD_JS: &str = r#"(async () => {
  try { document.documentElement.style.scrollBehavior = 'auto'; } catch (e) {}
  const step = Math.max(600, Math.floor(window.innerHeight * 0.85));
  const delay = (ms) => new Promise(r => setTimeout(r, ms));
  let height = Math.max(document.body ? document.body.scrollHeight : 0, document.documentElement.scrollHeight || 0);
  for (let y = 0; y < height && y < 60000; y += step) {
    window.scrollTo(0, y);
    await delay(60);
    height = Math.max(height, document.documentElement.scrollHeight || 0);
  }
  window.scrollTo(0, 0);
  await delay(40);
  const pending = Array.from(document.images || []).filter(img => !img.complete);
  if (pending.length > 0) {
    await Promise.race([
      Promise.all(pending.map(img => new Promise(res => { img.onload = res; img.onerror = res; }))),
      delay(1200),
    ]);
  }
  return true;
})()"#;

/// 整页截图前收拢浮动层：固定顶/底栏和悬浮卡片在 captureBeyondViewport 时会钉在首屏，
/// 例如微信文章底部的作者/操作栏会叠在正文第一页中间；这里隐藏 fixed 浮层，
/// 粘性元素还原为普通流（保留内容与占位），只放行铺满视口且承载正文的 fixed 应用壳。
const NORMALIZE_FLOATING_JS: &str = r#"(() => {
  const body = document.body;
  if (!body) return 0;
  const bodyText = (body.textContent || '').trim().length;
  const vw = Math.max(1, window.innerWidth);
  const vh = Math.max(1, window.innerHeight);
  let changed = 0;
  for (const el of document.querySelectorAll('*')) {
    if (el === document.documentElement || el === body) continue;
    const cs = getComputedStyle(el);
    const pos = cs.position;
    if (pos !== 'fixed' && pos !== 'sticky') continue;
    if (cs.display === 'none' || cs.visibility === 'hidden') continue;
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) continue;
    if (pos === 'sticky') {
      el.style.setProperty('position', 'static', 'important');
      changed += 1;
      continue;
    }
    const areaRatio = (r.width * r.height) / (vw * vh);
    const text = (el.textContent || '').trim().length;
    if (areaRatio > 0.7 && bodyText > 0 && text > bodyText * 0.5) continue;
    el.style.setProperty('display', 'none', 'important');
    changed += 1;
  }
  return changed;
})()"#;

/// 微信脚本会把文内视频 iframe 换成转圈占位并移除 iframe；在文档起始处记下 data-cover 封面，
/// 供后续把占位块替换成视频封面。
const WECHAT_PRELOAD_JS: &str = r#"(() => {
  const seen = {};
  const scan = () => {
    for (const frame of document.querySelectorAll('iframe.video_iframe[data-mpvid],iframe[data-mpvid]')) {
      const id = frame.getAttribute('data-mpvid');
      const cover = frame.getAttribute('data-cover');
      if (id && cover) seen[id] = cover;
    }
  };
  window.__acumenVideoCovers = seen;
  scan();
  const observer = new MutationObserver(scan);
  const watch = () => {
    try { if (document.documentElement) observer.observe(document.documentElement, {childList: true, subtree: true}); } catch (e) {}
  };
  watch();
  document.addEventListener('DOMContentLoaded', watch);
  const timer = setInterval(scan, 10);
  setTimeout(() => { clearInterval(timer); observer.disconnect(); }, 15000);
  document.addEventListener('DOMContentLoaded', scan);
})()"#;

/// 微信文章正文图片常只写在 data-src / data-lazy-bgimg 上；补回并等解码（最多 5 秒）。
const WECHAT_REHYDRATE_JS: &str = r#"(() => {
  const blankSrc = (v) => !v || v.startsWith('data:');
  const blankBg = (v) => {
    if (!v) return true;
    const m = v.match(/url\(["']?(.*?)["']?\)/);
    return !m || m[1].startsWith('data:');
  };
  const pending = [];
  for (const img of document.images) {
    const dataSrc = img.getAttribute('data-src');
    if (dataSrc && blankSrc(img.getAttribute('src'))) {
      img.src = dataSrc;
      pending.push(img);
    }
  }
  for (const el of document.querySelectorAll('[data-lazy-bgimg]')) {
    const url = el.getAttribute('data-lazy-bgimg');
    if (url && blankBg(el.style.backgroundImage)) {
      el.style.backgroundImage = 'url("' + url + '")';
      const probe = new Image();
      probe.src = url;
      pending.push(probe);
    }
  }
  // 视频组件被微信脚本换成带转圈的占位块；用 iframe 的 data-cover 封面替换转圈，长图里看到的是视频画面而不是灰块。
  const covers = new Map(Object.entries(window.__acumenVideoCovers || {}));
  for (const frame of document.querySelectorAll('iframe.video_iframe[data-mpvid],iframe[data-mpvid]')) {
    const cover = frame.getAttribute('data-cover');
    if (cover) covers.set(frame.getAttribute('data-mpvid'), cover);
  }
  for (const holder of document.querySelectorAll('.wx_widget_placeholder[data-vid]')) {
    const cover = covers.get(holder.getAttribute('data-vid'));
    if (!cover) continue;
    let url = cover;
    try { url = decodeURIComponent(cover); } catch (e) {}
    holder.style.setProperty('background-image', 'url("' + url + '")', 'important');
    holder.style.setProperty('background-size', 'cover', 'important');
    holder.style.setProperty('background-position', 'center', 'important');
    holder.style.setProperty('background-repeat', 'no-repeat', 'important');
    for (const child of holder.children) child.style.display = 'none';
    if (!holder.querySelector('.acumen-play')) {
      const play = document.createElement('span');
      play.className = 'acumen-play';
      play.textContent = '▶';
      play.style.cssText = 'position:absolute;left:50%;top:50%;transform:translate(-50%,-50%);width:56px;height:56px;border-radius:50%;background:rgba(0,0,0,.45);color:#fff;font-size:22px;line-height:56px;text-align:center;padding-left:4px;box-sizing:border-box;font-family:sans-serif;';
      holder.style.setProperty('position', 'relative', 'important');
      holder.appendChild(play);
    }
    const probe = new Image();
    probe.src = url;
    pending.push(probe);
  }
  if (pending.length === 0) return 0;
  const decoded = Promise.all(pending.map(n => n.decode().catch(() => {})));
  const cap = new Promise(r => setTimeout(r, 5000));
  return Promise.race([decoded, cap]).then(() => pending.length);
})()"#;

struct Cdp {
    ws: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    next_id: u64,
}

impl Cdp {
    async fn connect(url: &str) -> Result<Self, String> {
        let (ws, _) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| format!("cdp websocket connect: {e}"))?;
        Ok(Self { ws, next_id: 1 })
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let text = json!({"id": id, "method": method, "params": params}).to_string();
        self.ws
            .send(tokio_tungstenite::tungstenite::Message::Text(text.into()))
            .await
            .map_err(|e| format!("cdp send: {e}"))?;
        loop {
            let frame = self
                .ws
                .next()
                .await
                .ok_or_else(|| "cdp closed".to_string())?
                .map_err(|e| format!("cdp read: {e}"))?;
            match frame {
                tokio_tungstenite::tungstenite::Message::Text(text) => {
                    let value: Value = serde_json::from_str(text.as_str())
                        .map_err(|e| format!("cdp bad json: {e}"))?;
                    if value.get("id").and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        return Err(format!("cdp {method}: {error}"));
                    }
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                tokio_tungstenite::tungstenite::Message::Ping(payload) => {
                    let _ = self
                        .ws
                        .send(tokio_tungstenite::tungstenite::Message::Pong(payload))
                        .await;
                }
                tokio_tungstenite::tungstenite::Message::Close(_) => {
                    return Err("cdp connection closed".into());
                }
                _ => {}
            }
        }
    }

    async fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let result = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression, "returnByValue": true, "awaitPromise": true
                }),
            )
            .await?;
        if let Some(exception) = result.get("exceptionDetails") {
            return Err(format!("cdp evaluate: {exception}"));
        }
        Ok(result
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }
}

/// A single off-screen Chromium process shared by all screenshot requests.
///
/// Starting Chromium dominates short card captures.  The old path paid that
/// cost for every image and also created a throwaway profile for every call.
/// Keeping one page target alive cuts the steady-state path down to navigation,
/// layout and `Page.captureScreenshot`.  The mutex is intentional because one
/// CDP websocket is owned by one request at a time.  A broken transport is
/// discarded and lazily recreated on the next request.
struct CdpRuntime {
    child: Child,
    cdp: Cdp,
    user_dir: PathBuf,
    default_user_agent: String,
    active_user_agent: String,
    mobile: bool,
}

async fn kill_browser_process(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id().map(|pid| pid as i32)
        && pid > 0
    {
        // Chromium forks renderer/GPU children.  The browser is its own
        // session, so kill the whole group instead of leaving descendants
        // behind after a timeout or host shutdown.
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill().await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
}

impl CdpRuntime {
    async fn start() -> Result<Self, String> {
        let stamp = crate::util::random_hex(8);
        let user_dir = std::env::temp_dir().join(format!("acumen-cdp-runtime-{stamp}"));
        std::fs::create_dir_all(&user_dir).map_err(|e| format!("create cdp runtime dir: {e}"))?;
        let port = free_port()?;
        let bin = crate::util::env_var("ACUMEN_CHROMIUM_BIN")
            .unwrap_or_else(|_| "chromium-browser".into());
        let mut command = Command::new(&bin);
        command
            .args([
                "--headless=new",
                "--disable-gpu",
                "--no-sandbox",
                "--no-zygote",
                "--disable-dev-shm-usage",
                "--disable-background-networking",
                "--disable-background-timer-throttling",
                "--disable-renderer-backgrounding",
                "--disable-extensions",
                "--disable-sync",
                "--disable-translate",
                "--mute-audio",
                "--hide-scrollbars",
                "--remote-allow-origins=*",
            ])
            .arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", user_dir.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(unix)]
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        let child = command
            .spawn()
            .map_err(|e| format!("cannot run {bin}: {e}"))?;

        let mut ws_url = None;
        for _ in 0..120 {
            if let Ok(body) = http_get(port, "/json/list").await
                && let Ok(items) = serde_json::from_str::<Vec<Value>>(&body)
            {
                ws_url = items
                    .iter()
                    .find(|item| item.get("type").and_then(Value::as_str) == Some("page"))
                    .or_else(|| items.first())
                    .and_then(|item| item.get("webSocketDebuggerUrl"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if ws_url.is_some() {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        let ws_url = match ws_url {
            Some(url) => url,
            None => {
                let mut child = child;
                kill_browser_process(&mut child).await;
                let _ = std::fs::remove_dir_all(&user_dir);
                return Err("chromium debug endpoint not ready".into());
            }
        };
        let mut cdp = match Cdp::connect(&ws_url).await {
            Ok(cdp) => cdp,
            Err(error) => {
                let mut child = child;
                kill_browser_process(&mut child).await;
                let _ = std::fs::remove_dir_all(&user_dir);
                return Err(error);
            }
        };
        let default_user_agent = cdp
            .evaluate("navigator.userAgent")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        Ok(Self {
            child,
            cdp,
            user_dir,
            active_user_agent: default_user_agent.clone(),
            default_user_agent,
            mobile: false,
        })
    }

    async fn stop(&mut self) {
        kill_browser_process(&mut self.child).await;
        let _ = std::fs::remove_dir_all(&self.user_dir);
    }
}

fn cdp_runtime() -> &'static Mutex<Option<CdpRuntime>> {
    static RUNTIME: OnceLock<Mutex<Option<CdpRuntime>>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(None))
}

async fn http_get(port: u16, path: &str) -> Result<String, String> {
    let client = crate::http::builder()
        .no_proxy()
        .timeout(Duration::from_millis(900))
        .build()
        .map_err(|e| format!("debug http client: {e}"))?;
    let response = client
        .get(format!("http://127.0.0.1:{port}{path}"))
        .send()
        .await
        .map_err(|e| format!("debug endpoint request: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("debug endpoint status {}", response.status()));
    }
    response
        .text()
        .await
        .map_err(|e| format!("debug endpoint body: {e}"))
}

fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("bind debug port: {e}"))?;
    listener
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| format!("debug port addr: {e}"))
}

/// 页面内容高度（CSS px）：只看正文盒子，避开 documentElement.scrollHeight 至少等于视口的假高。
const HEIGHT_EXPR: &str = "(function(){var b=document.body;if(!b)return 1;var r=b.getBoundingClientRect();var h=Math.max(b.scrollHeight||0,b.offsetHeight||0,r?r.height:0);var s=document.querySelector('.shot');if(s){var sr=s.getBoundingClientRect();h=Math.max(h,sr.bottom+(window.scrollY||0));}return Math.ceil(h)||1;})()";

async fn run_cdp(
    cdp: &mut Cdp,
    target: &str,
    width: u32,
    scale: f64,
    min_height: u32,
    max_height: u32,
    format: &str,
    quality: u8,
    measure_gaps: bool,
    view: &ViewOptions<'_>,
) -> Result<FullPageShot, String> {
    if view.wechat_rehydrate {
        let _ = cdp.call("Page.enable", json!({})).await;
        let _ = cdp
            .call(
                "Page.addScriptToEvaluateOnNewDocument",
                json!({"source": WECHAT_PRELOAD_JS}),
            )
            .await;
    }
    // 布局视口固定为桌面常见 800px 高（微信文章按移动端视口）；不再在截图前把视口拉到整页高，
    // 避免 100vh / 百分比高度元素随视口膨胀而在底部留下大片空白。
    let layout_height = 800u32;
    cdp.call(
        "Emulation.setDeviceMetricsOverride",
        json!({
            "width": width, "height": layout_height, "deviceScaleFactor": scale,
            "mobile": view.mobile, "screenWidth": width, "screenHeight": layout_height,
        }),
    )
    .await?;
    let nav = cdp.call("Page.navigate", json!({"url": target})).await?;
    if let Some(error) = nav
        .get("errorText")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return Err(format!("navigate failed: {error}"));
    }
    // 等文档加载完成，再等布局/脚本稳定。自包含卡片由 document/file URL
    // 提供，首个 readyState 查询足够，远程文章才需要轮询。
    if view.fast {
        let _ = cdp.evaluate("document.readyState").await;
    } else {
        for _ in 0..160 {
            if let Ok(value) = cdp.evaluate("document.readyState").await
                && value.as_str() == Some("complete")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    }
    if view.fast {
        // Two animation frames are enough for self-contained card HTML to
        // settle fonts and layout without paying the article wait budget.
        let _ = cdp
            .evaluate("new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))")
            .await;
    } else {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let landed_url = cdp
        .evaluate("location.href")
        .await
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    if let Some(marker) = view.verify_path
        && !marker.is_empty()
        && landed_url.contains(marker)
    {
        return Err(format!("{VERIFY_PAGE_PREFIX}{landed_url}"));
    }
    if view.wechat_rehydrate {
        let _ = cdp.evaluate(WECHAT_REHYDRATE_JS).await;
    }
    if !view.fast {
        // 滚动触发懒加载，回到顶部后重新量高（懒加载图片补齐可能撑高正文）
        let _ = cdp.evaluate(SCROLL_LOAD_JS).await;
        // 收拢 fixed/sticky 浮层（脚本可能在滚动后才注入底栏，截屏前再收一次）
        let _ = cdp.evaluate(NORMALIZE_FLOATING_JS).await;
    }
    if std::env::var_os("ACUMEN_CDP_DEBUG").is_some() {
        for expr in [
            "JSON.stringify({title:document.title,bodyScroll:document.body.scrollHeight,docScroll:document.documentElement.scrollHeight,bodyRect:document.body.getBoundingClientRect().height,innerWidth:innerWidth,innerHeight:innerHeight})",
            "JSON.stringify(Array.from(document.images).slice(0,20).map(i=>({complete:i.complete,w:i.naturalWidth,h:i.naturalHeight,src:(i.currentSrc||i.src||'').slice(0,60)})))",
            "(()=>{var e=document.querySelector('#js_content');if(!e)return 'no js_content';var cs=getComputedStyle(e);var r=e.getBoundingClientRect();return JSON.stringify({vis:cs.visibility,op:cs.opacity,disp:cs.display,h:r.height,top:r.top,sh:e.scrollHeight,text:(e.innerText||'').length});})()",
        ] {
            eprintln!("cdp debug: {:?}", cdp.evaluate(expr).await);
        }
    }
    let mut page_height = cdp
        .evaluate(HEIGHT_EXPR)
        .await
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(600.0)
        .max(1.0)
        .ceil() as u32;
    if !view.fast {
        tokio::time::sleep(Duration::from_millis(180)).await;
        if let Ok(v) = cdp.evaluate(HEIGHT_EXPR).await
            && let Some(h) = v.as_f64()
        {
            page_height = page_height.max(h.ceil().max(1.0) as u32);
        }
    }
    // 像素预算：限制整页位图内存（默认约 32M 像素，可由环境覆盖）
    let budget = crate::util::env_var("ACUMEN_SCREENSHOT_PIXELS")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| (1_000_000.0..=120_000_000.0).contains(v))
        .unwrap_or(32_000_000.0);
    let pixel_cap = (budget / (f64::from(width) * scale * scale))
        .floor()
        .max(600.0) as u32;
    let capped = page_height
        .min(max_height)
        .min(pixel_cap)
        .max(min_height.min(max_height))
        .max(1);
    let truncated = page_height > capped;
    let gaps = if measure_gaps {
        match cdp.evaluate(PAGE_GAPS_JS).await {
            Ok(value) => value
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .filter_map(|row| Some((row.get(0)?.as_f64()?, row.get(1)?.as_f64()?)))
                        .collect()
                })
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    } else {
        Vec::new()
    };
    // 极少数页面在等待期间追加固定浮层；截屏前再收拢一次。
    if !view.fast {
        let _ = cdp.evaluate(NORMALIZE_FLOATING_JS).await;
    }
    // 不放大视口：以当前布局视口直接按 clip 截取目标高度，页面布局不会重排。
    let mut shot_params = json!({
        "format": if format == "jpeg" { "jpeg" } else { "png" },
        "fromSurface": true,
        "captureBeyondViewport": true,
        "clip": { "x": 0, "y": 0, "width": width, "height": capped, "scale": 1 }
    });
    if format == "jpeg" {
        shot_params["quality"] = json!(quality.clamp(30, 100));
    }
    let shot = cdp.call("Page.captureScreenshot", shot_params).await?;
    let data = shot
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| "captureScreenshot no data".to_string())?;
    let png = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| format!("decode screenshot: {e}"))?;
    Ok(FullPageShot {
        png,
        page_height,
        height: capped,
        width,
        truncated,
        gaps,
        landed_url,
    })
}

pub async fn capture(
    html: Option<&str>,
    url: Option<&str>,
    width: u32,
    scale: f64,
    min_height: u32,
    max_height: u32,
    timeout: Duration,
    cache_dir: &Path,
) -> Result<FullPageShot, String> {
    capture_formatted(
        html,
        url,
        width,
        scale,
        min_height,
        max_height,
        "png",
        90,
        false,
        &ViewOptions::default(),
        timeout,
        cache_dir,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn capture_formatted(
    html: Option<&str>,
    url: Option<&str>,
    width: u32,
    scale: f64,
    min_height: u32,
    max_height: u32,
    format: &str,
    quality: u8,
    measure_gaps: bool,
    view: &ViewOptions<'_>,
    timeout: Duration,
    cache_dir: &Path,
) -> Result<FullPageShot, String> {
    let small = width.clamp(200, 2000);
    let scale = scale.clamp(1.0, 4.0);
    let stamp = crate::util::random_hex(6);
    let mut temp_html: Option<PathBuf> = None;
    let target = if let Some(url) = url {
        url.to_string()
    } else {
        let html = html.unwrap_or("");
        let path = cache_dir.join(format!("cdp-shot-{stamp}.html"));
        std::fs::write(&path, html.as_bytes()).map_err(|e| format!("write temp html: {e}"))?;
        let target = url::Url::from_file_path(&path)
            .map_err(|_| "bad html file url".to_string())?
            .to_string();
        temp_html = Some(path);
        target
    };

    let mut runtime = cdp_runtime().lock().await;
    if runtime.is_none() {
        *runtime = Some(CdpRuntime::start().await?);
    }
    let current = runtime.as_mut().expect("runtime initialized");
    // User-agent and touch overrides survive navigation.  Change them only
    // when the request actually asks for a different profile.
    let wanted_user_agent = view
        .user_agent
        .unwrap_or(&current.default_user_agent)
        .to_string();
    if !wanted_user_agent.is_empty() && current.active_user_agent != wanted_user_agent {
        let _ = current
            .cdp
            .call(
                "Emulation.setUserAgentOverride",
                json!({
                    "userAgent": wanted_user_agent,
                    "acceptLanguage": "zh-CN,zh;q=0.9"
                }),
            )
            .await;
        current.active_user_agent = wanted_user_agent;
    }
    if current.mobile != view.mobile {
        let _ = current
            .cdp
            .call(
                "Emulation.setTouchEmulationEnabled",
                json!({"enabled": view.mobile, "maxTouchPoints": if view.mobile { 1 } else { 0 }}),
            )
            .await;
        current.mobile = view.mobile;
    }
    let result = tokio::time::timeout(
        timeout,
        run_cdp(
            &mut current.cdp,
            &target,
            small,
            scale,
            min_height,
            max_height,
            format,
            quality,
            measure_gaps,
            view,
        ),
    )
    .await;
    if let Some(path) = temp_html {
        let _ = std::fs::remove_file(path);
    }
    let outcome = match result {
        Ok(Ok(shot)) => Ok(shot),
        Ok(Err(error)) => {
            // Keep ordinary page errors cheap.  Recreate only a broken CDP
            // transport, so a blocked/verification URL does not restart the
            // browser for every request.
            if error.starts_with("cdp ")
                || error.contains("connection closed")
                || error.contains("WebSocket")
            {
                if let Some(mut old) = runtime.take() {
                    old.stop().await;
                }
            }
            Err(error)
        }
        Err(_) => {
            if let Some(mut old) = runtime.take() {
                old.stop().await;
            }
            Err("cdp screenshot timed out".into())
        }
    };
    // Cargo runs each async test on a short-lived Tokio runtime. Do not leave
    // the shared websocket actor attached to a runtime that is about to go
    // away, otherwise the next test would inherit a dead transport. The
    // production host keeps the runtime for the whole process.
    drop(runtime);
    #[cfg(test)]
    shutdown().await;
    outcome
}

/// Stop the shared browser during an orderly host shutdown.  A process crash
/// still gets normal OS cleanup through the child process' parent-death path.
pub async fn shutdown() {
    let mut runtime = cdp_runtime().lock().await;
    if let Some(mut runtime) = runtime.take() {
        runtime.stop().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("acumen-cdp-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 手动验短卡片不会按视口留白：cargo test -p acumen-host cdp_shot -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn short_page_height_matches_content_not_viewport() {
        let dir = temp_dir("short");
        let html = "<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}body{width:608px}.shot{padding:20px;background:#eee}.card{padding:20px;height:180px;background:#fff}</style></head><body><div class=.shot><div class=card>x</div></div></body></html>";
        let shot = capture(
            Some(html),
            None,
            608,
            1.0,
            1,
            20_000,
            Duration::from_secs(20),
            &dir,
        )
        .await
        .expect("short page captures");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            shot.height < 400,
            "expected content height, got {} (page {})",
            shot.height,
            shot.page_height
        );
        assert!(
            shot.page_height < 400,
            "measured page height {}",
            shot.page_height
        );
    }

    /// 手动验视口相关布局不会把整页底部撑出空白：
    /// cargo test -p acumen-host cdp_shot -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn viewport_units_do_not_add_bottom_blank() {
        let dir = temp_dir("vh");
        // 100vh 首屏 + 固定高度正文：若截图前把视口拉到整页高，首屏会膨胀出成片空白。
        let html = "<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}.hero{height:100vh;background:#234}.body{height:1200px;background:#eee}</style></head><body><div class=hero></div><div class=body></div></body></html>";
        let shot = capture(
            Some(html),
            None,
            480,
            1.0,
            1,
            10_000,
            Duration::from_secs(20),
            &dir,
        )
        .await
        .expect("vh page captures");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            shot.page_height, 2000,
            "page height should be 800vh + 1200 body"
        );
        assert_eq!(
            shot.height, 2000,
            "captured height must not inflate with viewport reflow"
        );
        let img = image::load_from_memory(&shot.png).unwrap();
        // 底部 100px 应当是正文浅灰背景，而不是空白/首屏深色。
        let rgb = img.to_rgb8();
        let px = rgb.get_pixel(10, rgb.height() - 20);
        assert!(
            px[0] > 200 && px[1] > 200 && px[2] > 200,
            "bottom pixel unexpectedly dark: {px:?}"
        );
    }

    /// 手动验真实微信文章：移动 UA 出正文长图；桌面 UA 命中验证页时返回 verification_page。
    /// ACUMEN_TEST_WECHAT_URL="https://mp.weixin.qq.com/s?..." cargo test -p acumen-host cdp_shot -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn real_wechat_article_mobile_long_capture() {
        let Ok(url) = std::env::var("ACUMEN_TEST_WECHAT_URL") else {
            return;
        };
        let dir = temp_dir("wechat");
        let ua = "Mozilla/5.0 (iPhone; CPU iPhone OS 16_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148 MicroMessenger/8.0.42(0x18002a2f) NetType/WIFI Language/zh_CN";
        let view = ViewOptions {
            user_agent: Some(ua),
            mobile: true,
            wechat_rehydrate: true,
            verify_path: Some("/mp/wappoc_appmsgcaptcha"),
            fast: false,
        };
        let shot = capture_formatted(
            None,
            Some(&url),
            480,
            1.0,
            1,
            30000,
            "png",
            90,
            true,
            &view,
            Duration::from_secs(60),
            &dir,
        )
        .await
        .expect("wechat article captures");
        println!(
            "wechat shot: landed={} page_height={} height={} gaps={}",
            shot.landed_url,
            shot.page_height,
            shot.height,
            shot.gaps.len()
        );
        assert!(
            !shot.landed_url.contains("wappoc_appmsgcaptcha"),
            "landed {}",
            shot.landed_url
        );
        assert!(
            shot.height >= 900,
            "article unexpectedly short: {}",
            shot.height
        );
        if std::env::var_os("ACUMEN_CDP_DEBUG").is_some() {
            let _ = std::fs::write(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".work-wechat.png"),
                &shot.png,
            );
        }
        // 确认底部切片不是整片空白：统计最底部 200 行的非白像素比例。
        let img = image::load_from_memory(&shot.png).expect("decode png");
        let rgb = img.to_rgb8();
        let mut non_white = 0usize;
        let mut total = 0usize;
        for y in rgb.height().saturating_sub(200)..rgb.height() {
            for x in 0..rgb.width() {
                let p = rgb.get_pixel(x, y);
                total += 1;
                if p[0] < 245 || p[1] < 245 || p[2] < 245 {
                    non_white += 1;
                }
            }
        }
        println!(
            "wechat bottom non-white ratio: {:.4}",
            non_white as f64 / total as f64
        );
        // 桌面 UA 应被送到验证页（证明跳过逻辑真的会触发）。
        let desktop = ViewOptions {
            user_agent: None,
            mobile: false,
            wechat_rehydrate: false,
            verify_path: Some("/mp/wappoc_appmsgcaptcha"),
            fast: false,
        };
        let denied = capture_formatted(
            None,
            Some(&url),
            480,
            1.0,
            1,
            30000,
            "png",
            90,
            false,
            &desktop,
            Duration::from_secs(60),
            &dir,
        )
        .await;
        println!(
            "desktop result: {:?}",
            denied
                .as_ref()
                .err()
                .map(|e| e.chars().take(120).collect::<String>())
        );
        assert!(
            denied.is_err() && denied.err().unwrap().starts_with(VERIFY_PAGE_PREFIX),
            "desktop should hit verification page"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 整页截图会隐藏 fixed 底栏（如微信公众号底部作者/操作栏），sticky 导航还原到正文流。
    #[tokio::test]
    #[ignore]
    async fn fixed_bottom_bar_is_removed_from_full_page_capture() {
        let dir = temp_dir("fixed");
        let html = "<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0;background:#fff}.sticky{position:sticky;top:0;height:40px;background:rgb(0,220,0)}.body{height:1400px;background:#eef}.bar{position:fixed;left:0;bottom:0;width:100%;height:80px;background:rgb(255,0,0)}</style></head><body><div class=sticky>导航</div><div class=body>正文</div><div class=bar>作者栏</div></body></html>";
        let shot = capture(
            Some(html),
            None,
            480,
            1.0,
            1,
            20_000,
            Duration::from_secs(20),
            &dir,
        )
        .await
        .expect("page captures");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            shot.height, 1440,
            "sticky stays in flow, fixed bar takes no height"
        );
        let img = image::load_from_memory(&shot.png).unwrap().to_rgb8();
        let mut red = 0usize;
        let mut green = 0usize;
        for y in 0..img.height() {
            for x in 0..img.width() {
                let p = img.get_pixel(x, y);
                if p[0] > 220 && p[1] < 80 && p[2] < 80 {
                    red += 1;
                }
                if p[1] > 180 && p[0] < 80 && p[2] < 80 {
                    green += 1;
                }
            }
        }
        assert_eq!(
            red, 0,
            "fixed bottom bar must be hidden from full-page shot"
        );
        assert!(green > 0, "sticky nav should remain visible in normal flow");
        // 原先 fixed 底栏所在的首屏下半段不能出现红色遮挡。
        let y = 740u32.min(img.height() - 1);
        let px = img.get_pixel(10, y);
        assert!(
            px[0] < 250 && px[2] > 200,
            "unexpected overlay pixel at y={y}: {px:?}"
        );
    }

    /// 内容高度落在小数像素时，整页 clip 向上取整后底部一行必须仍是 body 传播的画布底色，不能露白边。
    /// cargo test -p acumen-host fractional_body_background_fills_rounded_clip -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn fractional_body_background_fills_rounded_clip() {
        let dir = temp_dir("fractional");
        let html = "<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}body{width:400px;background:#d8dadb}.shot{height:333.4px;background:#d8dadb}</style></head><body><div class=shot></div></body></html>";
        let shot = capture(
            Some(html),
            None,
            400,
            2.0,
            1,
            5000,
            Duration::from_secs(20),
            &dir,
        )
        .await
        .expect("fractional page captures");
        let _ = std::fs::remove_dir_all(&dir);
        let img = image::load_from_memory(&shot.png).unwrap().to_rgb8();
        assert!(
            img.height() >= 666,
            "rounded clip should include fractional bottom row, got {}",
            img.height()
        );
        for x in [0u32, img.width() / 2, img.width() - 1] {
            let p = img.get_pixel(x, img.height() - 1);
            assert_eq!(
                (p[0], p[1], p[2]),
                (0xd8, 0xda, 0xdb),
                "bottom edge at x={x} should be canvas background, got {p:?}"
            );
        }
    }

    /// 手动验缩小 min_height 不会强制抬高短页、2x 倍率输出像素正确：
    /// cargo test -p acumen-host cdp_shot -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn scale_and_min_height_respect_content() {
        let dir = temp_dir("scale");
        let html = "<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0}div{height:300px;background:#cde}</style></head><body><div></div></body></html>";
        let shot = capture(
            Some(html),
            None,
            400,
            2.0,
            1,
            10_000,
            Duration::from_secs(20),
            &dir,
        )
        .await
        .expect("scale page captures");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(shot.height, 300, "logical height");
        let img = image::load_from_memory(&shot.png).unwrap();
        assert_eq!((img.width(), img.height()), (800, 600), "2x output pixels");
    }
}
