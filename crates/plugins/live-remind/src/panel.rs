use crate::config::Config;
use crate::probe;
use crate::state;
use crate::tick;
use acumen_proto::ProtoError;
use acumen_sdk::PluginContext;
use serde_json::{Map, Value, json};

pub async fn view(ctx: &PluginContext, panel: &str, _params: Value) -> Result<Value, ProtoError> {
    let cfg = Config::from_value(&ctx.config());
    let st = state::load_state(ctx).await;
    let states: Map<String, Value> = st
        .rooms
        .iter()
        .map(|(rid, room)| {
            (
                rid.clone(),
                json!({
                    "live": room.confirmed,
                    "pending": room.pending,
                    "at": room.at,
                    "nickname": room.nickname,
                    "title": room.title
                }),
            )
        })
        .collect();
    let defaults = Config::default();
    let summary = format!(
        "轮询 {} 秒，目标 {} 个群，{} 个直播间；上次轮询 {}；待送通知 {}；手机通知{}",
        cfg.poll_seconds.max(state::MIN_POLL_SECONDS),
        cfg.targets.len(),
        st.rooms.len(),
        if st.last_poll == 0 {
            "从未".to_string()
        } else {
            st.last_poll.to_string()
        },
        st.notices.len(),
        if cfg.phone_notifications {
            "开启"
        } else {
            "关闭"
        }
    );
    Ok(json!({
        "panel": panel,
        "enabled": cfg.enabled,
        "poll_seconds": cfg.poll_seconds,
        "min_poll_seconds": state::MIN_POLL_SECONDS,
        "tick_seconds": state::TICK_SECONDS,
        "phone_notifications": cfg.phone_notifications,
        "targets": cfg.targets,
        "start_text": cfg.start_text,
        "end_text": cfg.end_text,
        "api_base": cfg.api_base,
        "defaults": {
            "enabled": defaults.enabled, "poll_seconds": defaults.poll_seconds,
            "phone_notifications": defaults.phone_notifications,
            "start_text": defaults.start_text, "end_text": defaults.end_text
        },
        "states": states,
        "pending_notices": st.notices.len(),
        "last_poll": st.last_poll,
        "now": state::now_secs(),
        "summary": summary
    }))
}

pub async fn action(
    ctx: &PluginContext,
    _panel: &str,
    action: &str,
    params: Value,
) -> Result<Value, ProtoError> {
    let cfg = Config::from_value(&ctx.config());
    match action {
        "poll_now" => {
            let result = tick::run_tick(ctx, &cfg, true).await;
            Ok(json!({"ok": true, "result": result, "message": format!("已轮询：{}", result)}))
        }
        "probe" => {
            let rid = params
                .get("rid")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if rid.is_empty() {
                return Err(ProtoError::new("bad_params", "rid required"));
            }
            match probe::probe_room(ctx, &cfg, rid).await {
                Ok(info) => Ok(
                    json!({"ok": true, "rid": rid, "live": info.live, "nickname": info.nickname, "title": info.title}),
                ),
                Err(error) => Err(ProtoError::new("probe_failed", error)),
            }
        }
        "save_settings" => save_settings(ctx, params).await,
        "test_send" => test_send(ctx, &cfg, params).await,
        "test_phone" => {
            ctx.notify(
                "acumen-live-preview",
                "知微 · 开播提醒",
                "通知测试：不需要打开抖音。",
            )
            .await
            .map_err(|e| ProtoError::new("notify_failed", e.to_string()))?;
            Ok(json!({"ok": true, "message": "已发送测试通知"}))
        }
        other => Err(ProtoError::new(
            "unsupported",
            format!("unknown panel action {other}"),
        )),
    }
}

async fn save_settings(ctx: &PluginContext, params: Value) -> Result<Value, ProtoError> {
    let incoming = params.get("settings").cloned().unwrap_or(params);
    let obj = incoming
        .as_object()
        .ok_or_else(|| ProtoError::new("bad_params", "settings object required"))?;
    let mut patch = Map::new();
    for key in [
        "enabled",
        "poll_seconds",
        "phone_notifications",
        "targets",
        "start_text",
        "end_text",
        "api_base",
    ] {
        if let Some(value) = obj.get(key) {
            patch.insert(key.to_string(), value.clone());
        }
    }
    let res = ctx
        .call_timeout(
            "self_config_update",
            json!({"config": Value::Object(patch)}),
            30_000,
        )
        .await?;
    let cfg = match res.get("config") {
        Some(v) => Config::from_value(v),
        None => Config::from_value(&ctx.config()),
    };
    state::ensure_schedule(ctx, &cfg).await;
    Ok(
        json!({"ok": true, "settings": res.get("config").cloned().unwrap_or(Value::Null), "message": "设置已写入配置并立即生效"}),
    )
}

async fn test_send(ctx: &PluginContext, cfg: &Config, params: Value) -> Result<Value, ProtoError> {
    let group = params
        .get("group")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            cfg.targets.iter().find_map(|t| {
                let g = t.group.trim();
                if g.is_empty() {
                    None
                } else {
                    Some(g.to_string())
                }
            })
        })
        .ok_or_else(|| ProtoError::new("bad_params", "no target group configured"))?;
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| cfg.rendered(&cfg.start_text, "测试主播", "0"));
    let op_id = format!("live-test:{}", state::now_millis());
    let hint = cfg.platform_hint();
    let target =
        crate::config::live_target(&group, &hint).map_err(|e| ProtoError::new("bad_params", e))?;
    ctx.send_to_explicit(&target, &text, None, &op_id)
        .await
        .map_err(|e| ProtoError::new("send_failed", e.to_string()))?;
    Ok(json!({"ok": true, "group": group, "text": text, "message": format!("已试发到 {group}")}))
}
