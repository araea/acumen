//! 消息与事件时间线：宿主在收消息、发消息和群管理动作发生时记录结构化事件。
//!
//! 与系统日志分开存放（`logs/events.jsonl`），内存保留最近 5000 条供控制台即时过滤；
//! 磁盘使用追加 JSONL + 8 MiB 轮转，重启后自动恢复最近记录。消息正文与敏感值沿用
//! 与系统日志一致的脱敏口径，避免把口令写进时间线。
#![allow(clippy::too_many_arguments, dead_code)]

use crate::app::{App, Grant};
use crate::event::InboundEvent;
use crate::util::now_ms;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::broadcast;

const EVENT_CAP: usize = 5000;
const EVENT_FILE_MAX: u64 = 8 * 1024 * 1024;

pub struct EventLog {
    inner: Mutex<Inner>,
    next_id: AtomicU64,
    tx: broadcast::Sender<Value>,
}

struct Inner {
    path: PathBuf,
    file: Option<File>,
    file_len: u64,
    records: VecDeque<Value>,
    group_names: HashMap<String, String>,
    user_names: HashMap<String, String>,
}

pub struct EventsQuery {
    pub limit: usize,
    pub after_id: Option<u64>,
    pub kind: String,
    pub q: String,
    pub platform: String,
    pub group: String,
}

fn ptr_str(value: &Value, ptr: &str) -> String {
    match value.pointer(ptr) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn first_str(value: &Value, ptrs: &[&str]) -> String {
    for ptr in ptrs {
        let s = ptr_str(value, ptr);
        if !s.is_empty() {
            return s;
        }
    }
    String::new()
}

fn clean_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let value = crate::console::redact_log_line(text);
    value.chars().take(8000).collect()
}

fn event_kind(topic: &str) -> &'static str {
    if topic == "message.created" {
        "message"
    } else if topic.starts_with("notice.") || topic == "message.recalled" {
        "notice"
    } else if topic.starts_with("request.") {
        "request"
    } else {
        "event"
    }
}

/// 把一条入站事件压缩成 UI 可读的结构化记录；机器人自己发出的回声由发送侧记录，不重复入列。
pub fn inbound_record(event: &InboundEvent) -> Option<Value> {
    if event.topic == "message.created" && event.is_self {
        return None;
    }
    let raw = &event.raw;
    let group_id = event
        .group_id
        .clone()
        .filter(|g| !g.is_empty())
        .unwrap_or_else(|| first_str(raw, &["/guild/id", "/group_id"]));
    let group_name = first_str(raw, &["/guild/name", "/group_name", "/channel/name"]);
    let user_id = if event.user_id.is_empty() {
        first_str(raw, &["/member/user/id", "/user/id", "/sender/id"])
    } else {
        event.user_id.clone()
    };
    let user_name = first_str(
        raw,
        &[
            "/member/nick",
            "/user/name",
            "/user/nick",
            "/member/user/name",
            "/sender/name",
        ],
    );
    let operator_id = first_str(raw, &["/operator/id", "/operator_id"]);
    let operator_name = first_str(
        raw,
        &["/operator/name", "/operator/nick", "/operator/user/name"],
    );
    let title = first_str(
        raw,
        &["/_data/title", "/title", "/member/title", "/data/title"],
    );
    let event_type = raw
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let sub_type = first_str(raw, &["/_type", "/sub_type"]);
    let duration = raw
        .pointer("/_data/duration")
        .and_then(Value::as_i64)
        .or_else(|| raw.get("duration").and_then(Value::as_i64));
    let permanent = raw
        .pointer("/_data/permanent")
        .and_then(Value::as_bool)
        .or_else(|| raw.get("permanent").and_then(Value::as_bool));
    let lift = raw.get("sub_type").and_then(Value::as_str) == Some("lift_ban")
        || raw.pointer("/_data/lift_ban").and_then(Value::as_bool) == Some(true);
    let reason = first_str(raw, &["/reason", "/_data/reason"]);
    let mut text = event.text.clone();
    // 消息正文已由解析器从 Satori XML 提取；正文为空代表纯媒体/表情消息，
    // 绝不能回退到 raw content，否则 <img src="internal:..."/> 这样的原始标签会进入时间线。
    if text.is_empty() && event.topic != "message.created" {
        text = first_str(raw, &["/message/content", "/content"]);
    }
    let text = clean_text(&text);
    let mut segments: Vec<String> = Vec::new();
    if let Some(items) = event.segments.as_array() {
        for seg in items.iter().take(24) {
            if let Some(kind) = seg
                .get("type")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                segments.push(kind.to_string());
            }
        }
    }
    let mut meta = serde_json::Map::new();
    if !event_type.is_empty() {
        meta.insert("event_type".into(), json!(event_type));
    }
    if !sub_type.is_empty() {
        meta.insert("sub_type".into(), json!(sub_type));
    }
    if !title.is_empty() {
        meta.insert("title".into(), json!(title));
    }
    if !reason.is_empty() {
        meta.insert("reason".into(), json!(reason));
    }
    if let Some(ms) = duration {
        meta.insert("duration_ms".into(), json!(ms));
    }
    if let Some(p) = permanent {
        meta.insert("permanent".into(), json!(p));
    }
    if lift {
        meta.insert("lift_ban".into(), json!(true));
    }
    let is_group = !group_id.is_empty();
    let ts = if event.timestamp > 0 {
        event.timestamp.saturating_mul(1000)
    } else {
        event.received_at as i64
    };
    let mut rec = json!({
        "ts": ts,
        "kind": event_kind(&event.topic),
        "topic": event.topic,
        "platform": event.platform,
        "adapter": event.adapter,
        "login_id": event.login_id,
        "self_id": event.self_id,
        "channel_id": event.channel_id,
        "group_id": group_id,
        "group_name": if is_group { group_name } else { String::new() },
        "user_id": user_id,
        "user_name": user_name,
        "operator_id": operator_id,
        "operator_name": operator_name,
        "title": title,
        "text": text,
        "message_id": event.message_id,
        "reply_to": event.reply_to.clone().unwrap_or_default(),
        "segments": segments,
        "meta": Value::Object(meta),
    });
    // 群成员事件的目标就是成员本人；好友事件也是对方。
    if event.topic != "message.created" {
        rec["target_id"] = rec["user_id"].clone();
        rec["target_name"] = rec["user_name"].clone();
    }
    Some(rec)
}

impl EventLog {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join("events.jsonl");
        let records = load_recent(&path);
        let max_id = records
            .iter()
            .filter_map(|r| r.get("id").and_then(Value::as_u64))
            .max()
            .unwrap_or(0);
        let mut group_names = HashMap::new();
        let mut user_names = HashMap::new();
        for r in &records {
            let gid = r.get("group_id").and_then(Value::as_str).unwrap_or("");
            let gname = r.get("group_name").and_then(Value::as_str).unwrap_or("");
            if !gid.is_empty() && !gname.is_empty() && gname != gid {
                group_names.insert(gid.to_string(), gname.to_string());
            }
            let uid = r.get("user_id").and_then(Value::as_str).unwrap_or("");
            let uname = r.get("user_name").and_then(Value::as_str).unwrap_or("");
            if !uid.is_empty() && !uname.is_empty() && uname != uid {
                user_names.insert(uid.to_string(), uname.to_string());
            }
        }
        let file_len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let (tx, _) = broadcast::channel(512);
        Self {
            inner: Mutex::new(Inner {
                path,
                file: None,
                file_len,
                records,
                group_names,
                user_names,
            }),
            next_id: AtomicU64::new(max_id + 1),
            tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    pub fn latest_id(&self) -> u64 {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .records
            .back()
            .and_then(|r| r.get("id").and_then(Value::as_u64))
            .unwrap_or(0)
    }

    pub fn record(&self, mut rec: Value) -> Value {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        rec["id"] = json!(id);
        if rec.get("ts").and_then(Value::as_i64).unwrap_or(0) <= 0 {
            rec["ts"] = json!(now_ms());
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        // 记住群名与成员名，后续机器人动作/发出消息可直接复用人类可读名称。
        let gid = rec
            .get("group_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let gname = rec
            .get("group_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !gid.is_empty() && !gname.is_empty() && gname != gid {
            inner.group_names.insert(gid.clone(), gname);
        } else if !gid.is_empty()
            && let Some(name) = inner.group_names.get(&gid)
        {
            rec["group_name"] = json!(name);
        }
        let uid = rec
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let uname = rec
            .get("user_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if !uid.is_empty() && !uname.is_empty() && uname != uid {
            inner.user_names.insert(uid.clone(), uname);
        } else if !uid.is_empty()
            && let Some(name) = inner.user_names.get(&uid)
        {
            rec["user_name"] = json!(name);
        }
        for (id_key, name_key) in [
            ("target_id", "target_name"),
            ("operator_id", "operator_name"),
        ] {
            let tid = rec
                .get(id_key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if tid.is_empty() {
                continue;
            }
            let empty = rec
                .get(name_key)
                .and_then(Value::as_str)
                .is_none_or(|s| s.is_empty() || s == tid);
            if empty {
                if let Some(name) = inner.user_names.get(&tid) {
                    rec[name_key] = json!(name);
                }
            } else if let Some(name) = rec.get(name_key).and_then(Value::as_str) {
                inner
                    .user_names
                    .entry(tid)
                    .or_insert_with(|| name.to_string());
            }
        }
        if let Some(Value::Object(target)) = rec.get_mut("meta") {
            let media = target.get("media").and_then(Value::as_str).unwrap_or("");
            if !media.is_empty() {
                let kind = if media == "sticker" || media == "image" {
                    "image"
                } else {
                    media
                };
                rec["segments"] = json!([kind]);
            }
        }
        if inner.records.len() >= EVENT_CAP {
            inner.records.pop_front();
        }
        inner.records.push_back(rec.clone());
        let line = serde_json::to_string(&rec).unwrap_or_default();
        if line.len() as u64 + inner.file_len > EVENT_FILE_MAX {
            // 轮转：保留上一份作为 events.old.jsonl，避免日志目录无限增长。
            inner.file = None;
            if let Some(dir) = inner.path.parent() {
                let _ = std::fs::rename(&inner.path, dir.join("events.old.jsonl"));
            }
            inner.file_len = 0;
        }
        if inner.file.is_none() {
            if let Some(parent) = inner.path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            inner.file = open_append(&inner.path);
        }
        if let Some(file) = inner.file.as_mut()
            && writeln!(file, "{line}").is_ok()
        {
            inner.file_len += line.len() as u64 + 1;
        }
        drop(inner);
        let _ = self.tx.send(rec.clone());
        rec
    }

    pub fn query(&self, q: &EventsQuery) -> Value {
        self.query_with_catalog(q, &acumen_contract::PlatformCatalog::new())
    }

    pub fn query_with_catalog(
        &self,
        q: &EventsQuery,
        catalog: &acumen_contract::PlatformCatalog,
    ) -> Value {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let limit = q.limit.clamp(1, 5000);
        let kind = q.kind.trim().to_ascii_lowercase();
        let query = q.q.trim().to_lowercase();
        let platform = q.platform.trim().to_ascii_lowercase();
        let group = q.group.trim().to_string();
        let mut counts = serde_json::Map::new();
        for key in [
            "all", "message", "outbound", "notice", "action", "request", "event",
        ] {
            counts.insert(key.to_string(), json!(0u64));
        }
        let mut matched: Vec<&Value> = Vec::new();
        for rec in &inner.records {
            let k = rec.get("kind").and_then(Value::as_str).unwrap_or("event");
            if let Some(slot) = counts.get_mut(k) {
                let n = slot.as_u64().unwrap_or(0);
                *slot = json!(n + 1);
            }
            if let Some(slot) = counts.get_mut("all") {
                let n = slot.as_u64().unwrap_or(0);
                *slot = json!(n + 1);
            }
            if let Some(after) = q.after_id
                && rec.get("id").and_then(Value::as_u64).unwrap_or(0) <= after
            {
                continue;
            }
            if !kind.is_empty() && kind != "all" && k != kind {
                continue;
            }
            if !platform.is_empty() {
                let want = catalog.canonical_or_lower(&platform);
                let p = rec.get("platform").and_then(Value::as_str).unwrap_or("");
                let have = catalog.canonical_or_lower(p);
                if have != want
                    && !p
                        .to_ascii_lowercase()
                        .contains(&platform.to_ascii_lowercase())
                {
                    continue;
                }
            }
            if !group.is_empty() {
                let gid = rec.get("group_id").and_then(Value::as_str).unwrap_or("");
                let cid = rec.get("channel_id").and_then(Value::as_str).unwrap_or("");
                if gid != group && cid != group {
                    continue;
                }
            }
            if !query.is_empty() {
                let mut hay = String::new();
                for key in [
                    "text",
                    "group_name",
                    "group_id",
                    "user_name",
                    "user_id",
                    "operator_name",
                    "operator_id",
                    "title",
                    "topic",
                    "feature",
                    "platform",
                    "message_id",
                ] {
                    if let Some(s) = rec.get(key).and_then(Value::as_str) {
                        hay.push_str(s);
                        hay.push(' ');
                    }
                }
                if let Some(meta) = rec.get("meta") {
                    hay.push_str(&meta.to_string());
                }
                if !hay.to_lowercase().contains(&query) {
                    continue;
                }
            }
            matched.push(rec);
        }
        let total = inner.records.len();
        let latest_id = inner
            .records
            .back()
            .and_then(|r| r.get("id").and_then(Value::as_u64))
            .unwrap_or(0);
        let events: Vec<Value> = if q.after_id.is_some() {
            matched.into_iter().take(limit).cloned().collect()
        } else {
            let skip = matched.len().saturating_sub(limit);
            matched.into_iter().skip(skip).cloned().collect()
        };
        json!({
            "ok": true,
            "events": events,
            "total": total,
            "returned": events.len(),
            "latest_id": latest_id,
            "counts": Value::Object(counts),
        })
    }
}

fn open_append(path: &Path) -> Option<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).ok()
}

fn load_recent(path: &Path) -> VecDeque<Value> {
    let mut out = VecDeque::new();
    let Ok(meta) = std::fs::metadata(path) else {
        return out;
    };
    if meta.len() == 0 {
        return out;
    }
    let Ok(mut file) = File::open(path) else {
        return out;
    };
    // 只读末尾 8 MiB 内、最多最近 8000 行，避免重启时整份轮转文件阻塞启动。
    let mut bytes = Vec::new();
    if meta.len() > EVENT_FILE_MAX {
        use std::io::{Seek, SeekFrom};
        let _ = file.seek(SeekFrom::End(-(EVENT_FILE_MAX as i64 / 2)));
    }
    let _ = file.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines().rev().take(EVENT_CAP * 2) {
        let Ok(mut rec) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if rec.get("id").and_then(Value::as_u64).is_none() {
            continue;
        }
        if rec.get("kind").and_then(Value::as_str).is_none() {
            rec["kind"] = json!("event");
        }
        out.push_front(rec);
        if out.len() >= EVENT_CAP {
            break;
        }
    }
    out
}

pub fn outbound(
    app: &App,
    grant: &Grant,
    channel: &str,
    group_id: Option<&str>,
    target_user: Option<&str>,
    text: &str,
    feature: &str,
    media_kind: &str,
    ids: &[String],
    reply_to: Option<&str>,
) {
    let (display, media) = if let Some(name) = text.strip_prefix("__file__:") {
        (clean_text(name), media_kind)
    } else {
        (clean_text(text), media_kind)
    };
    let gid = group_id.unwrap_or("").to_string();
    let ts = now_ms() as i64;
    let _ = app.events.record(json!({
        "ts": ts,
        "kind": "outbound",
        "topic": "message.sent",
        "platform": grant.platform,
        "adapter": grant.adapter,
        "login_id": grant.login_id,
        "self_id": grant.self_id,
        "channel_id": channel,
        "group_id": gid,
        "user_id": grant.self_id,
        "user_name": "知微",
        "target_id": target_user.unwrap_or(""),
        "text": display,
        "message_id": ids.first().cloned().unwrap_or_default(),
        "reply_to": reply_to.unwrap_or(""),
        "feature": feature,
        "segments": if media.is_empty() || media == "text" { json!([]) } else { json!([if media == "sticker" { "image" } else { media }]) },
        "meta": {"feature": feature, "media": media, "message_ids": ids},
    }));
}

pub fn action(
    app: &App,
    grant: &Grant,
    group_id: &str,
    topic: &str,
    target_id: &str,
    title: &str,
    meta: Value,
) {
    let mut meta = if meta.is_object() { meta } else { json!({}) };
    if let Some(obj) = meta.as_object_mut() {
        obj.insert("feature".into(), json!(grant.feature));
    }
    let gid = if group_id.is_empty() {
        grant.group_id.clone().unwrap_or_default()
    } else {
        group_id.to_string()
    };
    let ts = now_ms() as i64;
    let _ = app.events.record(json!({
        "ts": ts,
        "kind": "action",
        "topic": topic,
        "platform": grant.platform,
        "adapter": grant.adapter,
        "login_id": grant.login_id,
        "self_id": grant.self_id,
        "channel_id": if gid.is_empty() { grant.channel_id.clone() } else { gid.clone() },
        "group_id": gid,
        "user_id": grant.self_id,
        "user_name": "知微",
        "target_id": target_id,
        "title": clean_text(title),
        "feature": grant.feature,
        "meta": meta,
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_log_roundtrip_filters_and_persists() {
        let dir = std::env::temp_dir().join(format!("acumen-events-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let log = EventLog::new(&dir);
        log.record(json!({"ts": 1000, "kind": "message", "topic": "message.created", "group_id": "g1", "group_name": "测试群", "user_id": "u1", "user_name": "小明", "text": "你好"}));
        log.record(json!({"ts": 2000, "kind": "notice", "topic": "notice.group_increase", "group_id": "g1", "user_id": "u2", "user_name": "小红"}));
        log.record(json!({"ts": 3000, "kind": "outbound", "topic": "message.sent", "group_id": "g1", "user_id": "bot", "text": "收到", "feature": "echo"}));
        assert_eq!(log.latest_id(), 3);
        let all = log.query(&EventsQuery {
            limit: 100,
            after_id: None,
            kind: String::new(),
            q: String::new(),
            platform: String::new(),
            group: String::new(),
        });
        assert_eq!(all["events"].as_array().unwrap().len(), 3);
        assert_eq!(all["events"][1]["group_name"], "测试群");
        let only = log.query(&EventsQuery {
            limit: 100,
            after_id: None,
            kind: "notice".into(),
            q: String::new(),
            platform: String::new(),
            group: "g1".into(),
        });
        assert_eq!(only["events"].as_array().unwrap().len(), 1);
        assert_eq!(only["counts"]["message"], 1);
        let after = log.query(&EventsQuery {
            limit: 100,
            after_id: Some(2),
            kind: String::new(),
            q: String::new(),
            platform: String::new(),
            group: String::new(),
        });
        assert_eq!(after["events"].as_array().unwrap().len(), 1);
        assert_eq!(after["events"][0]["feature"], "echo");
        let found = log.query(&EventsQuery {
            limit: 100,
            after_id: None,
            kind: String::new(),
            q: "小红".into(),
            platform: String::new(),
            group: String::new(),
        });
        assert_eq!(found["events"].as_array().unwrap().len(), 1);
        // 重新打开后从 JSONL 恢复，并记住群名。
        let log2 = EventLog::new(&dir);
        let restored = log2.query(&EventsQuery {
            limit: 100,
            after_id: None,
            kind: String::new(),
            q: String::new(),
            platform: String::new(),
            group: String::new(),
        });
        assert_eq!(restored["events"].as_array().unwrap().len(), 3);
        assert_eq!(log2.latest_id(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_only_message_does_not_leak_raw_satori_xml() {
        let event = InboundEvent {
            topic: "message.created".into(),
            platform: "red".into(),
            adapter: "satori-qq".into(),
            login_id: "red:1".into(),
            group_id: Some("g1".into()),
            channel_id: "g1".into(),
            user_id: "u1".into(),
            text: String::new(),
            segments: json!([{"type": "image", "data": {"src": "internal:red/1/_tmp/a.image"}}]),
            raw: json!({"message": {"content": "<img src=\"internal:red/1/_tmp/a.image\" summary=\"[动画表情]\"/>"}}),
            ..Default::default()
        };
        let rec = inbound_record(&event).expect("record");
        assert_eq!(rec["text"], "");
        assert_eq!(rec["segments"][0], "image");
    }
}
