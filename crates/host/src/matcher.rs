use crate::app::{App, Grant};
use crate::event::InboundEvent;
use crate::runtime::Worker;
use crate::util::now_ms;
use acumen_proto::ProtoError;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

struct Waiter {
    wait_id: String,
    feature: String,
    worker_id: u64,
    login_id: Option<String>,
    platform: Option<String>,
    channel_id: Option<String>,
    group_id: Option<String>,
    user_id: Option<String>,
    topics: Vec<String>,
    text_prefix: Option<String>,
    text_contains: Option<String>,
    expires_at: u64,
    passthrough: bool,
    tx: Option<oneshot::Sender<InboundEvent>>,
    source: InboundEvent,
}

pub struct Matcher {
    next_id: AtomicU64,
    waiters: Mutex<Vec<Waiter>>,
}

fn opt_string(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

impl Matcher {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            waiters: Mutex::new(Vec::new()),
        }
    }

    fn matches(waiter: &Waiter, event: &InboundEvent) -> bool {
        if waiter.topics.is_empty() {
            if event.topic != "message.created" {
                return false;
            }
        } else if !waiter.topics.iter().any(|t| t == "*" || t == &event.topic) {
            return false;
        }
        if waiter
            .login_id
            .as_deref()
            .is_some_and(|v| v != event.login_id)
        {
            return false;
        }
        if waiter
            .platform
            .as_deref()
            .is_some_and(|v| v != event.platform)
        {
            return false;
        }
        if waiter
            .channel_id
            .as_deref()
            .is_some_and(|v| v != event.channel_id)
        {
            return false;
        }
        if waiter
            .group_id
            .as_deref()
            .is_some_and(|g| event.group_id.as_deref() != Some(g) && event.channel_id != g)
        {
            return false;
        }
        if waiter
            .user_id
            .as_deref()
            .is_some_and(|u| event.user_id != u)
        {
            return false;
        }
        if let Some(prefix) = &waiter.text_prefix {
            if !event.text.trim_start().starts_with(prefix.as_str()) {
                return false;
            }
        }
        if let Some(needle) = &waiter.text_contains {
            if !event.text.contains(needle.as_str()) {
                return false;
            }
        }
        true
    }

    fn register(
        &self,
        worker: &Arc<Worker>,
        grant: &Grant,
        params: &Value,
        tx: Option<oneshot::Sender<InboundEvent>>,
    ) -> Result<(String, u64), ProtoError> {
        let timeout_ms = params
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(60_000)
            .clamp(100, 300_000);
        let group = opt_string(params, "group_id").or_else(|| grant.group_id.clone());
        if grant.group_id.is_some()
            && group != grant.group_id
            && !worker.manifest.requires_permission("broadcast")
        {
            return Err(ProtoError::new(
                "cross_group_denied",
                "matcher group outside grant",
            ));
        }
        let channel = opt_string(params, "channel_id").or_else(|| {
            if grant.group_id.is_some() {
                None
            } else {
                Some(grant.channel_id.clone())
            }
        });
        if grant.group_id.is_none()
            && channel.as_deref().is_some_and(|c| c != grant.channel_id)
            && !worker.manifest.requires_permission("broadcast")
        {
            return Err(ProtoError::new(
                "cross_channel_denied",
                "matcher channel outside grant",
            ));
        }
        let login_id = opt_string(params, "login_id").or_else(|| {
            if grant.login_id.is_empty() {
                None
            } else {
                Some(grant.login_id.clone())
            }
        });
        let topics: Vec<String> = params
            .get("topics")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let wait_id = format!("mw-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let expires_at = now_ms() + timeout_ms;
        let src_channel = channel
            .clone()
            .or_else(|| {
                if !grant.channel_id.is_empty() {
                    Some(grant.channel_id.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| group.clone().unwrap_or_default());
        let source = InboundEvent {
            topic: "matcher.expired".into(),
            event_id: format!("matcher:{wait_id}"),
            platform: grant.platform.clone(),
            adapter: grant.adapter.clone(),
            login_id: grant.login_id.clone(),
            self_id: grant.self_id.clone(),
            channel_id: src_channel,
            group_id: group.clone(),
            user_id: opt_string(params, "user_id").unwrap_or_else(|| grant.actor.user_id.clone()),
            message_id: String::new(),
            text: String::new(),
            reply_to: None,
            segments: Value::Null,
            raw: json!({}),
            timestamp: crate::util::now_secs() as i64,
            received_at: now_ms(),
            is_self: false,
            manual_self: false,
            actor: Some(grant.actor.clone()),
            call_chain: Vec::new(),
            skip_features: Vec::new(),
            session_id: grant.session_id.clone(),
            session_epoch: grant.session_epoch,
            sequence: 0,
            echo_of: None,
            late_session: false,

            user_official: false,
        };
        self.waiters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(Waiter {
                wait_id: wait_id.clone(),
                feature: worker.feature.clone(),
                worker_id: worker.worker_id,
                login_id,
                platform: opt_string(params, "platform").or_else(|| {
                    if grant.platform.is_empty() {
                        None
                    } else {
                        Some(grant.platform.clone())
                    }
                }),
                channel_id: channel,
                group_id: group,
                user_id: opt_string(params, "user_id"),
                topics,
                text_prefix: opt_string(params, "text_prefix"),
                text_contains: opt_string(params, "text_contains"),
                expires_at,
                passthrough: params
                    .get("passthrough")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                tx,
                source,
            });
        Ok((wait_id, expires_at))
    }

    pub fn submit(
        &self,
        worker: &Arc<Worker>,
        grant: &Grant,
        params: &Value,
    ) -> Result<Value, ProtoError> {
        let (wait_id, expires_at) = self.register(worker, grant, params, None)?;
        Ok(json!({"wait_id": wait_id, "expires_at": expires_at}))
    }

    /// 定时扫描到期的一次性等待，通知对应插件 matcher.expired（验证超时留档等）。
    pub fn expire(self: &Arc<Self>, app: &Arc<App>) {
        let now = now_ms();
        let mut expired: Vec<Waiter> = Vec::new();
        {
            let mut waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
            let mut keep = Vec::new();
            for w in waiters.drain(..) {
                if w.expires_at <= now {
                    if w.tx.is_none() && app.supervisor.is_active(&w.feature, w.worker_id) {
                        expired.push(w);
                    }
                } else {
                    keep.push(w);
                }
            }
            *waiters = keep;
        }
        for w in expired {
            let data = json!({"wait_id": w.wait_id, "feature": w.feature});
            app.supervisor
                .notify_for_event(app, &w.feature, "matcher.expired", data, &w.source);
        }
    }

    pub fn cancel(&self, feature: &str, wait_id: &str) -> bool {
        let mut waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        let before = waiters.len();
        waiters.retain(|w| !(w.wait_id == wait_id && w.feature == feature));
        waiters.len() != before
    }

    pub async fn wait_for(
        &self,
        worker: &Arc<Worker>,
        grant: &Grant,
        params: &Value,
        timeout_ms: u64,
    ) -> Result<Value, ProtoError> {
        let (tx, rx) = oneshot::channel();
        let mut merged = params.clone();
        if let Some(obj) = merged.as_object_mut() {
            obj.insert("timeout_ms".into(), json!(timeout_ms.clamp(100, 15_000)));
        }
        let (wait_id, _) = self.register(worker, grant, &merged, Some(tx))?;
        let limit = timeout_ms.clamp(100, 15_000);
        let outcome = tokio::time::timeout(std::time::Duration::from_millis(limit), rx).await;
        match outcome {
            Ok(Ok(event)) => Ok(json!({"event": event})),
            _ => {
                self.cancel(&worker.feature, &wait_id);
                Ok(json!({"event": Value::Null}))
            }
        }
    }

    pub fn consume(&self, app: &Arc<App>, event: &InboundEvent) -> bool {
        let now = now_ms();
        let mut matched: Option<Waiter> = None;
        {
            let mut waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
            waiters.retain(|w| w.expires_at > now);
            let mut dead: Vec<String> = Vec::new();
            let mut found_index: Option<usize> = None;
            for (index, waiter) in waiters.iter().enumerate() {
                if !Self::matches(waiter, event) {
                    continue;
                }
                if Self::target_alive(app, waiter) {
                    found_index = Some(index);
                    break;
                }
                dead.push(waiter.wait_id.clone());
            }
            if !dead.is_empty() {
                waiters.retain(|w| !dead.contains(&w.wait_id));
            }
            if let Some(index) = found_index {
                matched = Some(waiters.remove(index));
            }
        }
        let Some(waiter) = matched else {
            return false;
        };
        if let Some(tx) = waiter.tx {
            let _ = tx.send(event.clone());
            return true;
        }
        let passthrough = waiter.passthrough;
        let payload = json!({
            "wait_id": waiter.wait_id,
            "feature": waiter.feature,
            "event": serde_json::to_value(event).unwrap_or(Value::Null),
        });
        app.supervisor
            .notify_for_event(app, &waiter.feature, "matcher.matched", payload, event);
        !passthrough
    }

    fn target_alive(app: &Arc<App>, waiter: &Waiter) -> bool {
        if waiter.tx.is_some() {
            return true;
        }
        app.supervisor.is_active(&waiter.feature, waiter.worker_id)
    }

    pub fn drop_worker(&self, feature: &str, worker_id: u64) {
        let mut waiters = self.waiters.lock().unwrap_or_else(|e| e.into_inner());
        waiters.retain(|w| !(w.feature == feature && w.worker_id == worker_id));
    }

    pub fn waiting_count(&self) -> usize {
        self.waiters.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}
