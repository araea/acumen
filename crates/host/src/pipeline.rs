use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::dispatch::{FlowRecord, Metrics};
use crate::event::InboundEvent;
use crate::index::{Candidate, CommandMatch, EventFacts, Index};
use acumen_proto::ProtoError;
use acumen_sdk::{Actor, EventAction, EventEnvelope, EventResult, ParsedCommand};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::Instant;
use tokio::sync::mpsc;

pub fn event_timeout_ms() -> u64 {
    static TIMEOUT: OnceLock<u64> = OnceLock::new();
    *TIMEOUT.get_or_init(|| {
        crate::util::env_var("ACUMEN_EVENT_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(20_000)
            .clamp(100, 180_000)
    })
}

struct FlowBuilder {
    event_id: String,
    topic: String,
    hooks: Vec<String>,
    candidates: usize,
    sync_calls: usize,
    observe_enqueued: usize,
    features: Vec<String>,
    observe_features: Vec<String>,
    queue_ms: u64,
    route_us: u64,
    handler_ms: u64,
    started_ms: u64,
    outcome: String,
}

impl FlowBuilder {
    fn new(event: &InboundEvent) -> Self {
        let now = crate::util::now_ms();
        Self {
            event_id: event.event_id.clone(),
            topic: event.topic.clone(),
            hooks: Vec::new(),
            candidates: 0,
            sync_calls: 0,
            observe_enqueued: 0,
            features: Vec::new(),
            observe_features: Vec::new(),
            queue_ms: now.saturating_sub(event.received_at),
            route_us: 0,
            handler_ms: 0,
            started_ms: now,
            outcome: "continue".into(),
        }
    }

    fn note_hook(&mut self, hook: &str) {
        if !self.hooks.iter().any(|h| h == hook) {
            self.hooks.push(hook.to_string());
        }
    }

    fn finish(self, app: &App) {
        let total_ms = crate::util::now_ms().saturating_sub(self.started_ms);
        app.metrics.record_flow(FlowRecord {
            event_id: self.event_id,
            topic: self.topic,
            hook: self.hooks.join("+"),
            candidates: self.candidates,
            sync_calls: self.sync_calls,
            observe_enqueued: self.observe_enqueued,
            features: self.features,
            observe_features: self.observe_features,
            queue_ms: self.queue_ms,
            route_us: self.route_us,
            handler_ms: self.handler_ms,
            total_ms,
            outcome: self.outcome,
        });
    }
}

impl App {
    pub fn start_pipeline(self: &Arc<App>) -> mpsc::Sender<InboundEvent> {
        let (tx, mut rx) = mpsc::channel::<InboundEvent>(1024);
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut sessions: HashMap<String, mpsc::Sender<InboundEvent>> = HashMap::new();
            while let Some(event) = rx.recv().await {
                let Some(app) = weak.upgrade() else {
                    break;
                };
                let key = format!("{}:{}", event.login_id, event.channel_id);
                let sender = sessions.entry(key.clone()).or_insert_with(|| {
                    let (stx, mut srx) = mpsc::channel::<InboundEvent>(256);
                    let app2 = app.clone();
                    tokio::spawn(async move {
                        while let Some(ev) = srx.recv().await {
                            app2.clone().process_event(ev).await;
                        }
                    });
                    stx
                });
                if let Err(error) = sender.try_send(event) {
                    if matches!(error, mpsc::error::TrySendError::Closed(_)) {
                        sessions.remove(&key);
                    } else {
                        app.metrics.note_event_dropped("session_queue_full");
                        app.log_line("session event queue full; dropped event");
                    }
                }
            }
        });
        self.set_event_sender(tx.clone());
        tx
    }

    fn record_message(&self, event: &InboundEvent) -> Result<bool, String> {
        let _write_guard = self.db_write.lock().unwrap_or_else(|e| e.into_inner());
        if event.event_id.is_empty() || event.event_id.starts_with("proxy:") {
            return Ok(true);
        }
        let payload: String = event.raw.to_string().chars().take(16000).collect();
        let feat = classify_message(event);
        let reply_user = if let Some(reply_id) = feat.reply_id.as_deref() {
            let rows = if let Some(group) = event.group_id.as_deref().filter(|g| !g.is_empty()) {
                self.db.query("SELECT user_id FROM messages WHERE message_id = ? AND group_id = ? ORDER BY timestamp DESC, id DESC LIMIT 1",
                    &[SqlVal::Text(reply_id.to_string()), SqlVal::Text(group.to_string())])
            } else {
                self.db.query("SELECT user_id FROM messages WHERE message_id = ? AND channel_id = ? ORDER BY timestamp DESC, id DESC LIMIT 1",
                    &[SqlVal::Text(reply_id.to_string()), SqlVal::Text(event.channel_id.clone())])
            };
            rows.ok()
                .and_then(|r| {
                    r.first()
                        .and_then(|row| row.first())
                        .map(|v| v.as_str().to_string())
                })
                .filter(|u| !u.is_empty())
                .unwrap_or_default()
        } else {
            String::new()
        };
        self.db.exec("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<bool, String> {
            let changes = self.db.execute(
                "INSERT OR IGNORE INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at, msg_chars, image_count, is_anim, is_voice, is_video, face_count, mention_count, reply_user) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    SqlVal::Text(event.event_id.clone()), SqlVal::Text(event.platform.clone()),
                    SqlVal::Text(event.adapter.clone()), SqlVal::Text(event.login_id.clone()),
                    SqlVal::Text(event.self_id.clone()), SqlVal::Text(event.channel_id.clone()),
                    SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.user_id.clone()),
                    SqlVal::Text(event.message_id.clone()), SqlVal::Text(event.text.clone()),
                    SqlVal::Text(payload), SqlVal::Int(event.timestamp), SqlVal::Int(event.received_at as i64),
                    SqlVal::Int(feat.chars), SqlVal::Int(feat.images), SqlVal::Int(feat.anim),
                    SqlVal::Int(feat.voice), SqlVal::Int(feat.video), SqlVal::Int(feat.face),
                    SqlVal::Int(feat.mentions.len() as i64), SqlVal::Text(reply_user.clone()),
                ],
            )?;
            if changes > 0 && !event.is_self {
                for (to_user, to_name) in &feat.mentions {
                    let _ = self.db.execute(
                        "INSERT INTO message_mentions(ts, platform, login_id, group_id, channel_id, message_id, from_user, to_user, to_name) VALUES(?,?,?,?,?,?,?,?,?)",
                        &[SqlVal::Int(event.timestamp), SqlVal::Text(event.platform.clone()), SqlVal::Text(event.login_id.clone()),
                          SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.channel_id.clone()),
                          SqlVal::Text(event.message_id.clone()), SqlVal::Text(event.user_id.clone()),
                          SqlVal::Text(to_user.clone()), SqlVal::Text(to_name.clone())],
                    );
                }
                let day = chrono::DateTime::from_timestamp(event.timestamp, 0)
                    .unwrap_or_else(chrono::Utc::now)
                    .with_timezone(&chrono::FixedOffset::east_opt(8 * 3600).unwrap())
                    .format("%Y-%m-%d")
                    .to_string();
                self.db.execute(
                    "INSERT INTO daily_stats(day, platform, channel_id, group_id, user_id, count) VALUES(?,?,?,?,?,1) ON CONFLICT(day, platform, channel_id, user_id) DO UPDATE SET count = count + 1",
                    &[
                        SqlVal::Text(day), SqlVal::Text(event.platform.clone()), SqlVal::Text(event.channel_id.clone()),
                        SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.user_id.clone()),
                    ],
                )?;
            }
            Ok(changes > 0)
        })();
        match result {
            Ok(inserted) => {
                self.db.exec("COMMIT")?;
                if inserted {
                    self.search.notify();
                }
                Ok(inserted)
            }
            Err(error) => {
                let _ = self.db.exec("ROLLBACK");
                Err(error)
            }
        }
    }

    fn record_ban_notice(&self, event: &InboundEvent) {
        if event.topic != "notice.group_ban" {
            return;
        }
        let raw = &event.raw;
        let guild = event
            .group_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| raw.pointer("/guild/id").map(scalar_id).unwrap_or_default());
        let user = if event.user_id.is_empty() {
            raw.pointer("/user/id").map(scalar_id).unwrap_or_default()
        } else {
            event.user_id.clone()
        };
        if guild.is_empty() || user.is_empty() || user == "0" {
            return;
        }
        let lift = raw.get("sub_type").and_then(Value::as_str) == Some("lift_ban")
            || raw.pointer("/_data/duration").and_then(Value::as_i64) == Some(0);
        let unknown = raw
            .pointer("/_data/duration_unknown")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dur_ms = raw
            .pointer("/_data/duration")
            .and_then(Value::as_i64)
            .or_else(|| raw.get("duration").and_then(Value::as_i64));
        let duration = if lift {
            0
        } else if unknown || dur_ms.is_none() {
            -1
        } else {
            let secs = dur_ms.unwrap_or(0) / 1000;
            if secs <= 1 { -1 } else { secs }
        };
        let operator = raw
            .pointer("/operator/id")
            .map(scalar_id)
            .or_else(|| raw.get("operator_id").map(scalar_id))
            .unwrap_or_default();
        let time = if event.timestamp > 0 {
            event.timestamp
        } else {
            crate::util::now_secs()
        };
        let _write_guard = self.db_write.lock().unwrap_or_else(|e| e.into_inner());
        let dup = self.db.query(
            "SELECT 1 FROM member_bans WHERE guild_id = ? AND user_id = ? AND duration = ? AND time BETWEEN ? AND ? LIMIT 1",
            &[SqlVal::Text(guild.clone()), SqlVal::Text(user.clone()), SqlVal::Int(duration), SqlVal::Int(time - 3), SqlVal::Int(time + 3)],
        ).map(|r| !r.is_empty()).unwrap_or(false);
        if dup {
            return;
        }
        let _ = self.db.execute(
            "INSERT INTO member_bans(guild_id, user_id, operator_id, duration, time) VALUES(?,?,?,?,?)",
            &[SqlVal::Text(guild), SqlVal::Text(user), SqlVal::Text(operator), SqlVal::Int(duration), SqlVal::Int(time)],
        );
    }

    pub async fn process_event(self: Arc<App>, mut event: InboundEvent) -> EventResult {
        if let Some(record) = crate::eventlog::inbound_record(&event) {
            self.events.record(record);
        }
        let mut flow = FlowBuilder::new(&event);
        let result = self
            .clone()
            .process_event_inner(&mut event, &mut flow)
            .await;
        match result.action {
            EventAction::Consume => flow.outcome = "consume".into(),
            EventAction::Stop => flow.outcome = "stop".into(),
            EventAction::Continue => {}
        }
        flow.finish(&self);
        result
    }

    async fn process_event_inner(
        self: &Arc<App>,
        event: &mut InboundEvent,
        flow: &mut FlowBuilder,
    ) -> EventResult {
        if event.topic == "notice.group_ban" {
            self.record_ban_notice(event);
        }
        if event.topic == "message.created" {
            if let Some(group) = &event.group_id {
                if !self
                    .config
                    .read()
                    .unwrap()
                    .global_filter
                    .allows_target(&event.platform, group)
                {
                    flow.outcome = "filtered".into();
                    return EventResult::default();
                }
            }
            match self.record_message(event) {
                Ok(true) => {}
                Ok(false) => {
                    flow.outcome = "duplicate".into();
                    return EventResult::default();
                }
                Err(error) => self.log_line(&format!("record message failed: {error}")),
            }
            if event.is_self {
                return EventResult::default();
            }
        }
        let index = self.index();
        let mut command: Option<CommandMatch> = if event.topic == "message.created" {
            index.parse_command(&event.text)
        } else {
            None
        };
        if event.topic == "message.created" && self.matcher.consume(self, event) {
            flow.outcome = "matcher_consumed".into();
            let routes = index.candidates("receive", event, command.as_ref());
            for candidate in routes {
                self.supervisor.notify(
                    &candidate.feature,
                    "event_consumed",
                    json!({
                        "event_id": event.event_id, "login_id": event.login_id,
                        "channel_id": event.channel_id, "group_id": event.group_id
                    }),
                );
            }
            return EventResult {
                action: EventAction::Consume,
                rewrite_text: None,
            };
        }
        let result = self
            .run_hook(&index, "receive", event, &mut command, flow)
            .await;
        if !matches!(result.action, EventAction::Continue) {
            return result;
        }
        self.run_hook(&index, "pipeline", event, &mut command, flow)
            .await
    }

    async fn run_hook(
        self: &Arc<App>,
        index: &Arc<Index>,
        hook: &str,
        event: &mut InboundEvent,
        command: &mut Option<CommandMatch>,
        flow: &mut FlowBuilder,
    ) -> EventResult {
        let route_started = Instant::now();
        let mut facts = EventFacts::from_event(event, index);
        let mut list: Vec<Candidate> = index.candidates_with(hook, &facts, event, command.as_ref());
        flow.route_us += route_started.elapsed().as_micros() as u64;
        let mut invoked: HashSet<String> = HashSet::new();
        let mut position = 0usize;
        loop {
            let mut picked: Option<Candidate> = None;
            while position < list.len() {
                let candidate = &list[position];
                position += 1;
                if invoked.contains(&candidate.feature) {
                    continue;
                }
                picked = Some(candidate.clone());
                break;
            }
            let Some(candidate) = picked else {
                break;
            };
            let feature = candidate.feature;
            if event.skip_features.iter().any(|f| f == &feature) {
                continue;
            }
            invoked.insert(feature.clone());
            flow.note_hook(hook);
            flow.candidates += 1;
            self.metrics.note_candidate(&feature);
            if candidate.observe {
                // 观察任务：无返回依赖，入有界异步队列；饱和显式丢弃计数，不阻塞主链路。
                if self
                    .observer
                    .enqueue(self, &feature, hook, event, command.clone())
                {
                    flow.observe_enqueued += 1;
                    flow.observe_features.push(feature);
                }
                continue;
            }
            // 同一功能此前排队的观察任务先完成，保持功能内事件顺序（跨功能仍并行）。
            if self.observer.flush(&feature).await {
                self.metrics.note_observe_flush_timeout(&feature);
                self.log_line(&format!("observe flush for {feature} exceeded {} ms; sync call proceeds without blocking", self.observer.flush_timeout_ms));
            }
            flow.features.push(feature.clone());
            flow.sync_calls += 1;
            let started = Instant::now();
            let outcome = self
                .invoke_feature(&feature, hook, event, command.as_ref(), event_timeout_ms())
                .await;
            flow.handler_ms += started.elapsed().as_millis() as u64;
            match outcome {
                Ok(result) => {
                    if let Some(text) = result.rewrite_text.clone() {
                        event.text = text;
                        *command = if event.topic == "message.created" {
                            index.parse_command(&event.text)
                        } else {
                            None
                        };
                        let route_started = Instant::now();
                        facts = EventFacts::from_event(event, index);
                        list = index.candidates_with(hook, &facts, event, command.as_ref());
                        flow.route_us += route_started.elapsed().as_micros() as u64;
                        position = 0;
                    }
                    if !matches!(result.action, EventAction::Continue) {
                        return result;
                    }
                }
                Err(error) => self.log_line(&format!("{hook} hook {feature} failed: {error}")),
            }
        }
        EventResult::default()
    }

    fn build_envelope(
        event: &InboundEvent,
        feature: &str,
        hook: &str,
        token: &str,
        worker: &crate::runtime::Worker,
        command: Option<&CommandMatch>,
    ) -> EventEnvelope {
        let mut actor = event.actor.clone().unwrap_or_else(|| Actor {
            user_id: event.user_id.clone(),
            login_id: event.login_id.clone(),
            platform: event.platform.clone(),
            channel_id: event.channel_id.clone(),
            group_id: event.group_id.clone(),
            on_behalf_of: None,
            call_chain: Vec::new(),
        });
        if actor.user_id.is_empty() {
            actor.user_id = event.user_id.clone();
        }
        if actor.call_chain.is_empty() {
            actor.call_chain.push(format!("event:{}", event.event_id));
        }
        let parsed = command
            .filter(|c| c.feature == feature)
            .map(|c| ParsedCommand {
                name: c.name.clone(),
                args: c.args.clone(),
                used: c.used.clone(),
                prefix: c.prefix.clone(),
            });
        EventEnvelope {
            event_id: event.event_id.clone(),
            token: token.to_string(),
            topic: event.topic.clone(),
            plugin_id: worker.package_id.clone(),
            feature: feature.to_string(),
            hook: hook.to_string(),
            generation: worker.generation,
            platform: event.platform.clone(),
            adapter: event.adapter.clone(),
            self_id: event.self_id.clone(),
            login_id: event.login_id.clone(),
            channel_id: event.channel_id.clone(),
            group_id: event.group_id.clone(),
            user_id: event.user_id.clone(),
            message_id: event.message_id.clone(),
            text: event.text.clone(),
            reply_to: event.reply_to.clone(),
            segments: event.segments.clone(),
            payload: event.raw.clone(),
            command: parsed,
            actor: Some(actor),
            timestamp: event.timestamp,
            received_at: event.received_at,
            invoked_at: crate::util::now_ms(),
        }
    }

    pub async fn invoke_feature(
        self: &Arc<App>,
        feature: &str,
        hook: &str,
        event: &InboundEvent,
        command: Option<&CommandMatch>,
        timeout_ms: u64,
    ) -> Result<EventResult, ProtoError> {
        let index = self.index();
        match index.features.get(feature) {
            None => {
                return Err(ProtoError::new(
                    "not_installed",
                    format!("feature {feature} is not installed"),
                ));
            }
            Some(entry) if !entry.enabled => {
                return Err(ProtoError::new(
                    "disabled",
                    format!("feature {feature} is disabled"),
                ));
            }
            Some(_) => {}
        }
        let worker = match self.supervisor.ensure(self, feature).await {
            Ok(worker) => worker,
            Err(error) => {
                self.metrics
                    .note_call_error(feature, error.code == "timeout");
                return Err(error);
            }
        };
        let mut actor = event.actor.clone().unwrap_or_else(|| Actor {
            user_id: event.user_id.clone(),
            login_id: event.login_id.clone(),
            platform: event.platform.clone(),
            channel_id: event.channel_id.clone(),
            group_id: event.group_id.clone(),
            on_behalf_of: None,
            call_chain: Vec::new(),
        });
        if actor.user_id.is_empty() {
            actor.user_id = event.user_id.clone();
        }
        if actor.call_chain.is_empty() {
            actor.call_chain.push(format!("event:{}", event.event_id));
        }
        let token = self.create_grant(Grant {
            feature: feature.to_string(),
            package_id: worker.package_id.clone(),
            worker_id: worker.worker_id,
            generation: worker.generation,
            login_id: event.login_id.clone(),
            platform: event.platform.clone(),
            adapter: event.adapter.clone(),
            self_id: event.self_id.clone(),
            channel_id: event.channel_id.clone(),
            group_id: event.group_id.clone(),
            actor: actor.clone(),
            event_id: event.event_id.clone(),
            topic: event.topic.clone(),
            trigger_message_id: event.message_id.clone(),
            allowed_targets: Vec::new(),
            created_at: crate::util::now_secs() as u64,
            job_id: None,
            deadline_at_ms: 0,
        });
        let envelope = Self::build_envelope(event, feature, hook, &token, &worker, command);
        self.metrics.note_call(feature);
        let result = worker
            .call(
                "handle_event",
                json!({"token": token, "event": envelope}),
                timeout_ms,
            )
            .await;
        self.revoke_grant(&token);
        match result {
            Ok(value) => {
                let inner = value.get("result").cloned().unwrap_or(Value::Null);
                Ok(serde_json::from_value::<EventResult>(inner).unwrap_or_default())
            }
            Err(error) => {
                self.metrics
                    .note_call_error(feature, error.code == "timeout");
                Err(error)
            }
        }
    }

    pub async fn invoke_feature_observe(
        self: &Arc<App>,
        feature: &str,
        hook: &str,
        event: &InboundEvent,
        command: Option<&CommandMatch>,
    ) -> Result<EventResult, ProtoError> {
        let timeout = self.observer.timeout_ms;
        self.invoke_feature(feature, hook, event, command, timeout)
            .await
    }
}

fn scalar_id(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

struct MsgFeatures {
    chars: i64,
    images: i64,
    anim: i64,
    voice: i64,
    video: i64,
    face: i64,
    mentions: Vec<(String, String)>,
    reply_id: Option<String>,
}

fn classify_message(event: &InboundEvent) -> MsgFeatures {
    let mut out = MsgFeatures {
        chars: 0,
        images: 0,
        anim: 0,
        voice: 0,
        video: 0,
        face: 0,
        mentions: Vec::new(),
        reply_id: event.reply_to.clone(),
    };
    let mut saw_text = false;
    if let Some(segments) = event.segments.as_array() {
        for seg in segments {
            let kind = seg.get("type").and_then(Value::as_str).unwrap_or("");
            let data = seg.get("data").cloned().unwrap_or(Value::Null);
            match kind {
                "text" => {
                    if let Some(t) = data.get("text").and_then(Value::as_str) {
                        saw_text = true;
                        out.chars += t.chars().count() as i64;
                    }
                }
                "at" => {
                    let id = data
                        .get("id")
                        .or_else(|| data.get("qq"))
                        .map(scalar_id)
                        .unwrap_or_default();
                    let name = data
                        .get("name")
                        .or_else(|| data.get("nick"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if !id.is_empty()
                        && !id.eq_ignore_ascii_case("all")
                        && !out.mentions.iter().any(|(seen, _)| *seen == id)
                    {
                        out.mentions.push((id, name));
                    }
                }
                "face" | "emoji" => {
                    out.face += 1;
                }
                "mface" => {
                    out.images += 1;
                    out.anim = 1;
                }
                "image" | "img" => {
                    out.images += 1;
                    let summary = data.get("summary").and_then(Value::as_str).unwrap_or("");
                    let sub_type = data
                        .get("sub_type")
                        .and_then(|v| {
                            v.as_i64()
                                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                        })
                        .unwrap_or(0);
                    if summary == "[动画表情]" || sub_type == 1 {
                        out.anim = 1;
                    }
                }
                "record" | "audio" => {
                    out.voice = 1;
                }
                "video" => {
                    out.video = 1;
                }
                "quote" | "reply" => {
                    let id = data.get("id").map(scalar_id).unwrap_or_default();
                    if !id.is_empty() && out.reply_id.is_none() {
                        out.reply_id = Some(id);
                    }
                }
                _ => {}
            }
        }
    }
    if !saw_text && out.chars == 0 {
        out.chars = event.text.chars().count() as i64;
    }
    out
}
