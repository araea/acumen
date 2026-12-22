use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::event::InboundEvent;
use acumen_proto::ProtoError;
use acumen_sdk::{Actor, EventAction, EventEnvelope, EventResult, ParsedCommand};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::mpsc;

impl App {
    pub fn start_pipeline(self: &Arc<App>) -> mpsc::Sender<InboundEvent> {
        let (tx, mut rx) = mpsc::channel::<InboundEvent>(1024);
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut sessions: HashMap<String, mpsc::Sender<InboundEvent>> = HashMap::new();
            while let Some(event) = rx.recv().await {
                let Some(app) = weak.upgrade() else { break; };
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
        if event.event_id.is_empty() {
            return Ok(true);
        }
        let payload: String = event.raw.to_string().chars().take(16000).collect();
        self.db.exec("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<bool, String> {
            let changes = self.db.execute(
                "INSERT OR IGNORE INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
                &[
                    SqlVal::Text(event.event_id.clone()), SqlVal::Text(event.platform.clone()),
                    SqlVal::Text(event.adapter.clone()), SqlVal::Text(event.login_id.clone()),
                    SqlVal::Text(event.self_id.clone()), SqlVal::Text(event.channel_id.clone()),
                    SqlVal::Text(event.group_id.clone().unwrap_or_default()), SqlVal::Text(event.user_id.clone()),
                    SqlVal::Text(event.message_id.clone()), SqlVal::Text(event.text.clone()),
                    SqlVal::Text(payload), SqlVal::Int(event.timestamp), SqlVal::Int(event.received_at as i64),
                ],
            )?;
            if changes > 0 && !event.is_self {
                let day = chrono::DateTime::from_timestamp(event.timestamp, 0)
                    .unwrap_or_else(chrono::Utc::now).format("%Y-%m-%d").to_string();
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
                Ok(inserted)
            }
            Err(error) => {
                let _ = self.db.exec("ROLLBACK");
                Err(error)
            }
        }
    }

    pub async fn process_event(self: Arc<App>, mut event: InboundEvent) -> EventResult {
        if event.topic == "message.created" {
            if let Some(group) = &event.group_id {
                if !self.config.read().unwrap().global_filter.allows(group) {
                    return EventResult::default();
                }
            }
            match self.record_message(&event) {
                Ok(true) => {}
                Ok(false) => return EventResult::default(),
                Err(error) => self.log_line(&format!("record message failed: {error}")),
            }
            if event.is_self {
                return EventResult::default();
            }
        }
        let index = self.index();
        let mut command: Option<crate::index::CommandMatch> = if event.topic == "message.created" {
            index.parse_command(&event.text)
        } else {
            None
        };
        if event.topic == "message.created" && self.matcher.consume(&self, &event) {
            for feature in index.candidates("receive", &event, command.as_ref()) {
                self.supervisor.notify(&feature.feature, "event_consumed", json!({"event_id": event.event_id, "login_id": event.login_id, "channel_id": event.channel_id, "group_id": event.group_id}));
            }
            return EventResult { action: EventAction::Consume, rewrite_text: None };
        }
        for feature in index.candidates("receive", &event, command.as_ref()) {
            match self.invoke_feature(&feature.feature, "receive", &event, command.as_ref()).await {
                Ok(result) => {
                    if let Some(text) = result.rewrite_text.clone() {
                        event.text = text;
                        command = index.parse_command(&event.text);
                    }
                    if !matches!(result.action, EventAction::Continue) {
                        return result;
                    }
                }
                Err(error) => self.log_line(&format!("receive hook {} failed: {error}", feature.feature)),
            }
        }
        for feature in index.candidates("pipeline", &event, command.as_ref()) {
            match self.invoke_feature(&feature.feature, "pipeline", &event, command.as_ref()).await {
                Ok(result) => {
                    if let Some(text) = result.rewrite_text.clone() {
                        event.text = text;
                        command = index.parse_command(&event.text);
                    }
                    if !matches!(result.action, EventAction::Continue) {
                        return result;
                    }
                }
                Err(error) => self.log_line(&format!("pipeline {} failed: {error}", feature.feature)),
            }
        }
        EventResult::default()
    }

    pub async fn invoke_feature(self: &Arc<App>, feature: &str, hook: &str, event: &InboundEvent, command: Option<&crate::index::CommandMatch>) -> Result<EventResult, ProtoError> {
        let index = self.index();
        if !index.features.contains_key(feature) {
            return Err(ProtoError::new("not_installed", format!("feature {feature} is not installed")));
        }
        let worker = self.supervisor.ensure(self, feature).await?;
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
        });
        let parsed = command.filter(|c| c.feature == feature).map(|c| ParsedCommand {
            name: c.name.clone(), args: c.args.clone(), used: c.used.clone(), prefix: c.prefix.clone(),
        });
        let envelope = EventEnvelope {
            event_id: event.event_id.clone(), token: token.clone(), topic: event.topic.clone(),
            plugin_id: worker.package_id.clone(), feature: feature.to_string(), hook: hook.to_string(),
            generation: worker.generation, platform: event.platform.clone(), adapter: event.adapter.clone(),
            self_id: event.self_id.clone(), login_id: event.login_id.clone(), channel_id: event.channel_id.clone(),
            group_id: event.group_id.clone(), user_id: event.user_id.clone(), message_id: event.message_id.clone(),
            text: event.text.clone(), reply_to: event.reply_to.clone(), segments: event.segments.clone(), payload: event.raw.clone(), command: parsed,
            actor: Some(actor), timestamp: event.timestamp, received_at: event.received_at,
            invoked_at: crate::util::now_ms(),
        };
        let result = worker.call("handle_event", json!({"token": token, "event": envelope}), 20_000).await;
        self.revoke_grant(&token);
        let value = result?;
        let inner = value.get("result").cloned().unwrap_or(Value::Null);
        Ok(serde_json::from_value::<EventResult>(inner).unwrap_or_default())
    }
}
