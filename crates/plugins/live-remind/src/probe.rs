use crate::config::Config;
use acumen_sdk::PluginContext;
use serde_json::{Value, json};

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct RoomInfo {
    pub live: bool,
    pub nickname: Option<String>,
    pub title: Option<String>,
}

fn header_text(value: &Value, key: &str) -> String {
    value
        .get("headers")
        .and_then(|h| h.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn find_ttwid(set_cookie: &str) -> Option<String> {
    for header in set_cookie.split('\n') {
        for cookie in header.split(';') {
            let cookie = cookie.trim();
            if let Some(rest) = cookie.strip_prefix("ttwid=") {
                if !rest.is_empty() {
                    return Some(rest.to_string());
                }
            }
        }
    }
    None
}

async fn current_ttwid(
    ctx: &PluginContext,
    cfg: &Config,
    force_refresh: bool,
) -> Result<String, String> {
    if !force_refresh {
        if let Ok(Some(Value::String(cached))) = ctx.kv_get("ttwid").await {
            if !cached.is_empty() {
                return Ok(cached);
            }
        }
    }
    let url = format!("{}/", cfg.api_base);
    let headers = json!({"User-Agent": UA, "Accept-Language": "zh-CN,zh;q=0.9"});
    let resp = ctx
        .http_request_with_timeout("GET", &url, headers, None, 256 * 1024, 15_000)
        .await
        .map_err(|e| format!("ttwid request failed: {e}"))?;
    let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
    if status != 200 {
        return Err(format!("ttwid HTTP {status}"));
    }
    let cookie = header_text(&resp, "set-cookie");
    let Some(ttwid) = find_ttwid(&cookie) else {
        return Err("抖音首页未返回 ttwid".into());
    };
    let _ = ctx.kv_set("ttwid", json!(ttwid)).await;
    Ok(ttwid)
}

pub async fn probe_room(ctx: &PluginContext, cfg: &Config, rid: &str) -> Result<RoomInfo, String> {
    let mut refresh = false;
    let mut last_error = String::from("未知错误");
    for attempt in 0..2 {
        let ttwid = match current_ttwid(ctx, cfg, refresh).await {
            Ok(v) => v,
            Err(e) => {
                last_error = e;
                refresh = true;
                continue;
            }
        };
        let url = format!(
            "{}/webcast/room/web/enter/?aid=6383&app_name=douyin_web&live_id=1&device_platform=web&language=zh-CN&browser_language=zh-CN&browser_platform=Win32&browser_name=Chrome&browser_version=120.0.0.0&enter_from=web_page&web_rid={}",
            cfg.api_base, rid
        );
        let headers = json!({"User-Agent": UA, "Referer": format!("{}/", cfg.api_base), "Cookie": format!("ttwid={ttwid}")});
        let resp = match ctx
            .http_request_with_timeout("GET", &url, headers, None, 512 * 1024, 15_000)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                last_error = format!("room request failed: {e}");
                refresh = true;
                continue;
            }
        };
        let status = resp.get("status").and_then(Value::as_u64).unwrap_or(0);
        let body = resp.get("body").and_then(Value::as_str).unwrap_or("");
        if status != 200 || body.trim().is_empty() {
            last_error = format!("room HTTP {status}");
            refresh = true;
            let _ = ctx.kv_del("ttwid").await;
            continue;
        }
        let json: Value = match serde_json::from_str(body) {
            Ok(v) => v,
            Err(e) => {
                last_error = format!("bad json: {e}");
                refresh = true;
                let _ = ctx.kv_del("ttwid").await;
                continue;
            }
        };
        if json.get("status_code").and_then(Value::as_i64) != Some(0) {
            last_error = format!(
                "status_code {}",
                json.get("status_code")
                    .and_then(Value::as_i64)
                    .unwrap_or(-1)
            );
            refresh = true;
            let _ = ctx.kv_del("ttwid").await;
            continue;
        }
        let Some(room) = json.pointer("/data/data/0") else {
            last_error = format!("直播间 {rid} 没有返回房间数据");
            break;
        };
        let live = match room.get("status").and_then(Value::as_i64) {
            Some(2) => true,
            Some(4) => false,
            other => {
                last_error = format!("未知直播状态 {other:?}");
                break;
            }
        };
        let nickname = json
            .pointer("/data/user/nickname")
            .and_then(Value::as_str)
            .map(str::to_string);
        let title = room
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_string);
        let _ = attempt;
        return Ok(RoomInfo {
            live,
            nickname,
            title,
        });
    }
    Err(last_error)
}
