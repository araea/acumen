//! 持久任务存储与 actor 调度器。
//!
//! 任务表读写由存储层事务负责；调度 actor 独占运行集合并通过 channel 接收完成事件，
//! 避免在 await 周围持有互斥锁。

use acumen_storage::{Db, SqlVal};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct ScheduledTask {
    pub id: String,
    pub plugin_id: String,
    pub feature: String,
    pub generation: u64,
    pub login_id: String,
    pub platform: String,
    pub adapter: String,
    pub channel_id: String,
    pub payload: Value,
    pub every_seconds: i64,
    pub next_run: i64,
    pub prev_run: i64,
}

#[derive(Clone)]
pub struct TaskStore {
    db: Arc<Db>,
}

impl TaskStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    pub fn due_tasks(&self, now: i64, limit: usize) -> Result<Vec<ScheduledTask>, String> {
        let rows = self.db.query(
            "SELECT id, plugin_id, feature, generation, login_id, platform, adapter, channel_id, payload, every_seconds, next_run FROM tasks WHERE active = 1 AND next_run <= ? ORDER BY next_run ASC LIMIT ?",
            &[SqlVal::Int(now), SqlVal::Int(limit.clamp(1, 500) as i64)],
        )?;
        Ok(rows
            .iter()
            .filter(|r| r.len() >= 11)
            .map(|r| ScheduledTask {
                id: r[0].as_str().to_string(),
                plugin_id: r[1].as_str().to_string(),
                feature: r[2].as_str().to_string(),
                generation: r[3].as_i64().max(0) as u64,
                login_id: r[4].as_str().to_string(),
                platform: r[5].as_str().to_string(),
                adapter: r[6].as_str().to_string(),
                channel_id: r[7].as_str().to_string(),
                payload: serde_json::from_str(r[8].as_str()).unwrap_or(Value::Null),
                every_seconds: r[9].as_i64().max(5),
                next_run: r[10].as_i64(),
                prev_run: r[10].as_i64(),
            })
            .collect())
    }

    /// 原子抢占：只有 next_run 仍等于读取时的值才更新，避免重复触发。
    pub fn claim(&self, id: &str, prev_run: i64, next_run: i64, now: i64) -> Result<bool, String> {
        let changes = self.db.execute(
            "UPDATE tasks SET next_run = ?, updated_at = ? WHERE id = ? AND active = 1 AND next_run = ?",
            &[
                SqlVal::Int(next_run),
                SqlVal::Int(now),
                SqlVal::Text(id.to_string()),
                SqlVal::Int(prev_run),
            ],
        )?;
        Ok(changes > 0)
    }

    pub fn finish_ok(&self, id: &str, now: i64) -> Result<(), String> {
        self.db.execute(
            "UPDATE tasks SET last_run = ?, failures = 0, last_error = '' WHERE id = ?",
            &[SqlVal::Int(now), SqlVal::Text(id.to_string())],
        )?;
        Ok(())
    }

    pub fn finish_failure(&self, id: &str, now: i64, error: &str) -> Result<(), String> {
        self.db.execute(
            "UPDATE tasks SET last_run = ?, failures = failures + 1, last_error = ? WHERE id = ?",
            &[
                SqlVal::Int(now),
                SqlVal::Text(error.chars().take(500).collect()),
                SqlVal::Text(id.to_string()),
            ],
        )?;
        Ok(())
    }

    pub fn disable(&self, id: &str, error: &str) -> Result<(), String> {
        self.db.execute(
            "UPDATE tasks SET active = 0, last_error = ? WHERE id = ?",
            &[
                SqlVal::Text(error.chars().take(500).collect()),
                SqlVal::Text(id.to_string()),
            ],
        )?;
        Ok(())
    }

    pub fn cancel(&self, feature: &str, id: &str) -> Result<(), String> {
        self.db.execute(
            "DELETE FROM tasks WHERE id = ? AND feature = ?",
            &[
                SqlVal::Text(id.to_string()),
                SqlVal::Text(feature.to_string()),
            ],
        )?;
        Ok(())
    }
}

#[async_trait]
pub trait TaskExecutor: Send + Sync + 'static {
    async fn execute(&self, task: &ScheduledTask) -> Result<(), String>;
}

#[derive(Debug)]
struct Completion {
    task_id: String,
    result: Result<i64, String>,
}

pub struct Scheduler<P: TaskExecutor> {
    store: TaskStore,
    executor: Arc<P>,
    shutdown: Arc<AtomicBool>,
}

impl<P: TaskExecutor> Scheduler<P> {
    pub fn new(store: TaskStore, executor: Arc<P>, shutdown: Arc<AtomicBool>) -> Self {
        Self {
            store,
            executor,
            shutdown,
        }
    }

    pub async fn run(self) {
        let (tx, mut rx) = mpsc::channel::<Completion>(256);
        let mut running: HashSet<String> = HashSet::new();
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        loop {
            if self.shutdown.load(Ordering::Relaxed) {
                break;
            }
            tokio::select! {
                _ = tick.tick() => {
                    let now = now_secs();
                    let tasks = match self.store.due_tasks(now, 20) {
                        Ok(tasks) => tasks,
                        Err(error) => {
                            eprintln!("scheduler query failed: {error}");
                            continue;
                        }
                    };
                    for task in tasks {
                        if running.contains(&task.id) {
                            continue;
                        }
                        let mut next = task.prev_run + task.every_seconds;
                        if next <= now {
                            next = now + task.every_seconds;
                        }
                        match self.store.claim(&task.id, task.prev_run, next, now) {
                            Ok(false) => continue,
                            Err(_) => continue,
                            Ok(true) => {}
                        }
                        running.insert(task.id.clone());
                        let executor = self.executor.clone();
                        let complete = tx.clone();
                        let id = task.id.clone();
                        tokio::spawn(async move {
                            let started = now_secs();
                            let result = executor.execute(&task).await.map(|()| started);
                            let _ = complete.send(Completion { task_id: id, result }).await;
                        });
                    }
                }
                Some(done) = rx.recv() => {
                    running.remove(&done.task_id);
                    match done.result {
                        Ok(finished) => {
                            let _ = self.store.finish_ok(&done.task_id, finished);
                        }
                        Err(error) => {
                            let now = now_secs();
                            let _ = self.store.finish_failure(&done.task_id, now, &error);
                        }
                    }
                }
            }
        }
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Recording {
        seen: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl TaskExecutor for Recording {
        async fn execute(&self, task: &ScheduledTask) -> Result<(), String> {
            self.seen
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(task.id.clone());
            Ok(())
        }
    }

    #[tokio::test]
    async fn scheduler_claims_and_runs_due_task_once_per_tick() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("acumen-sched-{}-{nanos}.db", std::process::id()));
        let db = Arc::new(Db::open(&path).unwrap());
        let now = now_secs();
        db.execute(
            "INSERT INTO tasks(id, plugin_id, feature, generation, login_id, platform, adapter, channel_id, payload, every_seconds, next_run, active, created_at, updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            &[
                SqlVal::Text("t1".into()), SqlVal::Text("p".into()), SqlVal::Text("echo".into()),
                SqlVal::Int(1), SqlVal::Text("red:1".into()), SqlVal::Text("red".into()),
                SqlVal::Text("satori-qq".into()), SqlVal::Text("g1".into()), SqlVal::Text("{}".into()),
                SqlVal::Int(5), SqlVal::Int(now - 1), SqlVal::Int(1), SqlVal::Int(now), SqlVal::Int(now),
            ],
        ).unwrap();
        let store = TaskStore::new(db);
        let rec = Arc::new(Recording {
            seen: Mutex::new(Vec::new()),
        });
        let shutdown = Arc::new(AtomicBool::new(false));
        let scheduler = Scheduler::new(store, rec.clone(), shutdown.clone());
        let handle = tokio::spawn(scheduler.run());
        tokio::time::sleep(Duration::from_millis(1200)).await;
        shutdown.store(true, Ordering::Relaxed);
        let _ = tokio::time::timeout(Duration::from_millis(300), handle).await;
        let seen = rec.seen.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert_eq!(seen, vec!["t1".to_string()]);
        let _ = std::fs::remove_file(path);
    }
}
