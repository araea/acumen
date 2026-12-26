//! 宿主定时任务接线：持久任务与调度 actor 位于 acumen-scheduler。

use crate::app::App;
use crate::event::InboundEvent;
use acumen_scheduler::{ScheduledTask, Scheduler, TaskExecutor, TaskStore};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;

struct HostExecutor {
    app: Arc<App>,
    store: TaskStore,
}

#[async_trait]
impl TaskExecutor for HostExecutor {
    async fn execute(&self, task: &ScheduledTask) -> Result<(), String> {
        let app = &self.app;
        let index = app.index();
        let Some(entry) = index.features.get(&task.feature) else {
            let _ = self.store.disable(&task.id, "feature not installed");
            return Ok(());
        };
        if !entry.enabled {
            return Ok(());
        }
        // 只按任务显式绑定的 login_id / platform 解析连接；禁止跨平台兜底或从最近会话猜测。
        let resolved = if !task.login_id.is_empty() {
            match app.satori.lookup_connection(&task.login_id) {
                Some(conn) => {
                    if !task.platform.is_empty() && conn.platform != task.platform {
                        Err(format!(
                            "login {} belongs to platform {}, not {}",
                            task.login_id, conn.platform, task.platform
                        ))
                    } else if conn.online || conn.events_live {
                        Ok(conn)
                    } else {
                        Err(format!("login {} is offline", task.login_id))
                    }
                }
                None => Err(format!("login {} is not connected", task.login_id)),
            }
        } else if !task.platform.is_empty() {
            app.satori
                .resolve_connection(&task.platform, &task.adapter, "")
                .map_err(|(_, message)| message)
        } else {
            Err("task has no bound platform or login".to_string())
        };
        let conn = match resolved {
            Ok(conn) => conn,
            Err(reason) => {
                app.log_line(&format!(
                    "schedule task {} for {} skipped: {reason}",
                    task.id, task.feature
                ));
                self.store
                    .finish_failure(&task.id, crate::util::now_secs(), &reason)?;
                return Ok(());
            }
        };
        let event = InboundEvent {
            topic: "schedule.tick".into(),
            event_id: format!("schedule:{}:{}", task.id, task.prev_run),
            platform: conn.platform.clone(),
            adapter: conn.adapter.clone(),
            login_id: conn.login_id.clone(),
            self_id: conn.self_id.clone(),
            channel_id: task.channel_id.clone(),
            group_id: task
                .payload
                .get("__group_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            user_id: "scheduler".into(),
            message_id: String::new(),
            text: String::new(),
            reply_to: None,
            segments: Value::Null,
            raw: task.payload.clone(),
            timestamp: crate::util::now_secs(),
            received_at: crate::util::now_ms(),
            is_self: false,
            manual_self: false,
            actor: None,
            call_chain: vec![format!("task:{}", task.id)],
            skip_features: Vec::new(),
            session_id: conn.session_id.clone(),
            session_epoch: conn.session_epoch,
            sequence: 0,
            echo_of: None,
            late_session: false,

            user_official: false,
        };
        app.invoke_feature(
            &task.feature,
            "pipeline",
            &event,
            None,
            crate::pipeline::event_timeout_ms(),
        )
        .await
        .map(|_| ())
        .map_err(|error| {
            app.log_line(&format!(
                "schedule task {} for {} failed: {error}",
                task.id, task.feature
            ));
            error.to_string()
        })
    }
}

pub async fn run_scheduler(app: Arc<App>) {
    let store = TaskStore::new(app.db.clone());
    let executor = Arc::new(HostExecutor {
        app: app.clone(),
        store: store.clone(),
    });
    let scheduler = Scheduler::new(store, executor, app.shutdown.clone());
    scheduler.run().await;
}
