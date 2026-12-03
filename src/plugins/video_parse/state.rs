//! 同一人同一会话的作品去重：活跃名额靠 RAII，只有发成功才记入十分钟历史。

use crate::storage::JsonState;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::{LazyLock, Mutex},
};

use super::LOG_TARGET;

const REPEAT_WINDOW_SECONDS: i64 = 600;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
struct Key {
    target_id: String,
    requester: String,
    #[serde(alias = "bvid")]
    video: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Taken {
    #[serde(flatten)]
    key: Key,
    created_ts: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    takes: Vec<Taken>,
}

static STORE: JsonState<State> =
    JsonState::new(LOG_TARGET, "video_parse", "state.json", "取片记录");
static IN_FLIGHT: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Mutex::default);

pub(super) struct Lease(Option<Key>);

impl Lease {
    pub async fn claim(target: &str, requester: &str, video: &str) -> Option<Self> {
        if requester.is_empty() {
            return Some(Self(None));
        }
        let key = Key {
            target_id: target.to_owned(),
            requester: requester.to_owned(),
            video: video.to_owned(),
        };
        if !IN_FLIGHT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.clone())
        {
            return None;
        }
        let lease = Self(Some(key.clone()));
        let now = chrono::Utc::now().timestamp();
        let recent = STORE
            .read(|state| {
                state
                    .takes
                    .iter()
                    .any(|t| t.created_ts >= now - REPEAT_WINDOW_SECONDS && t.key == key)
            })
            .await;
        if recent { None } else { Some(lease) }
    }

    pub async fn complete(self) {
        if let Some(key) = &self.0 {
            let now = chrono::Utc::now().timestamp();
            STORE
                .with(|state| {
                    state
                        .takes
                        .retain(|t| t.created_ts >= now - REPEAT_WINDOW_SECONDS);
                    state.takes.push(Taken {
                        key: key.clone(),
                        created_ts: now,
                    });
                })
                .await;
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(key) = &self.0 {
            IN_FLIGHT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(key);
        }
    }
}
