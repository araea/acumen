//! 同一会话内的作品去重：同一作品无论由谁、用哪种链接形式分享，活跃名额靠 RAII，
//! 只有发成功才记历史。小程序卡、b23 短链、AV/BV、分 P 别名会先由取片端归一成
//! `bilibili:BV…:cid` 这样的作品键，再到这里统一比较：同一人十分钟内不重复解析，
//! 不同人（例如其他机器人转发的同一作品短链）在短时间内也只保留一份。

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

const REPEAT_WINDOW_SECONDS: i64 = 600;
/// 不同人分享同一作品时的合并窗口，足够覆盖其他机器人转发或解析摘要的延迟。
const CROSS_REQUESTER_WINDOW_SECONDS: i64 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    target_id: String,
    video: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Taken {
    target_id: String,
    #[serde(default)]
    requester: String,
    #[serde(alias = "bvid")]
    video: String,
    created_ts: i64,
}

impl Taken {
    fn blocks(&self, key: &Key, requester: &str, now: i64) -> bool {
        if self.target_id != key.target_id || self.video != key.video {
            return false;
        }
        let window = if self.requester == requester {
            REPEAT_WINDOW_SECONDS
        } else {
            CROSS_REQUESTER_WINDOW_SECONDS
        };
        self.created_ts >= now - window
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct State {
    #[serde(default)]
    takes: Vec<Taken>,
}

static IN_FLIGHT: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Mutex::default);

pub(super) fn load_state(path: &Path) -> State {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_state(path: &Path, state: &State) {
    let Some(dir) = path.parent() else {
        return;
    };
    let _ = std::fs::create_dir_all(dir);
    if let Ok(text) = serde_json::to_string_pretty(state) {
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

pub(super) struct Lease {
    key: Key,
    requester: String,
    path: PathBuf,
}

impl Lease {
    pub async fn claim(
        state_path: &Path,
        target: &str,
        requester: &str,
        video: &str,
    ) -> Option<Self> {
        let key = Key {
            target_id: target.to_owned(),
            video: video.to_owned(),
        };
        if !IN_FLIGHT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.clone())
        {
            return None;
        }
        let now = chrono::Utc::now().timestamp();
        let state = load_state(state_path);
        let recent = state.takes.iter().any(|t| t.blocks(&key, requester, now));
        if recent {
            IN_FLIGHT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&key);
            return None;
        }
        Some(Self {
            key,
            requester: requester.to_owned(),
            path: state_path.to_path_buf(),
        })
    }

    pub async fn complete(self) {
        let now = chrono::Utc::now().timestamp();
        let mut state = load_state(&self.path);
        state
            .takes
            .retain(|t| t.created_ts >= now - REPEAT_WINDOW_SECONDS);
        state.takes.push(Taken {
            target_id: self.key.target_id.clone(),
            requester: self.requester.clone(),
            video: self.key.video.clone(),
            created_ts: now,
        });
        save_state(&self.path, &state);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_person_repeats_for_ten_minutes_others_coalesce_briefly() {
        let key = Key {
            target_id: "g:1".into(),
            video: "bilibili:BV1:2".into(),
        };
        let now = 1_000;
        let same = Taken {
            target_id: "g:1".into(),
            requester: "alice".into(),
            video: "bilibili:BV1:2".into(),
            created_ts: now - REPEAT_WINDOW_SECONDS,
        };
        assert!(same.blocks(&key, "alice", now));
        assert!(!same.blocks(&key, "bot", now));
        let just_now = Taken {
            created_ts: now - CROSS_REQUESTER_WINDOW_SECONDS,
            ..same.clone()
        };
        assert!(just_now.blocks(&key, "bot", now));
        let other_user_old = Taken {
            created_ts: now - CROSS_REQUESTER_WINDOW_SECONDS - 1,
            ..same.clone()
        };
        assert!(!other_user_old.blocks(&key, "bot", now));
        assert!(other_user_old.blocks(&key, "alice", now));
        let other_target = Taken {
            target_id: "g:2".into(),
            ..same.clone()
        };
        assert!(!other_target.blocks(&key, "alice", now));
        let old = Taken {
            created_ts: now - REPEAT_WINDOW_SECONDS - 1,
            ..same.clone()
        };
        assert!(!old.blocks(&key, "alice", now));
        let legacy: Taken = serde_json::from_str(
            r#"{"target_id":"g:1","requester":"old","video":"bilibili:BV1:2","created_ts":999}"#,
        )
        .unwrap();
        assert!(legacy.blocks(&key, "old", now));
        let legacy_bvid: Taken =
            serde_json::from_str(r#"{"target_id":"g:1","bvid":"bilibili:BV1:2","created_ts":999}"#)
                .unwrap();
        assert!(legacy_bvid.blocks(&key, "old", now));
    }
}
