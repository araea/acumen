use crate::app::App;
use crate::event::InboundEvent;
use crate::index::CommandMatch;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, watch};

#[derive(Debug, Clone, Default)]
struct FeatureCounters {
    candidates: u64,
    calls: u64,
    errors: u64,
    timeouts: u64,
    wakes: u64,
    evictions: u64,
    observe_enqueued: u64,
    observe_done: u64,
    observe_failed: u64,
    observe_timeout: u64,
    observe_dropped: u64,
    observe_wait_ms_max: u64,
    observe_run_ms_max: u64,
    jobs_submitted: u64,
    jobs_done: u64,
    jobs_failed: u64,
    jobs_cancelled: u64,
    jobs_expired: u64,
    jobs_retried: u64,
    job_ms_max: u64,
}

#[derive(Debug, Clone)]
pub struct FlowRecord {
    pub event_id: String,
    pub topic: String,
    pub hook: String,
    pub candidates: usize,
    pub sync_calls: usize,
    pub observe_enqueued: usize,
    pub features: Vec<String>,
    pub observe_features: Vec<String>,
    pub queue_ms: u64,
    pub route_us: u64,
    pub handler_ms: u64,
    pub total_ms: u64,
    pub outcome: String,
}

/// 调度与路由观测：每条消息候选/调用、排队、进程启停与回收原因、超时与丢弃计数。
pub struct Metrics {
    events_total: AtomicU64,
    candidates_total: AtomicU64,
    sync_calls_total: AtomicU64,
    observe_enqueued_total: AtomicU64,
    observe_done_total: AtomicU64,
    observe_failed_total: AtomicU64,
    observe_timeout_total: AtomicU64,
    observe_dropped_total: AtomicU64,
    observe_flush_timeout_total: AtomicU64,
    events_dropped_total: AtomicU64,
    events_dropped_reasons: Mutex<HashMap<String, u64>>,
    route_us_total: AtomicU64,
    route_us_max: AtomicU64,
    route_us_samples: AtomicU64,
    handler_ms_samples: AtomicU64,
    handler_ms_max: AtomicU64,
    queue_ms_samples: AtomicU64,
    queue_ms_max: AtomicU64,
    features: Mutex<HashMap<String, FeatureCounters>>,
    flows: Mutex<VecDeque<FlowRecord>>,
    route_us_ring: Mutex<VecDeque<u64>>,
    handler_ms_ring: Mutex<VecDeque<u64>>,
    queue_ms_ring: Mutex<VecDeque<u64>>,
    observe_wait_ms_ring: Mutex<VecDeque<u64>>,
    job_ms_ring: Mutex<VecDeque<u64>>,
    jobs_submitted_total: AtomicU64,
    jobs_done_total: AtomicU64,
    jobs_failed_total: AtomicU64,
    jobs_cancelled_total: AtomicU64,
    jobs_expired_total: AtomicU64,
    jobs_retried_total: AtomicU64,
    drop_log_last_ms: AtomicU64,
}

const RING: usize = 2048;
const FLOW_RING: usize = 64;

impl Metrics {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            events_total: AtomicU64::new(0),
            candidates_total: AtomicU64::new(0),
            sync_calls_total: AtomicU64::new(0),
            observe_enqueued_total: AtomicU64::new(0),
            observe_done_total: AtomicU64::new(0),
            observe_failed_total: AtomicU64::new(0),
            observe_timeout_total: AtomicU64::new(0),
            observe_dropped_total: AtomicU64::new(0),
            observe_flush_timeout_total: AtomicU64::new(0),
            events_dropped_total: AtomicU64::new(0),
            events_dropped_reasons: Mutex::new(HashMap::new()),
            route_us_total: AtomicU64::new(0),
            route_us_max: AtomicU64::new(0),
            route_us_samples: AtomicU64::new(0),
            handler_ms_samples: AtomicU64::new(0),
            handler_ms_max: AtomicU64::new(0),
            queue_ms_samples: AtomicU64::new(0),
            queue_ms_max: AtomicU64::new(0),
            features: Mutex::new(HashMap::new()),
            flows: Mutex::new(VecDeque::new()),
            route_us_ring: Mutex::new(VecDeque::new()),
            handler_ms_ring: Mutex::new(VecDeque::new()),
            queue_ms_ring: Mutex::new(VecDeque::new()),
            observe_wait_ms_ring: Mutex::new(VecDeque::new()),
            job_ms_ring: Mutex::new(VecDeque::new()),
            jobs_submitted_total: AtomicU64::new(0),
            jobs_done_total: AtomicU64::new(0),
            jobs_failed_total: AtomicU64::new(0),
            jobs_cancelled_total: AtomicU64::new(0),
            jobs_expired_total: AtomicU64::new(0),
            jobs_retried_total: AtomicU64::new(0),
            drop_log_last_ms: AtomicU64::new(0),
        })
    }

    fn with_feature<R>(&self, feature: &str, f: impl FnOnce(&mut FeatureCounters) -> R) -> R {
        let mut map = self.features.lock().unwrap_or_else(|e| e.into_inner());
        f(map.entry(feature.to_string()).or_default())
    }

    pub fn note_candidate(&self, feature: &str) {
        self.with_feature(feature, |c| c.candidates += 1);
    }

    pub fn note_call(&self, feature: &str) {
        self.sync_calls_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.calls += 1);
    }

    pub fn note_call_error(&self, feature: &str, timeout: bool) {
        self.with_feature(feature, |c| {
            c.errors += 1;
            if timeout {
                c.timeouts += 1;
            }
        });
    }

    pub fn note_wake(&self, feature: &str) {
        self.with_feature(feature, |c| c.wakes += 1);
    }

    pub fn note_eviction(&self, feature: &str) {
        self.with_feature(feature, |c| c.evictions += 1);
    }

    pub fn note_observe_enqueued(&self, feature: &str) {
        self.observe_enqueued_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.observe_enqueued += 1);
    }

    pub fn note_observe_start(&self, feature: &str, wait_ms: u64) {
        self.push_ms(&self.observe_wait_ms_ring, wait_ms);
        self.with_feature(feature, |c| {
            c.observe_wait_ms_max = c.observe_wait_ms_max.max(wait_ms)
        });
    }

    pub fn note_observe_done(&self, feature: &str, run_ms: u64) {
        self.observe_done_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| {
            c.observe_done += 1;
            c.observe_run_ms_max = c.observe_run_ms_max.max(run_ms);
        });
    }

    pub fn note_observe_failed(&self, feature: &str, timeout: bool) {
        self.observe_failed_total.fetch_add(1, Ordering::Relaxed);
        if timeout {
            self.observe_timeout_total.fetch_add(1, Ordering::Relaxed);
        }
        self.with_feature(feature, |c| {
            c.observe_failed += 1;
            if timeout {
                c.observe_timeout += 1;
            }
        });
    }

    pub fn note_observe_dropped(&self, feature: &str) {
        self.observe_dropped_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.observe_dropped += 1);
    }

    pub fn note_job_submitted(&self, feature: &str, _kind: &str) {
        self.jobs_submitted_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.jobs_submitted += 1);
    }

    pub fn note_job_done(&self, feature: &str, ms: u64) {
        self.jobs_done_total.fetch_add(1, Ordering::Relaxed);
        self.push_ms(&self.job_ms_ring, ms);
        self.with_feature(feature, |c| {
            c.jobs_done += 1;
            c.job_ms_max = c.job_ms_max.max(ms);
        });
    }

    pub fn note_job_failed(&self, feature: &str) {
        self.jobs_failed_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.jobs_failed += 1);
    }

    pub fn note_job_cancelled(&self, feature: &str) {
        self.jobs_cancelled_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.jobs_cancelled += 1);
    }

    pub fn note_job_expired(&self, feature: &str) {
        self.jobs_expired_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.jobs_expired += 1);
    }

    pub fn note_job_retried(&self, feature: &str) {
        self.jobs_retried_total.fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| c.jobs_retried += 1);
    }

    pub fn note_observe_flush_timeout(&self, feature: &str) {
        self.observe_flush_timeout_total
            .fetch_add(1, Ordering::Relaxed);
        self.with_feature(feature, |c| {
            c.observe_wait_ms_max = c.observe_wait_ms_max.max(1)
        });
    }

    pub fn note_event_dropped(&self, reason: &str) {
        self.events_dropped_total.fetch_add(1, Ordering::Relaxed);
        *self
            .events_dropped_reasons
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(reason.to_string())
            .or_insert(0) += 1;
    }

    pub fn should_log_drop(&self) -> bool {
        let now = crate::util::now_ms();
        let last = self.drop_log_last_ms.load(Ordering::Relaxed);
        if now.saturating_sub(last) >= 5000 {
            self.drop_log_last_ms.store(now, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    fn push_ms(&self, ring: &Mutex<VecDeque<u64>>, value: u64) {
        let mut guard = ring.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= RING {
            guard.pop_front();
        }
        guard.push_back(value);
    }

    pub fn record_flow(&self, record: FlowRecord) {
        self.events_total.fetch_add(1, Ordering::Relaxed);
        self.candidates_total
            .fetch_add(record.candidates as u64, Ordering::Relaxed);
        self.route_us_total
            .fetch_add(record.route_us, Ordering::Relaxed);
        self.route_us_samples.fetch_add(1, Ordering::Relaxed);
        self.handler_ms_samples.fetch_add(1, Ordering::Relaxed);
        self.queue_ms_samples.fetch_add(1, Ordering::Relaxed);
        let route_us = record.route_us;
        let cur = self.route_us_max.load(Ordering::Relaxed);
        if route_us > cur {
            self.route_us_max.store(route_us, Ordering::Relaxed);
        }
        let cur = self.handler_ms_max.load(Ordering::Relaxed);
        if record.handler_ms > cur {
            self.handler_ms_max
                .store(record.handler_ms, Ordering::Relaxed);
        }
        let cur = self.queue_ms_max.load(Ordering::Relaxed);
        if record.queue_ms > cur {
            self.queue_ms_max.store(record.queue_ms, Ordering::Relaxed);
        }
        self.push_ms(&self.route_us_ring, route_us);
        self.push_ms(&self.handler_ms_ring, record.handler_ms);
        self.push_ms(&self.queue_ms_ring, record.queue_ms);
        let mut flows = self.flows.lock().unwrap_or_else(|e| e.into_inner());
        if flows.len() >= FLOW_RING {
            flows.pop_front();
        }
        flows.push_back(record);
    }

    pub fn flow_for(&self, event_id: &str) -> Option<Value> {
        let flows = self.flows.lock().unwrap_or_else(|e| e.into_inner());
        flows
            .iter()
            .rev()
            .find(|f| f.event_id == event_id)
            .map(|f| {
                json!({
                    "event_id": f.event_id,
                    "topic": f.topic,
                    "hook": f.hook,
                    "candidates": f.candidates,
                    "sync_calls": f.sync_calls,
                    "observe_enqueued": f.observe_enqueued,
                    "features": f.features,
                    "observe_features": f.observe_features,
                    "queue_ms": f.queue_ms,
                    "route_ms": round3(f.route_us as f64 / 1000.0),
                    "handler_ms": f.handler_ms,
                    "total_ms": f.total_ms,
                    "outcome": f.outcome,
                })
            })
    }

    pub fn snapshot(&self) -> Value {
        let features: serde_json::Map<String, Value> = {
            let map = self.features.lock().unwrap_or_else(|e| e.into_inner());
            let mut entries: Vec<(&String, &FeatureCounters)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            entries
                .into_iter()
                .map(|(feature, c)| {
                    (
                        feature.clone(),
                        json!({
                            "candidates": c.candidates,
                            "calls": c.calls,
                            "errors": c.errors,
                            "timeouts": c.timeouts,
                            "wakes": c.wakes,
                            "evictions": c.evictions,
                            "observe_enqueued": c.observe_enqueued,
                            "observe_done": c.observe_done,
                            "observe_failed": c.observe_failed,
                            "observe_timeout": c.observe_timeout,
                            "observe_dropped": c.observe_dropped,
                            "observe_wait_ms_max": c.observe_wait_ms_max,
                            "observe_run_ms_max": c.observe_run_ms_max,
                            "jobs_submitted": c.jobs_submitted,
                            "jobs_done": c.jobs_done,
                            "jobs_failed": c.jobs_failed,
                            "jobs_cancelled": c.jobs_cancelled,
                            "jobs_expired": c.jobs_expired,
                            "jobs_retried": c.jobs_retried,
                            "job_ms_max": c.job_ms_max,
                        }),
                    )
                })
                .collect()
        };
        let flows: Vec<Value> = {
            let flows = self.flows.lock().unwrap_or_else(|e| e.into_inner());
            flows
                .iter()
                .rev()
                .map(|f| {
                    json!({
                        "event_id": f.event_id,
                        "topic": f.topic,
                        "hook": f.hook,
                        "candidates": f.candidates,
                        "sync_calls": f.sync_calls,
                        "observe_enqueued": f.observe_enqueued,
                        "features": f.features,
                        "observe_features": f.observe_features,
                        "queue_ms": f.queue_ms,
                        "route_ms": round3(f.route_us as f64 / 1000.0),
                        "handler_ms": f.handler_ms,
                        "total_ms": f.total_ms,
                        "outcome": f.outcome,
                    })
                })
                .collect()
        };
        json!({
            "events_total": self.events_total.load(Ordering::Relaxed),
            "candidates_total": self.candidates_total.load(Ordering::Relaxed),
            "sync_calls_total": self.sync_calls_total.load(Ordering::Relaxed),
            "observe_enqueued_total": self.observe_enqueued_total.load(Ordering::Relaxed),
            "observe_done_total": self.observe_done_total.load(Ordering::Relaxed),
            "observe_failed_total": self.observe_failed_total.load(Ordering::Relaxed),
            "observe_timeout_total": self.observe_timeout_total.load(Ordering::Relaxed),
            "observe_dropped_total": self.observe_dropped_total.load(Ordering::Relaxed),
            "observe_flush_timeout_total": self.observe_flush_timeout_total.load(Ordering::Relaxed),
            "events_dropped_total": self.events_dropped_total.load(Ordering::Relaxed),
            "events_dropped_reasons": *self.events_dropped_reasons.lock().unwrap_or_else(|e| e.into_inner()),
            "route_ms": percentile_stats(&self.route_us_ring, 1000.0),
            "handler_ms": percentile_stats(&self.handler_ms_ring, 1.0),
            "queue_ms": percentile_stats(&self.queue_ms_ring, 1.0),
            "observe_wait_ms": percentile_stats(&self.observe_wait_ms_ring, 1.0),
            "job_ms": percentile_stats(&self.job_ms_ring, 1.0),
            "jobs_submitted_total": self.jobs_submitted_total.load(Ordering::Relaxed),
            "jobs_done_total": self.jobs_done_total.load(Ordering::Relaxed),
            "jobs_failed_total": self.jobs_failed_total.load(Ordering::Relaxed),
            "jobs_cancelled_total": self.jobs_cancelled_total.load(Ordering::Relaxed),
            "jobs_expired_total": self.jobs_expired_total.load(Ordering::Relaxed),
            "jobs_retried_total": self.jobs_retried_total.load(Ordering::Relaxed),
            "route_us_samples": self.route_us_samples.load(Ordering::Relaxed),
            "features": features,
            "recent_flows": flows,
        })
    }
}

fn percentile_stats(ring: &Mutex<VecDeque<u64>>, scale: f64) -> Value {
    let values: Vec<u64> = ring
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .copied()
        .collect();
    if values.is_empty() {
        return json!({"n": 0});
    }
    let mut sorted = values.clone();
    sorted.sort_unstable();
    let pick = |p: f64| -> f64 {
        let idx =
            (((p / 100.0) * (sorted.len() as f64 - 1.0)).round() as usize).min(sorted.len() - 1);
        (sorted[idx] as f64) / scale
    };
    let sum: f64 = sorted.iter().map(|v| *v as f64).sum();
    json!({
        "n": sorted.len(),
        "p50": round3(pick(50.0)),
        "p95": round3(pick(95.0)),
        "p99": round3(pick(99.0)),
        "max": round3((sorted.last().copied().unwrap_or(0) as f64) / scale),
        "mean": round3(sum / sorted.len() as f64 / scale),
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub struct ObserveJob {
    pub feature: String,
    pub hook: String,
    pub event: InboundEvent,
    pub command: Option<CommandMatch>,
    pub enqueued_at_ms: u64,
}

struct QueueEntry {
    tx: mpsc::Sender<ObserveJob>,
    count_tx: watch::Sender<usize>,
    pending: Arc<AtomicUsize>,
}

/// 每个功能一条有界 FIFO 观察队列（单消费者保持功能内顺序）。
/// 饱和语义：队列满时丢弃新任务并计数/限频日志，不阻塞主链路、不重试；
/// 超时语义：单次调用超时即取消并计数，不重试；取消/换代由 worker 生命周期处理。
pub struct ObserverPool {
    queues: Mutex<HashMap<String, QueueEntry>>,
    capacity: usize,
    pub timeout_ms: u64,
    pub flush_timeout_ms: u64,
}

impl ObserverPool {
    pub fn from_env() -> Arc<Self> {
        let capacity = crate::util::env_var("ACUMEN_OBSERVE_QUEUE")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(256)
            .clamp(8, 4096);
        let timeout_ms = crate::util::env_var("ACUMEN_OBSERVE_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(30_000)
            .clamp(500, 180_000);
        let flush_timeout_ms = crate::util::env_var("ACUMEN_OBSERVE_FLUSH_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1_500)
            .clamp(10, 120_000);
        Arc::new(Self {
            queues: Mutex::new(HashMap::new()),
            capacity,
            timeout_ms,
            flush_timeout_ms,
        })
    }

    pub fn enqueue(
        self: &Arc<Self>,
        app: &Arc<App>,
        feature: &str,
        hook: &str,
        event: &InboundEvent,
        command: Option<CommandMatch>,
    ) -> bool {
        let job = ObserveJob {
            feature: feature.to_string(),
            hook: hook.to_string(),
            event: event.clone(),
            command,
            enqueued_at_ms: crate::util::now_ms(),
        };
        let entry = {
            let mut queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
            if !queues.contains_key(feature) {
                let (tx, mut rx) = mpsc::channel::<ObserveJob>(self.capacity);
                let (count_tx, _count_rx) = watch::channel(0usize);
                let pending = Arc::new(AtomicUsize::new(0));
                let consumer_pending = pending.clone();
                let consumer_count_tx = count_tx.clone();
                let weak = Arc::downgrade(app);
                tokio::spawn(async move {
                    while let Some(job) = rx.recv().await {
                        let wait_ms = crate::util::now_ms().saturating_sub(job.enqueued_at_ms);
                        let Some(app) = weak.upgrade() else {
                            break;
                        };
                        app.metrics.note_observe_start(&job.feature, wait_ms);
                        let started = crate::util::now_ms();
                        let result = app
                            .invoke_feature_observe(
                                &job.feature,
                                &job.hook,
                                &job.event,
                                job.command.as_ref(),
                            )
                            .await;
                        let run_ms = crate::util::now_ms().saturating_sub(started);
                        match result {
                            Ok(_) => app.metrics.note_observe_done(&job.feature, run_ms),
                            Err(error) => {
                                let timeout = error.code == "timeout";
                                app.metrics.note_observe_failed(&job.feature, timeout);
                                if timeout {
                                    app.log_line(&format!(
                                        "observe {} {} timed out after {} ms",
                                        job.feature, job.hook, run_ms
                                    ));
                                }
                            }
                        }
                        let remaining = consumer_pending
                            .fetch_sub(1, Ordering::SeqCst)
                            .saturating_sub(1);
                        let _ = consumer_count_tx.send(remaining);
                    }
                });
                queues.insert(
                    feature.to_string(),
                    QueueEntry {
                        tx,
                        count_tx,
                        pending,
                    },
                );
            }
            queues
                .get(feature)
                .map(|q| (q.tx.clone(), q.count_tx.clone(), q.pending.clone()))
        };
        let Some((tx, count_tx, pending)) = entry else {
            return false;
        };
        pending.fetch_add(1, Ordering::SeqCst);
        let _ = count_tx.send(pending.load(Ordering::SeqCst));
        match tx.try_send(job) {
            Ok(()) => {
                app.metrics.note_observe_enqueued(feature);
                true
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                let remaining = pending.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
                let _ = count_tx.send(remaining);
                app.metrics.note_observe_dropped(feature);
                if app.metrics.should_log_drop() {
                    app.log_line(&format!("observe queue full (cap {}); dropping new jobs for {feature} (see /api/state dispatch.observe_dropped_total)", self.capacity));
                }
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                let remaining = pending.fetch_sub(1, Ordering::SeqCst).saturating_sub(1);
                let _ = count_tx.send(remaining);
                app.metrics.note_observe_failed(feature, false);
                false
            }
        }
    }

    /// 同一功能出现同步调用前，最多等待该功能此前排队的观察任务一小段时间保持顺序；
    /// 超时即放行同步主链（返回 true 表示超时），避免慢观察者重新阻塞主链。
    pub async fn flush(&self, feature: &str) -> bool {
        let mut rx = {
            let queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
            match queues.get(feature) {
                Some(entry) if entry.pending.load(Ordering::SeqCst) > 0 => {
                    entry.count_tx.subscribe()
                }
                _ => return false,
            }
        };
        if *rx.borrow() > 0 {
            let timed_out =
                tokio::time::timeout(Duration::from_millis(self.flush_timeout_ms), async {
                    while *rx.borrow() > 0 {
                        if rx.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .await
                .is_err();
            return timed_out;
        }
        false
    }

    pub fn pending_total(&self) -> usize {
        let queues = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        queues
            .values()
            .map(|q| q.pending.load(Ordering::SeqCst))
            .sum()
    }
}
