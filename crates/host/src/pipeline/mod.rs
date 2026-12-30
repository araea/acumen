use crate::app::{App, Grant};
use crate::db::SqlVal;
use crate::dispatch::FlowRecord;
use crate::event::InboundEvent;
use crate::index::{Candidate, CommandMatch, EventFacts, Index};
use acumen_proto::ProtoError;
use acumen_sdk::{Actor, EventAction, EventEnvelope, EventResult, ParsedCommand};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

mod record;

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

struct PipelineHandler {
    app: std::sync::Weak<App>,
}

#[async_trait::async_trait]
impl acumen_bus::EventHandler<InboundEvent> for PipelineHandler {
    async fn handle_event(&self, event: InboundEvent) {
        if let Some(app) = self.app.upgrade() {
            app.process_event(event).await;
        }
    }
}

impl App {
    pub fn start_pipeline(self: &Arc<App>) -> acumen_bus::EventBus<InboundEvent> {
        let handler = PipelineHandler {
            app: Arc::downgrade(self),
        };
        let bus = acumen_bus::EventBus::start(handler, acumen_bus::BusConfig::default());
        self.set_event_bus(bus.clone());
        bus
    }

    pub async fn process_event(self: Arc<App>, mut event: InboundEvent) -> EventResult {
        let mut flow = FlowBuilder::new(&event);
        if event.late_session {
            flow.outcome = "late_session".into();
            flow.finish(&self);
            return EventResult::default();
        }
        if event.topic == "message.created" && event.is_self {
            let query = acumen_outbox::EchoQuery {
                login_id: event.login_id.clone(),
                channel_id: event.channel_id.clone(),
                message_id: event.message_id.clone(),
                text: event.text.clone(),
                media_fingerprint: acumen_adapter::echo_media_fingerprint(
                    &event.segments,
                    &event.text,
                ),
                is_self: true,
                ts_ms: event.received_at as i64,
            };
            if let acumen_outbox::EchoDecision::Echo {
                receipt_id,
                status,
                matched_by,
            } = self.echo.classify(query).await
            {
                if let Some(rid) = receipt_id
                    && matches!(status.as_deref(), Some("pending" | "unknown"))
                {
                    let ids: Vec<String> = if event.message_id.is_empty() {
                        Vec::new()
                    } else {
                        vec![event.message_id.clone()]
                    };
                    let _ = self.outbox.mark_status(
                        &rid,
                        acumen_contract::SendStatus::Confirmed,
                        &ids,
                        &format!("confirmed by echo ({matched_by})"),
                        acumen_contract::ReceiptAuditAction::ConfirmedByEcho,
                        true,
                        0,
                        "echo",
                    );
                    self.events.record(json!({
                        "ts": event.received_at as i64,
                        "kind": "event",
                        "topic": "send.echo_confirmed",
                        "platform": event.platform,
                        "login_id": event.login_id,
                        "channel_id": event.channel_id,
                        "group_id": event.group_id.clone().unwrap_or_default(),
                        "user_id": event.user_id,
                        "text": format!("回声确认回执 {rid}"),
                        "meta": {"receipt_id": rid, "matched_by": matched_by},
                    }));
                }
                self.metrics.note_event_dropped("echo_dedup");
                flow.outcome = "echo".into();
                flow.finish(&self);
                return EventResult::default();
            }
        }
        if let Some(record) = crate::eventlog::inbound_record(&event) {
            self.events.record(record);
        }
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
            let globally_blocked = event.group_id.as_deref().is_some_and(|group| {
                !self
                    .config
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .global_filter
                    .allows_target(&event.platform, group)
            });
            if globally_blocked {
                // 全局过滤仍然禁止普通功能，但入群欢迎需要接收验证答案，
                // 否则黑名单群会连欢迎验证也一起失效。只保留 welcome 路由，
                // 并继续走正常命令/匹配流程以支持其 matcher。
                event.skip_features = self
                    .index()
                    .features
                    .keys()
                    .filter(|feature| feature.as_str() != "welcome")
                    .cloned()
                    .collect();
                flow.outcome = "filtered_except_welcome".into();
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
            manual_self: event.manual_self,
            session_id: event.session_id.clone(),
            session_epoch: event.session_epoch,
            sequence: event.sequence,
            echo_of: event.echo_of.clone(),
            late_session: event.late_session,
            user_official: event.user_official,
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
            session_id: event.session_id.clone(),
            session_epoch: event.session_epoch,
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
