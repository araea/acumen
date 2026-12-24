use acumen_proto::{Manifest, ProtoError};
use acumen_sdk::{EventAction, EventEnvelope, EventResult, Plugin, PluginContext, Target};
use serde_json::{json, Map, Value};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn nanos() -> usize {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0)
}

fn cfg_str(cfg: &Value, key: &str, default: &str) -> String {
    cfg.get(key)
        .and_then(Value::as_str)
        .unwrap_or(default)
        .to_string()
}

fn cfg_bool(cfg: &Value, key: &str, default: bool) -> bool {
    cfg.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn cfg_u64(cfg: &Value, key: &str, default: u64) -> u64 {
    cfg.get(key)
        .and_then(Value::as_u64)
        .or_else(|| {
            cfg.get(key)
                .and_then(Value::as_i64)
                .filter(|n| *n >= 0)
                .map(|n| n as u64)
        })
        .unwrap_or(default)
}

fn value_id(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn payload_str(payload: &Value, pointers: &[&str]) -> String {
    for pointer in pointers {
        if let Some(s) = payload.pointer(pointer).and_then(Value::as_str) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn render(template: &str, user_id: &str, name: &str, group_id: &str) -> String {
    let display = if name.trim().is_empty() { user_id } else { name };
    let at = if user_id.is_empty() {
        String::new()
    } else {
        format!("@{user_id}")
    };
    template
        .replace("{user_id}", user_id)
        .replace("{user}", user_id)
        .replace("{name}", display)
        .replace("{group_id}", group_id)
        .replace("{group}", group_id)
        .replace("{at}", &at)
}

fn group_override<'a>(cfg: &'a Value, group_id: &str) -> Option<&'a Map<String, Value>> {
    if group_id.is_empty() {
        return None;
    }
    cfg.get("groups")
        .and_then(Value::as_object)
        .and_then(|m| m.get(group_id))
        .and_then(Value::as_object)
}

/// 选取欢迎语模板：群自定义 text > phrases 候选随机一条 > 默认 welcome_text。
fn pick_welcome_template(cfg: &Value, group_id: &str) -> String {
    if let Some(rule) = group_override(cfg, group_id) {
        if let Some(text) = rule.get("text").and_then(Value::as_str) {
            return text.to_string();
        }
    }
    let phrases: Vec<&str> = cfg
        .get("phrases")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();
    if !phrases.is_empty() {
        return phrases[nanos() % phrases.len()].to_string();
    }
    cfg_str(cfg, "welcome_text", "")
}

fn image_options(cfg: &Value, group_id: &str) -> (bool, Vec<String>) {
    let join = cfg.get("join").filter(|v| v.is_object());
    let mut enabled = join
        .and_then(|j| j.get("image_enabled").or_else(|| j.get("image")))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if let Some(rule) = group_override(cfg, group_id) {
        if let Some(b) = rule.get("image").or_else(|| rule.get("image_enabled")).and_then(Value::as_bool) {
            enabled = b;
        }
    }
    let images = join
        .and_then(|j| j.get("images"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    (enabled, images)
}

fn image_mime(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

fn plain_gallery_name(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 160
        && !raw.starts_with('.')
        && !raw.contains(['/', '\\', '\0'])
        && raw != ".."
}

fn group_target(platform: &str, group_id: &str) -> Option<Target> {
    if group_id.trim().is_empty() {
        return None;
    }
    let plat = if platform.trim().is_empty() { "red" } else { platform.trim() };
    Target::group(plat, group_id).ok()
}

async fn send_text_target(ctx: &PluginContext, target: Option<&Target>, text: &str, op_id: &str) {
    if text.trim().is_empty() {
        return;
    }
    let result = match target {
        Some(t) => ctx.send_to_explicit(t, text, None, op_id).await.map(|_| ()),
        None => ctx.send_text(text).await.map(|_| ()),
    };
    if let Err(error) = result {
        ctx.log("warn", &format!("welcome text send failed: {error}"));
    }
}

async fn send_gallery_image(ctx: &PluginContext, target: Option<&Target>, image: &str, stamp: u128) {
    let (rel, name, mime) = if image.starts_with("http://") || image.starts_with("https://") {
        let ext = image
            .rsplit_once('.')
            .map(|(_, e)| e.trim().to_ascii_lowercase())
            .filter(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif"))
            .unwrap_or_else(|| "jpg".to_string());
        let rel_tmp = format!("cache/join-{stamp}.{ext}");
        let fetched = ctx
            .call_timeout(
                "fetch_media",
                json!({"url": image, "path": rel_tmp, "max_bytes": 16 * 1024 * 1024}),
                30_000,
            )
            .await;
        if let Err(error) = fetched {
            ctx.log("warn", &format!("welcome fetch image url failed: {error}"));
            return;
        }
        let fname = format!("welcome.{ext}");
        let mime = image_mime(&fname).unwrap_or("image/jpeg");
        (rel_tmp, fname, mime)
    } else {
        if !plain_gallery_name(image) {
            ctx.log("warn", "welcome image entry is not a plain gallery filename");
            return;
        }
        let Some(mime) = image_mime(image) else {
            ctx.log("warn", "welcome image file extension is not a supported image type");
            return;
        };
        let full = ctx.data_dir().join(image);
        if !full.is_file() {
            ctx.log("warn", &format!("welcome gallery image not found on disk: {image}"));
            return;
        }
        (image.to_string(), image.to_string(), mime)
    };

    let send_res = match target {
        Some(t) => {
            ctx.send_file_explicit(t, &rel, &name, mime, true, None, &format!("welcome-img-{stamp}"))
                .await
                .map(|_| ())
        }
        None => ctx.send_image(&rel, &name, mime, None, None).await.map(|_| ()),
    };
    if rel.starts_with("cache/join-") {
        let _ = std::fs::remove_file(ctx.data_dir().join(&rel));
    }
    if let Err(error) = send_res {
        ctx.log("warn", &format!("welcome send image failed: {error}"));
    }
}

async fn save_config_patch(ctx: &PluginContext, patch: Value) -> Result<(), ProtoError> {
    ctx.call_timeout("self_config_update", json!({"config": patch}), 30_000).await?;
    Ok(())
}

async fn load_waiters(ctx: &PluginContext) -> Map<String, Value> {
    match ctx.kv_get("verify_waiters").await {
        Ok(Some(Value::Object(map))) => map,
        _ => Map::new(),
    }
}
fn user_id_of(event: &EventEnvelope) -> String {
    if !event.user_id.is_empty() {
        return event.user_id.clone();
    }
    for pointer in ["/member/user/id", "/user/id", "/satori_qq/actual_user_id"] {
        if let Some(value) = event.payload.pointer(pointer) {
            let id = value_id(value);
            if !id.is_empty() {
                return id;
            }
        }
    }
    String::new()
}

fn user_name_of(event: &EventEnvelope) -> String {
    payload_str(
        &event.payload,
        &["/member/user/name", "/member/nick", "/user/name"],
    )
}

fn group_id_of(event: &EventEnvelope) -> String {
    if let Some(group) = &event.group_id {
        if !group.is_empty() {
            return group.clone();
        }
    }
    for pointer in ["/guild/id", "/channel/id"] {
        if let Some(value) = event.payload.pointer(pointer) {
            let id = value_id(value);
            if !id.is_empty() {
                return id;
            }
        }
    }
    String::new()
}

async fn handle_join(ctx: &PluginContext, event: &EventEnvelope) {
    let cfg = ctx.config();
    let user_id = user_id_of(event);
    let name = user_name_of(event);
    let group_id = group_id_of(event);
    let target = group_target(&event.platform, &group_id);
    let enabled_here = group_override(&cfg, &group_id)
        .and_then(|r| r.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let op_seed: String = event.event_id.chars().take(60).collect();

    if enabled_here {
        let tpl = pick_welcome_template(&cfg, &group_id);
        let welcome = render(&tpl, &user_id, &name, &group_id);
        send_text_target(ctx, target.as_ref(), &welcome, &format!("welcome-{op_seed}")).await;

        let (image_enabled, images) = image_options(&cfg, &group_id);
        if image_enabled && !images.is_empty() {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            let chosen = images[nanos() % images.len()].clone();
            send_gallery_image(ctx, target.as_ref(), &chosen, stamp).await;
        }
    }

    let verify_enabled = cfg_bool(&cfg, "verify_enabled", false);
    let answer = cfg_str(&cfg, "verify_answer", "");
    let question = cfg_str(&cfg, "verify_question", "");
    if !verify_enabled || answer.trim().is_empty() || group_id.is_empty() || user_id.is_empty() {
        return;
    }
    if !question.trim().is_empty() {
        let text = render(&question, &user_id, &name, &group_id);
        send_text_target(ctx, target.as_ref(), &text, &format!("welcome-q-{op_seed}")).await;
    }
    let timeout_seconds = cfg_u64(&cfg, "verify_timeout_seconds", 60).clamp(5, 300);
    let params = json!({
        "group_id": group_id,
        "user_id": user_id,
        "timeout_ms": timeout_seconds * 1000,
        "topics": ["message.created"],
    });
    match ctx.matcher_submit(params).await {
        Ok(value) => {
            if let Some(wait_id) = value.get("wait_id").and_then(Value::as_str) {
                let mut waiters = load_waiters(ctx).await;
                waiters.insert(
                    wait_id.to_string(),
                    json!({
                        "wait_id": wait_id,
                        "user_id": user_id,
                        "group_id": group_id,
                        "channel_id": event.channel_id,
                        "answer": answer,
                        "question": question,
                        "timeout_seconds": timeout_seconds,
                        "created_at": now_ms(),
                        "name": name,
                        "attempts": 0,
                        "self_id": event.self_id,
                    }),
                );
                if let Err(error) = ctx.kv_set("verify_waiters", Value::Object(waiters)).await {
                    ctx.log("warn", &format!("save verify_waiters failed: {error}"));
                }
                ctx.log("info", &format!("verify waiting {wait_id} for {user_id}"));
            }
        }
        Err(error) => ctx.log("warn", &format!("matcher_submit failed: {error}")),
    }
}

async fn handle_leave(ctx: &PluginContext, event: &EventEnvelope) {
    let cfg = ctx.config();
    let user_id = user_id_of(event);
    let name = user_name_of(event);
    let group_id = group_id_of(event);
    let enabled_here = group_override(&cfg, &group_id)
        .and_then(|r| r.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !enabled_here {
        return;
    }
    let farewell = render(
        &cfg_str(&cfg, "farewell_text", ""),
        &user_id,
        &name,
        &group_id,
    );
    let target = group_target(&event.platform, &group_id);
    let op_seed: String = event.event_id.chars().take(50).collect();
    send_text_target(ctx, target.as_ref(), &farewell, &format!("farewell-{op_seed}")).await;
}

async fn summary_text(ctx: &PluginContext) -> String {
    let cfg = ctx.config();
    let enabled = cfg_bool(&cfg, "verify_enabled", false);
    let timeout = cfg_u64(&cfg, "verify_timeout_seconds", 60).clamp(5, 300);
    let verify = if enabled {
        format!(
            "开启（问题：{}；答案：{}；超时 {} 秒）",
            cfg_str(&cfg, "verify_question", ""),
            cfg_str(&cfg, "verify_answer", ""),
            timeout
        )
    } else {
        "关闭".to_string()
    };
    format!(
        "欢迎语：{}\n送别语：{}\n入群验证：{}",
        cfg_str(&cfg, "welcome_text", ""),
        cfg_str(&cfg, "farewell_text", ""),
        verify
    )
}

async fn preview_text(ctx: &PluginContext, event: &EventEnvelope) -> String {
    let cfg = ctx.config();
    let user_id = user_id_of(event);
    let name = user_name_of(event);
    let group_id = group_id_of(event);
    let tpl = pick_welcome_template(&cfg, &group_id);
    let text = render(&tpl, &user_id, &name, &group_id);
    if text.trim().is_empty() {
        "尚未设置欢迎语".to_string()
    } else {
        text
    }
}

async fn run_command(ctx: &PluginContext, event: &EventEnvelope, args: &str) -> String {
    let cfg = ctx.config();
    if args.is_empty() || args == "列表" {
        return summary_text(ctx).await;
    }
    if args == "预览" {
        return preview_text(ctx, event).await;
    }
    if let Some(rest) = args.strip_prefix("设置欢迎语") {
        let text = rest.trim();
        if text.is_empty() {
            return "用法：欢迎 设置欢迎语 <内容>".to_string();
        }
        return match save_config_patch(ctx, json!({"welcome_text": text})).await {
            Ok(()) => "已更新欢迎语".to_string(),
            Err(error) => format!("保存失败：{error}"),
        };
    }
    if args == "关闭验证" {
        return match save_config_patch(ctx, json!({"verify_enabled": false})).await {
            Ok(()) => "已关闭入群验证".to_string(),
            Err(error) => format!("保存失败：{error}"),
        };
    }
    if let Some(rest) = args.strip_prefix("设置验证") {
        let rest = rest.trim();
        let pair = rest
            .split_once('|')
            .or_else(|| rest.split_once('｜'));
        let Some((question, answer)) = pair else {
            return "用法：欢迎 设置验证 <问题>|<答案>".to_string();
        };
        let question = question.trim();
        let answer = answer.trim();
        if question.is_empty() || answer.is_empty() {
            return "用法：欢迎 设置验证 <问题>|<答案>".to_string();
        }
        return match save_config_patch(
            ctx,
            json!({
                "verify_question": question,
                "verify_answer": answer,
                "verify_enabled": true,
            }),
        )
        .await
        {
            Ok(()) => format!("已开启入群验证：{question}（答案：{answer}）"),
            Err(error) => format!("保存失败：{error}"),
        };
    }
    if let Some(rest) = args.strip_prefix("记录").or_else(|| args.strip_prefix("留档")) {
        return handle_record_command(ctx, &cfg, event, rest.trim()).await;
    }
    if let Some(rest) = args.strip_prefix("通过") {
        return approve_manual(ctx, &cfg, event, rest.trim(), true).await;
    }
    if let Some(rest) = args.strip_prefix("拒绝") {
        return approve_manual(ctx, &cfg, event, rest.trim(), false).await;
    }
    if args == "申请" || args == "申请列表" {
        return list_requests(ctx, &cfg, event).await;
    }
    "用法：欢迎 [预览|设置欢迎语 <内容>|设置验证 <问题>|<答案>|关闭验证|申请|通过 <编号>|拒绝 <编号>|记录 [页码|清除 …|移出 …|确认清除|取消清除|确认移出|取消移出]]".to_string()
}
async fn handle_matched(ctx: &PluginContext, data: Value) {
    let wait_id = data.get("wait_id").and_then(Value::as_str).map(str::to_string);
    let Some(wait_id) = wait_id else {
        ctx.log("warn", "matcher.matched without wait_id");
        return;
    };
    let event = data.get("event").cloned().unwrap_or(Value::Null);
    let text = event.get("text").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut waiters = match ctx.kv_get("verify_waiters").await {
        Ok(Some(Value::Object(map))) => map,
        Ok(_) => return,
        Err(error) => { ctx.log("warn", &format!("load verify_waiters failed: {error}")); return; }
    };
    let Some(mut entry) = waiters.remove(&wait_id) else { return; };
    let answer = entry.get("answer").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let passed = !answer.is_empty() && text.to_lowercase() == answer.to_lowercase();
    let group_id = entry.get("group_id").and_then(Value::as_str).unwrap_or("").to_string();
    let user_id = entry.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
    let name = entry.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let target = group_target("", &group_id);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    if passed {
        let _ = ctx.kv_set("verify_waiters", Value::Object(waiters)).await;
        send_text_target(ctx, target.as_ref(), "验证通过，欢迎加入本群！", &format!("verify-res-{stamp}")).await;
        ctx.log("info", &format!("verify {wait_id} user={user_id} passed=true"));
        return;
    }
    let cfg = ctx.config();
    let attempts = entry.get("attempts").and_then(Value::as_u64).unwrap_or(0) + 1;
    let max_attempts = cfg_u64(&cfg, "verify_max_attempts", 3).clamp(1, 10);
    let created = entry.get("created_at").and_then(Value::as_u64).unwrap_or(0);
    let timeout_ms = entry.get("timeout_seconds").and_then(Value::as_u64).unwrap_or(60).saturating_mul(1000);
    let now = now_ms();
    let remaining = (created + timeout_ms).saturating_sub(now as u64);
    if attempts < max_attempts && remaining > 800 {
        match ctx.matcher_submit(json!({
            "group_id": group_id, "user_id": user_id, "timeout_ms": remaining, "topics": ["message.created"],
        })).await {
            Ok(value) => {
                if let Some(new_id) = value.get("wait_id").and_then(Value::as_str) {
                    entry["wait_id"] = json!(new_id);
                    entry["attempts"] = json!(attempts);
                    waiters.insert(new_id.to_string(), entry.clone());
                    let _ = ctx.kv_set("verify_waiters", Value::Object(waiters)).await;
                    send_text_target(ctx, target.as_ref(), &format!("验证答案不正确，还可以再试（已答错 {attempts} 次，最多 {max_attempts} 次）。"), &format!("verify-retry-{stamp}")).await;
                    ctx.log("info", &format!("verify {wait_id} user={user_id} wrong attempt {attempts}"));
                    return;
                }
            }
            Err(error) => ctx.log("warn", &format!("verify resubmit matcher failed: {error}")),
        }
    }
    let _ = ctx.kv_set("verify_waiters", Value::Object(waiters)).await;
    send_text_target(ctx, target.as_ref(), "验证未通过，已记录，等待管理员复核。", &format!("verify-fail-{stamp}")).await;
    ctx.log("info", &format!("verify {wait_id} user={user_id} failed attempts={attempts}"));
    fail_verification(ctx, &cfg, &entry, "attempts").await;
}

async fn handle_expired(ctx: &PluginContext, data: Value) {
    let Some(wait_id) = data.get("wait_id").and_then(Value::as_str) else { return; };
    let mut waiters = match ctx.kv_get("verify_waiters").await {
        Ok(Some(Value::Object(map))) => map,
        _ => return,
    };
    let Some(entry) = waiters.remove(wait_id) else { return; };
    let _ = ctx.kv_set("verify_waiters", Value::Object(waiters)).await;
    let group_id = entry.get("group_id").and_then(Value::as_str).unwrap_or("").to_string();
    let target = group_target("", &group_id);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let cfg = ctx.config();
    let action = cfg_str(&cfg, "verify_timeout_action", "record");
    let message = if action == "kick" { "入群验证超时，已被移出本群。" } else if action == "mute" { "入群验证超时，已被禁言，请联系管理员。" } else { "入群验证超时，请联系管理员。" };
    send_text_target(ctx, target.as_ref(), message, &format!("verify-exp-{stamp}")).await;
    fail_verification(ctx, &cfg, &entry, "timeout").await;
}

async fn fail_verification(ctx: &PluginContext, cfg: &Value, entry: &Value, reason: &str) {
    let group = entry.get("group_id").and_then(Value::as_str).unwrap_or("").to_string();
    let user_id = entry.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
    let name = entry.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let self_id = entry.get("self_id").and_then(Value::as_str).unwrap_or("").to_string();
    let joined_at = entry.get("created_at").and_then(Value::as_i64).unwrap_or(0) / 1000;
    let attempts = entry.get("attempts").and_then(Value::as_u64).unwrap_or(0) as u32;
    if group.is_empty() || user_id.is_empty() { return; }
    let action = cfg_str(cfg, "verify_timeout_action", "record");
    let mut handled = false;
    if action == "kick" || action == "mute" {
        let minutes = cfg_u64(cfg, "verify_timeout_mute_minutes", 1440).clamp(1, 43200);
        let res = ctx.group_action(if action == "kick" { "kick" } else { "mute" }, &group, &user_id, if action == "mute" { Some(minutes) } else { None }, &format!("verify-{action}:{group}:{user_id}:{}", entry.get("wait_id").and_then(Value::as_str).unwrap_or(""))).await;
        match res {
            Ok(_) => { handled = true; ctx.log("info", &format!("welcome verify {action} ok group={group} user={user_id}")); }
            Err(error) => ctx.log("warn", &format!("welcome verify {action} failed group={group} user={user_id}: {}", error.message)),
        }
    }
    if action == "kick" && handled { return; }
    add_record(ctx, cfg, &self_id, &group, &user_id, &name, joined_at, reason, attempts).await;
}

// ==================== 验证留档与复核 ====================

fn prune_records(records: &mut Vec<Value>, cfg: &Value, at: i64) {
    let days = cfg_u64(cfg, "verify_record_days", 7).clamp(1, 90) as i64;
    let limit = cfg_u64(cfg, "verify_record_limit", 200).clamp(1, 2000) as usize;
    let oldest = at - days * 86400;
    records.retain(|r| r.get("failed_at").and_then(Value::as_i64).unwrap_or(0) >= oldest);
    let mut counts: std::collections::HashMap<(String, String), usize> = std::collections::HashMap::new();
    records.retain(|r| {
        let key = (r.get("self_id").and_then(Value::as_str).unwrap_or("").to_string(), r.get("group").and_then(Value::as_str).unwrap_or("").to_string());
        let count = counts.entry(key).or_default();
        *count += 1;
        *count <= limit
    });
    if records.len() > 5000 { records.truncate(5000); }
}

async fn load_records(ctx: &PluginContext, cfg: &Value) -> Vec<Value> {
    let mut records: Vec<Value> = match ctx.kv_get("verify_records").await {
        Ok(Some(Value::Array(items))) => items,
        _ => Vec::new(),
    };
    let before = records.len();
    prune_records(&mut records, cfg, now_ms() / 1000);
    if records.len() != before { let _ = ctx.kv_set("verify_records", Value::Array(records.clone())).await; }
    records
}
async fn save_records(ctx: &PluginContext, records: Vec<Value>) {
    let _ = ctx.kv_set("verify_records", Value::Array(records)).await;
}
async fn add_record(ctx: &PluginContext, cfg: &Value, self_id: &str, group: &str, user_id: &str, name: &str, joined_at: i64, reason: &str, attempts: u32) {
    let mut records = load_records(ctx, cfg).await;
    records.retain(|r| !(r.get("self_id").and_then(Value::as_str) == Some(self_id)
        && r.get("group").and_then(Value::as_str) == Some(group)
        && r.get("user_id").and_then(Value::as_str) == Some(user_id)));
    let failed_at = now_ms() / 1000;
    records.insert(0, json!({
        "self_id": self_id, "group": group, "user_id": user_id, "name": name,
        "joined_at": joined_at, "failed_at": failed_at, "revision": format!("{failed_at}-{user_id}"),
        "mode": cfg_str(cfg, "verify_mode", "timeout"), "reason": reason, "attempts": attempts,
    }));
    prune_records(&mut records, cfg, failed_at);
    save_records(ctx, records).await;
}

fn record_line(idx: usize, r: &Value) -> String {
    let name = r.get("name").and_then(Value::as_str).unwrap_or("");
    let uid = r.get("user_id").and_then(Value::as_str).unwrap_or("");
    let reason = match r.get("reason").and_then(Value::as_str).unwrap_or("") {
        "timeout" => "验证超时".to_string(),
        "attempts" => format!("答错 {} 次", r.get("attempts").and_then(Value::as_u64).unwrap_or(0)),
        other => other.to_string(),
    };
    let failed_at = r.get("failed_at").and_then(Value::as_i64).unwrap_or(0);
    let when = beijing_time_text(failed_at);
    if name.trim().is_empty() { format!("{}. {}（{}）· {} · {}", idx, uid, uid, when, reason) }
    else { format!("{}. {}（{}）· {} · {}", idx, name, uid, when, reason) }
}
fn beijing_time_text(ts: i64) -> String {
    // 轻量北京时间格式，避免引入额外依赖。
    let secs = ts + 8 * 3600;
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    // civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}", y, m, d, sod / 3600, (sod % 3600) / 60)
}

fn group_records(records: &[Value], group: &str) -> Vec<Value> {
    records.iter().filter(|r| r.get("group").and_then(Value::as_str) == Some(group)).cloned().collect()
}

fn parse_indices(spec: &str, total: usize) -> Option<Vec<usize>> {
    let spec = spec.trim();
    if spec.is_empty() { return None; }
    if spec == "全部" || spec == "all" {
        return Some((1..=total).collect());
    }
    let mut out: Vec<usize> = Vec::new();
    for token in spec.split(|c: char| c.is_whitespace() || c == ',' || c == '，' || c == '、') {
        if token.is_empty() { continue; }
        if let Some((a, b)) = token.split_once('-').or_else(|| token.split_once('~')) {
            let a: usize = a.parse().ok()?; let b: usize = b.parse().ok()?;
            if a == 0 || b < a || b > total { return None; }
            for i in a..=b { if !out.contains(&i) { out.push(i); } }
        } else {
            let n: usize = token.parse().ok()?;
            if n == 0 || n > total { return None; }
            if !out.contains(&n) { out.push(n); }
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

async fn role_of_member(ctx: &PluginContext, group: &str, user: &str) -> Option<String> {
    let value = ctx.member_get(group, user).await.ok()?;
    let member = value.get("member").unwrap_or(&value);
    let roles = member.get("roles").and_then(Value::as_array).cloned().unwrap_or_default();
    for role in roles {
        for key in ["id", "name", "role"] {
            if let Some(name) = role.get(key).and_then(Value::as_str) {
                let lower = name.to_ascii_lowercase();
                if lower.contains("owner") || name == "群主" { return Some("owner".into()); }
                if lower.contains("admin") || name == "管理员" { return Some("admin".into()); }
            }
        }
    }
    Some("member".into())
}
async fn is_welcome_manager(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) -> bool {
    if id_list_local(cfg, "admins").iter().any(|u| u == &event.user_id) { return true; }
    for ptr in ["/member/roles", "/roles"] {
        if let Some(roles) = event.payload.pointer(ptr).and_then(Value::as_array) {
            for role in roles {
                let name = role.get("name").or_else(|| role.get("id")).and_then(Value::as_str).unwrap_or("");
                let lower = name.to_ascii_lowercase();
                if lower.contains("owner") || lower.contains("admin") || name == "群主" || name == "管理员" { return true; }
            }
        }
    }
    let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) else { return false; };
    matches!(role_of_member(ctx, group, &event.user_id).await.as_deref(), Some("owner") | Some("admin"))
}
fn id_list_local(cfg: &Value, key: &str) -> Vec<String> {
    cfg.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

async fn handle_record_command(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope, rest: &str) -> String {
    let group = group_id_of(event);
    if group.is_empty() { return "留档只能在群里查看。".into(); }
    let manager = is_welcome_manager(ctx, cfg, event).await;
    let (verb, tail) = match rest.split_once(char::is_whitespace) {
        Some((v, t)) => (v.trim(), t.trim()),
        None => (rest.trim(), ""),
    };
    match verb {
        "" | "查看" | "列表" => {
            let all = load_records(ctx, cfg).await;
            let rows = group_records(&all, &group);
            let page_size = 10usize;
            let pages = rows.len().div_ceil(page_size).max(1);
            let page: usize = tail.parse::<usize>().ok().filter(|p| *p > 0).unwrap_or(1).min(pages);
            let mut lines = vec![format!("验证未通过留档（本群共 {} 条，第 {}/{} 页）：", rows.len(), page, pages)];
            if rows.is_empty() { lines.push("暂无留档。".into()); }
            let start = (page - 1) * page_size;
            for (offset, r) in rows.iter().skip(start).take(page_size).enumerate() {
                lines.push(record_line(start + offset + 1, r));
            }
            lines.push("发「欢迎 记录 清除 1-3」清除留档；「欢迎 记录 移出 1-3」复核并批量移出；清除与移出都需要再次确认。".into());
            clip_lines(&lines.join("\n"))
        }
        "清除" | "删除" => {
            if !manager { return "清除留档需要群主或管理员。".into(); }
            let all = load_records(ctx, cfg).await;
            let rows = group_records(&all, &group);
            let Some(indices) = parse_indices(tail, rows.len()) else { return "没有找到要清除的留档。用法：欢迎 记录 清除 1-3 或 欢迎 记录 清除 全部".into(); };
            let ids: Vec<String> = indices.iter().filter_map(|&i| rows.get(i - 1).and_then(|r| r.get("user_id")).and_then(Value::as_str).map(str::to_string)).collect();
            let names: Vec<String> = indices.iter().filter_map(|&i| rows.get(i - 1).map(|r| record_line(i, r))).collect();
            let pending = json!({"kind": "clear", "group": group, "actor": event.user_id, "ids": ids, "expires": now_ms() + 120_000});
            let _ = ctx.kv_set("record_confirm", pending).await;
            format!("将清除 {} 条留档：\n{}\n清除只删留档，不会移出群。2 分钟内回「确认清除」才删，或回「取消清除」。", ids.len(), names.join("\n"))
        }
        "移出" | "踢" | "复核" => {
            if !manager { return "复核移出需要群主或管理员。".into(); }
            let all = load_records(ctx, cfg).await;
            let rows = group_records(&all, &group);
            let Some(indices) = parse_indices(tail, rows.len()) else { return "没有找到要复核的留档。用法：欢迎 记录 移出 1-3".into(); };
            let review_hours = cfg_u64(cfg, "verify_review_hours", 0) as i64;
            let cfg2 = ctx.config();
            let _ = &cfg2;
            let mut eligible: Vec<Value> = Vec::new();
            let mut skipped: Vec<String> = Vec::new();
            for &i in &indices {
                let Some(r) = rows.get(i - 1) else { continue; };
                let uid = r.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
                let name = r.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let failed_at = r.get("failed_at").and_then(Value::as_i64).unwrap_or(0);
                if review_hours > 0 && now_ms() / 1000 - failed_at < review_hours * 3600 {
                    skipped.push(format!("#{i} {}：观察期未满", name)); continue;
                }
                match role_of_member(ctx, &group, &uid).await {
                    None => { skipped.push(format!("#{i} {}：已不在群内", name)); continue; }
                    Some(role) if role != "member" => { skipped.push(format!("#{i} {}：受保护（{}）", name, role)); continue; }
                    _ => {}
                }
                let spoke = ctx.history_query(json!({"group_id": group, "user_id": uid, "since": failed_at, "limit": 1})).await
                    .ok().and_then(|v| v.get("messages").and_then(Value::as_array).map(|a| !a.is_empty())).unwrap_or(false);
                if spoke { skipped.push(format!("#{i} {}：已有后续发言", name)); continue; }
                eligible.push(json!({"index": i, "user_id": uid, "name": name, "revision": r.get("revision")}));
            }
            if eligible.is_empty() {
                return format!("没有可复核移出的人：\n{}", if skipped.is_empty() { "请检查编号。".into() } else { skipped.join("\n") });
            }
            let list: Vec<String> = eligible.iter().map(|e| format!("#{} {}（{}）", e.get("index").and_then(Value::as_u64).unwrap_or(0), e.get("name").and_then(Value::as_str).unwrap_or(""), e.get("user_id").and_then(Value::as_str).unwrap_or(""))).collect();
            let pending = json!({"kind": "kick", "group": group, "actor": event.user_id, "targets": eligible, "expires": now_ms() + 120_000});
            let _ = ctx.kv_set("record_confirm", pending).await;
            let mut reply = format!("将复核移出 {} 人：\n{}", list.len(), list.join("\n"));
            if !skipped.is_empty() { reply.push_str(&format!("\n跳过：\n{}", skipped.join("\n"))); }
            reply.push_str("\n2 分钟内回「确认移出」执行，或回「取消移出」。");
            reply
        }
        "取消移出" | "取消清除" | "取消" => {
            let _ = ctx.kv_del("record_confirm").await;
            "已取消。".into()
        }
        "进度" => {
            match ctx.kv_get("record_confirm").await.ok().flatten() {
                Some(p) if p.get("group").and_then(Value::as_str) == Some(group.as_str()) => {
                    let n = p.get("targets").or_else(|| p.get("ids")).and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
                    format!("待{} {} 条，等待确认。", if p.get("kind").and_then(Value::as_str) == Some("kick") { "移出" } else { "清除" }, n)
                }
                _ => "当前没有待确认的留档操作。".into(),
            }
        }
        other => format!("不认识的留档用法「{other}」。发「欢迎 记录」查看说明。"),
    }
}

fn clip_lines(text: &str) -> String {
    if text.chars().count() <= 3800 { return text.to_string(); }
    let mut out: String = text.chars().take(3800).collect();
    out.push_str("\n…（内容过长已截断）");
    out
}

async fn handle_plain_confirm(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope, text: &str) -> bool {
    let trimmed = text.trim();
    let is_confirm = trimmed == "确认清除" || trimmed == "确认移出";
    let is_cancel = trimmed == "取消清除" || trimmed == "取消移出";
    if !is_confirm && !is_cancel { return false; }
    let Some(pending) = ctx.kv_get("record_confirm").await.ok().flatten() else { return false; };
    let group = group_id_of(event);
    let actor = pending.get("actor").and_then(Value::as_str).unwrap_or("");
    if pending.get("group").and_then(Value::as_str) != Some(group.as_str()) || actor != event.user_id { return false; }
    let expires = pending.get("expires").and_then(Value::as_u64).unwrap_or(0);
    let _ = ctx.kv_del("record_confirm").await;
    if expires < now_ms() as u64 {
        let _ = ctx.send_text("确认已过期，请重新发起。").await;
        return true;
    }
    let kind = pending.get("kind").and_then(Value::as_str).unwrap_or("");
    if is_cancel {
        let _ = ctx.send_text("已取消。").await;
        return true;
    }
    if kind == "clear" && trimmed == "确认清除" {
        if !is_welcome_manager(ctx, cfg, event).await { let _ = ctx.send_text("清除留档需要群主或管理员。").await; return true; }
        let ids: Vec<String> = pending.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
        let mut records = load_records(ctx, cfg).await;
        let before = records.len();
        records.retain(|r| !(r.get("group").and_then(Value::as_str) == Some(group.as_str())
            && r.get("user_id").and_then(Value::as_str).map(|u| ids.iter().any(|id| id == u)).unwrap_or(false)));
        let removed = before - records.len();
        save_records(ctx, records).await;
        let _ = ctx.send_text(&format!("已清除 {} 条验证留档（未改动群成员）。", removed)).await;
        return true;
    }
    if kind == "kick" && trimmed == "确认移出" {
        if !is_welcome_manager(ctx, cfg, event).await { let _ = ctx.send_text("复核移出需要群主或管理员。").await; return true; }
        let targets: Vec<Value> = pending.get("targets").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut ok_ids: Vec<String> = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        for t in &targets {
            let uid = t.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
            let name = t.get("name").and_then(Value::as_str).unwrap_or("");
            match ctx.group_action("kick", &group, &uid, None, &format!("welcome-review:{group}:{uid}")).await {
                Ok(_) => { ok_ids.push(uid.clone()); ctx.log("info", &format!("welcome review kicked group={group} user={uid}")); }
                Err(error) => { failed.push(format!("{}：{}", if name.is_empty() { &uid } else { name }, error.message)); }
            }
        }
        if !ok_ids.is_empty() {
            let mut records = load_records(ctx, cfg).await;
            records.retain(|r| !(r.get("group").and_then(Value::as_str) == Some(group.as_str())
                && r.get("user_id").and_then(Value::as_str).map(|u| ok_ids.iter().any(|id| id == u)).unwrap_or(false)));
            save_records(ctx, records).await;
        }
        let mut reply = format!("已复核移出 {} 人，对应留档已清除。", ok_ids.len());
        if !failed.is_empty() { reply.push_str(&format!("\n失败 {} 人：\n{}", failed.len(), failed.join("\n"))); }
        let _ = ctx.send_text(&reply).await;
        return true;
    }
    let _ = ctx.send_text("待确认的操作与这句话对不上，请重新发起。").await;
    true
}

async fn list_requests(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) -> String {
    if !is_welcome_manager(ctx, cfg, event).await { return "查看入群申请需要群主或管理员。".into(); }
    match ctx.satori_api("internal/request_list", json!({"refresh": true})).await {
        Ok(v) => {
            let items = v.get("result").and_then(|r| r.get("data")).or_else(|| v.get("data")).and_then(Value::as_array).cloned().unwrap_or_default();
            let mut lines = vec![format!("待处理申请 {} 条：", items.len())];
            for (i, item) in items.iter().take(30).enumerate() {
                let ty = item.get("type").or_else(|| item.get("request_type")).and_then(Value::as_str).unwrap_or("request");
                let uid = item.pointer("/user/id").or_else(|| item.get("user_id")).map(|v| value_id(v)).unwrap_or_default();
                let name = item.pointer("/user/name").and_then(Value::as_str).unwrap_or("");
                let comment = item.pointer("/message/content").and_then(Value::as_str).unwrap_or("");
                let flag = item.pointer("/message/id").map(|v| value_id(v)).unwrap_or_default();
                lines.push(format!("{}. [{}] {}（{}）附言：{} · 编号 {}", i + 1, ty, name, uid, comment, flag));
            }
            lines.push("发「欢迎 通过 <编号>」或「欢迎 拒绝 <编号>」处理。".into());
            clip_lines(&lines.join("\n"))
        }
        Err(error) => format!("读取申请列表失败：{}", error.message),
    }
}

async fn approve_manual(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope, flag: &str, approve: bool) -> String {
    if !is_welcome_manager(ctx, cfg, event).await { return "处理入群申请需要群主或管理员。".into(); }
    if flag.is_empty() { return "用法：欢迎 通过|拒绝 <申请编号>".into(); }
    let mut params = json!({"message_id": flag, "approve": approve});
    if !approve {
        let msg = cfg_str(cfg, "approve_reject_message", "管理员已拒绝你的入群申请。");
        if !msg.trim().is_empty() { params["comment"] = json!(msg); }
    }
    match ctx.satori_api("guild.member.approve", params).await {
        Ok(_) => format!("已{}申请 {}。", if approve { "同意" } else { "拒绝" }, flag),
        Err(error) => format!("处理申请失败：{}", error.message),
    }
}

async fn handle_request(ctx: &PluginContext, cfg: &Value, event: &EventEnvelope) {
    if !cfg_bool(cfg, "enabled", true) || !cfg_bool(cfg, "approve_enabled", false) { return; }
    if event.payload.get("type").and_then(Value::as_str) == Some("guild-request") { return; }
    if let Some(sub) = event.payload.get("sub_type").and_then(Value::as_str) {
        if sub != "add" && sub != "apply" { return; }
    }
    let group = group_id_of(event);
    if group.is_empty() { return; }
    let flag = if !event.message_id.is_empty() { event.message_id.clone() } else { event.payload.pointer("/message/id").map(|v| value_id(v)).unwrap_or_default() };
    if flag.is_empty() { return; }
    let comment_raw = event.payload.pointer("/message/content").and_then(Value::as_str).unwrap_or("");
    let normalize = |s: &str| s.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let comment = normalize(comment_raw);
    let keywords = id_list_local(cfg, "approve_keywords");
    let matched = keywords.iter().all(|k| k.trim().is_empty())
        || keywords.iter().map(|k| normalize(k)).any(|k| !k.is_empty() && comment.contains(&k));
    if !matched && !cfg_bool(cfg, "approve_reject", false) {
        ctx.log("info", &format!("welcome request group={group} user={} comment mismatch, left for admin", event.user_id));
        return;
    }
    let mut params = json!({"message_id": flag, "approve": matched});
    if !matched { params["comment"] = json!(cfg_str(cfg, "approve_reject_message", "")); }
    let mut result = ctx.satori_api("guild.member.approve", params.clone()).await;
    if result.is_err() {
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        result = ctx.satori_api("guild.member.approve", params).await;
    }
    match result {
        Ok(_) => ctx.log("info", &format!("welcome request group={group} user={} auto={}", event.user_id, if matched { "approve" } else { "reject" })),
        Err(error) => ctx.log("warn", &format!("welcome request approve failed group={group}: {}", error.message)),
    }
}

struct Welcome;

#[async_trait::async_trait]
impl Plugin for Welcome {
    fn manifest(&self) -> Manifest {
        serde_json::from_str(include_str!("../manifest.json")).expect("welcome manifest")
    }

    async fn on_init(&self, ctx: &PluginContext) -> Result<(), ProtoError> {
        // 清理旧版本遗留的 KV settings：配置唯一来源是 config.toml（ctx.config()）。
        let _ = ctx.kv_del("settings").await;
        Ok(())
    }

    async fn on_event(&self, ctx: &PluginContext, event: EventEnvelope) -> EventResult {
        let cfg = ctx.config();
        let enabled = cfg_bool(&cfg, "enabled", true);
        match event.topic.as_str() {
            "notice.group_increase" => {
                if enabled {
                    handle_join(ctx, &event).await;
                }
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }
            "notice.group_decrease" => {
                if enabled {
                    handle_leave(ctx, &event).await;
                }
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }
            "request.group" => {
                if enabled { handle_request(ctx, &cfg, &event).await; }
                EventResult::default()
            }
            "message.created" => {
                if enabled && event.command.is_none() && handle_plain_confirm(ctx, &cfg, &event, &event.text).await {
                    return EventResult { action: EventAction::Consume, rewrite_text: None };
                }
                let Some(cmd) = event.command.as_ref() else {
                    return EventResult::default();
                };
                if cmd.name != "欢迎" {
                    return EventResult::default();
                }
                let args = cmd.args.trim().to_string();
                let reply = run_command(ctx, &event, &args).await;
                if !reply.trim().is_empty() {
                    if let Err(error) = ctx.send_text(&reply).await {
                        ctx.log("error", &format!("welcome command send failed: {error}"));
                    }
                }
                EventResult { action: EventAction::Consume, rewrite_text: None }
            }
            _ => EventResult::default(),
        }
    }

    async fn on_notify(&self, ctx: &PluginContext, event: &str, data: Value) {
        match event {
            "matcher.matched" => handle_matched(ctx, data).await,
            "matcher.expired" => handle_expired(ctx, data).await,
            _ => {}
        }
    }

    async fn on_panel_view(
        &self,
        ctx: &PluginContext,
        panel: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "welcome_console" {
            return Ok(json!({}));
        }
        let cfg = ctx.config();
        let waiters = load_waiters(ctx).await.len();
        let verify_enabled = cfg_bool(&cfg, "verify_enabled", false);
        let welcome_text = cfg_str(&cfg, "welcome_text", "");
        let farewell_text = cfg_str(&cfg, "farewell_text", "");
        let verify_question = cfg_str(&cfg, "verify_question", "");
        let verify_answer = cfg_str(&cfg, "verify_answer", "");
        let verify_timeout_seconds = cfg_u64(&cfg, "verify_timeout_seconds", 60).clamp(5, 300);
        let (image_enabled, images) = image_options(&cfg, "");
        let summary = format!(
            "欢迎语：{}；送别语：{}；入群验证：{}；待验证：{}",
            welcome_text,
            farewell_text,
            if verify_enabled { "开启" } else { "关闭" },
            waiters
        );
        Ok(json!({
            "panel": "welcome_console",
            "enabled": cfg_bool(&cfg, "enabled", true),
            "welcome_text": welcome_text,
            "farewell_text": farewell_text,
            "verify_enabled": verify_enabled,
            "verify_question": verify_question,
            "verify_answer": verify_answer,
            "verify_timeout_seconds": verify_timeout_seconds,
            "image_enabled": image_enabled,
            "images": images,
            "pending_verify": waiters,
            "waiters": waiters,
            "summary": summary,
            "config": cfg,
        }))
    }

    async fn on_panel_action(
        &self,
        ctx: &PluginContext,
        panel: &str,
        action: &str,
        _params: Value,
    ) -> Result<Value, ProtoError> {
        if panel != "welcome_console" {
            return Err(ProtoError::new("not_found", "unknown panel"));
        }
        match action {
            "preview" => {
                let cfg = ctx.config();
                let tpl = pick_welcome_template(&cfg, "");
                let welcome = render(&tpl, "新成员", "新成员", "");
                let farewell = render(&cfg_str(&cfg, "farewell_text", ""), "新成员", "新成员", "");
                let text = if welcome.trim().is_empty() { farewell.clone() } else { welcome.clone() };
                Ok(json!({
                    "ok": true,
                    "text": text,
                    "welcome_text": welcome,
                    "farewell_text": farewell,
                    "verify_enabled": cfg_bool(&cfg, "verify_enabled", false),
                    "verify_question": cfg_str(&cfg, "verify_question", ""),
                }))
            }
            other => Err(ProtoError::new("unknown_action", format!("unknown action {other}"))),
        }
    }
}

fn main() {
    acumen_sdk::run(Welcome);
}
