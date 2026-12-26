//! Actor 事件总线。
//!
//! 入口 actor 独占会话表、epoch 高水位、序号与事件去重状态，不需要任何锁跨 await；
//! 每个会话由一个独立 actor 串行处理，保证同会话顺序同时保持跨会话并行。
//! 迟到的旧 session 事件在这里被丢弃并计入指标，绝不允许旧 epoch 污染新会话。

use async_trait::async_trait;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc;

#[async_trait]
pub trait BusEvent: Send + 'static {
    fn login_id(&self) -> &str;
    fn channel_id(&self) -> &str;
    fn session_id(&self) -> &str;
    fn session_epoch(&self) -> u32;
    fn sequence(&self) -> u64;
    fn event_id(&self) -> &str;
    fn mark_late(&mut self);
}

#[async_trait]
pub trait EventHandler<E: BusEvent>: Send + Sync + 'static {
    async fn handle_event(&self, event: E);
}

#[derive(Debug, Clone)]
pub struct BusConfig {
    pub ingress_capacity: usize,
    pub session_capacity: usize,
    pub dedup_capacity: usize,
    /// 旧 epoch 事件默认丢弃；开启后交给处理管线并显式标记 late_session。
    pub forward_late_marked: bool,
}

impl Default for BusConfig {
    fn default() -> Self {
        Self {
            ingress_capacity: 4096,
            session_capacity: 256,
            dedup_capacity: 8192,
            forward_late_marked: false,
        }
    }
}

#[derive(Debug, Default)]
pub struct BusMetrics {
    pub submitted: AtomicU64,
    pub delivered: AtomicU64,
    pub duplicate_dropped: AtomicU64,
    pub duplicate_id_dropped: AtomicU64,
    pub late_session_dropped: AtomicU64,
    pub late_session_marked: AtomicU64,
    pub session_queue_full: AtomicU64,
    pub ingress_full: AtomicU64,
    pub handler_errors: AtomicU64,
}

impl BusMetrics {
    pub fn snapshot(&self) -> Value {
        json!({
            "submitted": self.submitted.load(Ordering::Relaxed),
            "delivered": self.delivered.load(Ordering::Relaxed),
            "duplicate_dropped": self.duplicate_dropped.load(Ordering::Relaxed),
            "duplicate_id_dropped": self.duplicate_id_dropped.load(Ordering::Relaxed),
            "late_session_dropped": self.late_session_dropped.load(Ordering::Relaxed),
            "late_session_marked": self.late_session_marked.load(Ordering::Relaxed),
            "session_queue_full": self.session_queue_full.load(Ordering::Relaxed),
            "ingress_full": self.ingress_full.load(Ordering::Relaxed),
            "handler_errors": self.handler_errors.load(Ordering::Relaxed),
        })
    }
}

#[derive(Debug, Clone)]
struct EpochState {
    session_id: String,
    epoch: u32,
    last_sequence: u64,
}

struct SeenIds {
    queue: VecDeque<String>,
    set: HashSet<String>,
    cap: usize,
}

impl SeenIds {
    fn new(cap: usize) -> Self {
        Self {
            queue: VecDeque::new(),
            set: HashSet::new(),
            cap: cap.max(64),
        }
    }
    /// 返回 true 表示首次出现。
    fn insert(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return true;
        }
        if !self.set.insert(id.to_string()) {
            return false;
        }
        self.queue.push_back(id.to_string());
        while self.queue.len() > self.cap {
            if let Some(old) = self.queue.pop_front() {
                self.set.remove(&old);
            }
        }
        true
    }
}

pub struct EventBus<E: BusEvent> {
    tx: mpsc::Sender<E>,
    metrics: Arc<BusMetrics>,
    _marker: std::marker::PhantomData<E>,
}

impl<E: BusEvent> Clone for EventBus<E> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            metrics: self.metrics.clone(),
            _marker: std::marker::PhantomData,
        }
    }
}

impl<E: BusEvent> EventBus<E> {
    pub fn start<H>(handler: H, config: BusConfig) -> Self
    where
        H: EventHandler<E> + 'static,
    {
        let (tx, rx) = mpsc::channel::<E>(config.ingress_capacity.max(16));
        let metrics = Arc::new(BusMetrics::default());
        let handler = Arc::new(handler);
        let metrics2 = metrics.clone();
        tokio::spawn(async move {
            ingress_actor(rx, handler, config, metrics2).await;
        });
        Self {
            tx,
            metrics,
            _marker: std::marker::PhantomData,
        }
    }

    pub fn metrics(&self) -> Arc<BusMetrics> {
        self.metrics.clone()
    }

    /// 非阻塞提交；入口队列满时显式丢弃并计数。
    pub fn try_submit(&self, event: E) -> bool {
        self.metrics.submitted.fetch_add(1, Ordering::Relaxed);
        match self.tx.try_send(event) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.metrics.ingress_full.fetch_add(1, Ordering::Relaxed);
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// 异步提交，给适配器提供自然背压。
    pub async fn submit(&self, event: E) -> bool {
        self.metrics.submitted.fetch_add(1, Ordering::Relaxed);
        self.tx.send(event).await.is_ok()
    }

    pub fn sender(&self) -> mpsc::Sender<E> {
        self.tx.clone()
    }
}

async fn ingress_actor<E: BusEvent, H: EventHandler<E>>(
    mut rx: mpsc::Receiver<E>,
    handler: Arc<H>,
    config: BusConfig,
    metrics: Arc<BusMetrics>,
) {
    let mut sessions: HashMap<String, mpsc::Sender<E>> = HashMap::new();
    let mut epochs: HashMap<String, EpochState> = HashMap::new();
    let mut seen = SeenIds::new(config.dedup_capacity);
    while let Some(mut event) = rx.recv().await {
        let login = event.login_id().to_string();
        let timestamp = chrono_stamp();
        let _ = timestamp;
        // 1. 事件 ID 去重（跨重连回放）。
        if !seen.insert(event.event_id()) {
            metrics.duplicate_id_dropped.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        // 2. session epoch / 序号门控（状态完全由入口 actor 独占）。
        let epoch = event.session_epoch();
        let session_id = event.session_id().to_string();
        let sequence = event.sequence();
        let mut late = false;
        if let Some(state) = epochs.get_mut(&login) {
            if epoch > 0 && state.epoch > 0 {
                if epoch < state.epoch {
                    late = true;
                } else if epoch > state.epoch {
                    *state = EpochState {
                        session_id: session_id.clone(),
                        epoch,
                        last_sequence: 0,
                    };
                } else if !session_id.is_empty()
                    && !state.session_id.is_empty()
                    && session_id != state.session_id
                {
                    // 同一 epoch 不允许换 session id：视为旧会话迟到的链路。
                    late = true;
                }
            }
            if !late && sequence > 0 && epoch > 0 {
                if sequence <= state.last_sequence {
                    metrics.duplicate_dropped.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                state.last_sequence = sequence;
            }
        } else {
            epochs.insert(
                login,
                EpochState {
                    session_id,
                    epoch,
                    last_sequence: if epoch > 0 { sequence } else { 0 },
                },
            );
        }
        if late {
            if config.forward_late_marked {
                event.mark_late();
                metrics.late_session_marked.fetch_add(1, Ordering::Relaxed);
            } else {
                metrics.late_session_dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
        }
        // 3. 每会话一个 actor，队内有序、跨会话并行；会话 map 由入口 actor 独占。
        let key = format!("{}|{}", event.login_id(), event.channel_id());
        let tx = match sessions.get(&key) {
            Some(tx) if !tx.is_closed() => tx.clone(),
            _ => {
                let (tx, mut srx) = mpsc::channel::<E>(config.session_capacity.max(16));
                let handler2 = handler.clone();
                let metrics2 = metrics.clone();
                tokio::spawn(async move {
                    while let Some(ev) = srx.recv().await {
                        handler2.handle_event(ev).await;
                        metrics2.delivered.fetch_add(1, Ordering::Relaxed);
                    }
                });
                sessions.insert(key.clone(), tx.clone());
                tx
            }
        };
        match tx.try_send(event) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                metrics.session_queue_full.fetch_add(1, Ordering::Relaxed);
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                sessions.remove(&key);
                metrics.session_queue_full.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn chrono_stamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Duration;

    #[derive(Clone, Debug)]
    struct TestEvent {
        login: String,
        channel: String,
        session: String,
        epoch: u32,
        sequence: u64,
        id: String,
        late: bool,
    }

    impl BusEvent for TestEvent {
        fn login_id(&self) -> &str {
            &self.login
        }
        fn channel_id(&self) -> &str {
            &self.channel
        }
        fn session_id(&self) -> &str {
            &self.session
        }
        fn session_epoch(&self) -> u32 {
            self.epoch
        }
        fn sequence(&self) -> u64 {
            self.sequence
        }
        fn event_id(&self) -> &str {
            &self.id
        }
        fn mark_late(&mut self) {
            self.late = true;
        }
    }

    struct Collect {
        seen: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl EventHandler<TestEvent> for Collect {
        async fn handle_event(&self, event: TestEvent) {
            tokio::time::sleep(Duration::from_millis(2)).await;
            self.seen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(format!(
                    "{}{}:{}",
                    event.channel,
                    if event.late { "!" } else { "" },
                    event.sequence
                ));
        }
    }

    fn ev(channel: &str, epoch: u32, sequence: u64) -> TestEvent {
        TestEvent {
            login: "red:1".into(),
            channel: channel.into(),
            session: format!("s{epoch}"),
            epoch,
            sequence,
            id: format!("e:{channel}:{epoch}:{sequence}"),
            late: false,
        }
    }

    #[tokio::test]
    async fn per_session_order_and_epoch_gating() {
        let collector = Arc::new(Collect {
            seen: Mutex::new(Vec::new()),
        });
        struct Wrapper(Arc<Collect>);
        #[async_trait]
        impl EventHandler<TestEvent> for Wrapper {
            async fn handle_event(&self, event: TestEvent) {
                self.0.handle_event(event).await;
            }
        }
        let bus = EventBus::start(
            Wrapper(collector.clone()),
            BusConfig {
                dedup_capacity: 64,
                ..Default::default()
            },
        );
        for seq in 1..=5 {
            assert!(bus.submit(ev("a", 1, seq)).await);
        }
        // 同 epoch 旧序号/重复 ID 丢弃
        assert!(bus.submit(ev("a", 1, 3)).await);
        assert!(bus.submit(ev("a", 1, 2)).await);
        // 新 epoch 从 1 重新开始应被接受
        assert!(bus.submit(ev("a", 2, 1)).await);
        // 旧 epoch 迟到事件应被丢弃
        assert!(bus.submit(ev("a", 1, 99)).await);
        // 另一会话并行
        assert!(bus.submit(ev("b", 2, 1)).await);
        tokio::time::sleep(Duration::from_millis(80)).await;
        let seen = collector
            .seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        assert!(seen.contains(&"a:1".to_string()));
        assert_eq!(
            seen.iter().filter(|s| s.starts_with("a:")).count(),
            6,
            "{seen:?}"
        );
        let metrics = bus.metrics();
        assert_eq!(metrics.late_session_dropped.load(Ordering::Relaxed), 1);
    }
}
