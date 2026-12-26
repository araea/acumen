//! 异步临界区的 actor 化闸门。
//!
//! 不把 `tokio::sync::MutexGuard` 跨越 `.await` 持有：需要串行化的异步流程向 actor 申请
//! 一个“轮到你了”的票据，actor 只在同步信道状态中维护队列；调用方持有的是普通 Drop 票据，
//! 释放时发一条消息即可。这样既保持 FIFO 互斥，也不会让锁守卫跨 await 存活。

use std::collections::{HashMap, HashSet, VecDeque};
use tokio::sync::{mpsc, oneshot};

enum TxnMsg {
    Acquire(oneshot::Sender<()>),
    Release,
}

#[derive(Clone)]
pub struct TxnGate {
    tx: mpsc::UnboundedSender<TxnMsg>,
}

pub struct TxnTicket {
    tx: mpsc::UnboundedSender<TxnMsg>,
    active: bool,
}

impl Drop for TxnTicket {
    fn drop(&mut self) {
        if self.active {
            self.active = false;
            let _ = self.tx.send(TxnMsg::Release);
        }
    }
}

impl TxnGate {
    pub fn start() -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<TxnMsg>();
        tokio::spawn(async move {
            let mut busy = false;
            let mut waiting: VecDeque<oneshot::Sender<()>> = VecDeque::new();
            while let Some(msg) = rx.recv().await {
                match msg {
                    TxnMsg::Acquire(grant) => {
                        if busy {
                            waiting.push_back(grant);
                        } else if grant.send(()).is_ok() {
                            busy = true;
                        }
                    }
                    TxnMsg::Release => {
                        busy = false;
                        while let Some(grant) = waiting.pop_front() {
                            if grant.send(()).is_ok() {
                                busy = true;
                                break;
                            }
                        }
                    }
                }
            }
        });
        Self { tx }
    }

    pub async fn enter(&self) -> TxnTicket {
        let (grant_tx, grant_rx) = oneshot::channel();
        if self.tx.send(TxnMsg::Acquire(grant_tx)).is_err() {
            return TxnTicket {
                tx: self.tx.clone(),
                active: false,
            };
        }
        let acquired = grant_rx.await.is_ok();
        TxnTicket {
            tx: self.tx.clone(),
            active: acquired,
        }
    }
}

enum KeyMsg {
    Acquire {
        key: String,
        grant: oneshot::Sender<()>,
    },
    Release {
        key: String,
    },
}

#[derive(Clone)]
pub struct KeyedGate {
    tx: mpsc::UnboundedSender<KeyMsg>,
}

pub struct KeyedTicket {
    tx: mpsc::UnboundedSender<KeyMsg>,
    keys: Vec<String>,
}

impl Drop for KeyedTicket {
    fn drop(&mut self) {
        for key in self.keys.drain(..) {
            let _ = self.tx.send(KeyMsg::Release { key });
        }
    }
}

impl KeyedGate {
    pub fn start() -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<KeyMsg>();
        tokio::spawn(async move {
            let mut busy: HashSet<String> = HashSet::new();
            let mut waiting: HashMap<String, VecDeque<oneshot::Sender<()>>> = HashMap::new();
            while let Some(msg) = rx.recv().await {
                match msg {
                    KeyMsg::Acquire { key, grant } => {
                        if busy.contains(&key) {
                            waiting.entry(key).or_default().push_back(grant);
                        } else if grant.send(()).is_ok() {
                            busy.insert(key);
                        }
                    }
                    KeyMsg::Release { key } => {
                        busy.remove(&key);
                        if let Some(queue) = waiting.get_mut(&key) {
                            while let Some(grant) = queue.pop_front() {
                                if grant.send(()).is_ok() {
                                    busy.insert(key.clone());
                                    break;
                                }
                            }
                            if queue.is_empty() {
                                waiting.remove(&key);
                            }
                        }
                    }
                }
            }
        });
        Self { tx }
    }

    /// 按字典序一次性申请多个 key，避免多回执对账之间死锁；失败/取消时自动释放已拿到的票据。
    pub async fn acquire_many(&self, keys: &[String]) -> KeyedTicket {
        let mut sorted = keys.to_vec();
        sorted.sort();
        sorted.dedup();
        let mut ticket = KeyedTicket {
            tx: self.tx.clone(),
            keys: Vec::with_capacity(sorted.len()),
        };
        for key in sorted {
            let (grant_tx, grant_rx) = oneshot::channel();
            if self
                .tx
                .send(KeyMsg::Acquire {
                    key: key.clone(),
                    grant: grant_tx,
                })
                .is_err()
            {
                break;
            }
            if grant_rx.await.is_err() {
                break;
            }
            ticket.keys.push(key);
        }
        ticket
    }
}
