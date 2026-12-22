use crate::event::InboundEvent;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;

struct Waiter {
    id: u64,
    group_id: Option<String>,
    user_id: Option<String>,
    tx: oneshot::Sender<InboundEvent>,
}

#[derive(Default)]
pub struct Matcher {
    next_id: AtomicU64,
    waiters: Mutex<Vec<Waiter>>,
}

impl Matcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn wait(&self, group_id: Option<String>, user_id: Option<String>, timeout_ms: u64) -> Option<InboundEvent> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.waiters.lock().unwrap().push(Waiter { id, group_id, user_id, tx });
        match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), rx).await {
            Ok(Ok(event)) => Some(event),
            _ => {
                self.waiters.lock().unwrap().retain(|w| w.id != id);
                None
            }
        }
    }

    pub fn consume(&self, event: &InboundEvent) -> bool {
        let mut waiters = self.waiters.lock().unwrap();
        let Some(index) = waiters.iter().position(|w| {
            let group_ok = w.group_id.as_deref().is_none_or(|g| event.group_id.as_deref() == Some(g) || event.channel_id == g);
            let user_ok = w.user_id.as_deref().is_none_or(|u| event.user_id == u);
            group_ok && user_ok
        }) else {
            return false;
        };
        let waiter = waiters.remove(index);
        let _ = waiter.tx.send(event.clone());
        true
    }

    pub fn waiting_count(&self) -> usize {
        self.waiters.lock().unwrap().len()
    }
}
