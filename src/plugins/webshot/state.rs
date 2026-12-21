//! 同会话网页链接去重。
//!
//! 同一群聊里，同一群友在短时间内反复发同一个链接、或不同群友紧跟着转发同一个
//! 链接，截出来的都是同一张网页，重复发进群里只会刷屏。这里按「会话 + 链接」
//! 记下最近成功截过的网页：同一人按配置的窗口去重，其他人只在一个很短的合并
//! 窗口内去重；正在截图中的同一链接也直接跳过，避免两条消息同时占住浏览器。
//!
//! 只有真正发出去之后才记账（[`Lease::complete`]）：截失败、验证页或发送失败
//! 都不算数，下次再发仍可重试；租约在释放前一直占着「截图中」名额。

use super::LOG_TARGET;
use crate::storage::JsonState;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use url::Url;

/// 同一群友重复发同一链接的默认去重窗口（秒）。
pub(super) const DEFAULT_WINDOW_SECONDS: u64 = 600;
/// 其他群友在同一会话里转发同一链接的合并窗口（秒）。
pub(super) const CROSS_USER_WINDOW_SECONDS: u64 = 30;
/// 配置允许的最大窗口：7 天。再长只会让旧记录白白占着状态文件。
pub(super) const MAX_WINDOW_SECONDS: u64 = 7 * 24 * 60 * 60;
/// 记录条数上限，防止异常窗口下状态文件无限增长。
const MAX_ENTRIES: usize = 4096;

/// 去重键：同一会话里的同一个网页地址。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    target_id: String,
    url: String,
}

/// 一条已经截图发出去的记录。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Taken {
    target_id: String,
    #[serde(default)]
    requester: String,
    url: String,
    created_ts: i64,
}

impl Taken {
    fn blocks(&self, key: &Key, requester: &str, now: i64, window: u64, cross: u64) -> bool {
        if self.target_id != key.target_id || self.url != key.url {
            return false;
        }
        let limit = if self.requester == requester {
            window
        } else {
            cross.min(window)
        };
        if limit == 0 {
            return false;
        }
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        self.created_ts >= now.saturating_sub(limit)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    takes: Vec<Taken>,
}

static STORE: JsonState<State> =
    JsonState::new(LOG_TARGET, "webshot", "dedup.json", "截图去重记录");
/// 正在截图中的「会话 + 链接」。不放进持久状态，进程退出就自然释放。
static IN_FLIGHT: LazyLock<Mutex<HashSet<Key>>> = LazyLock::new(Mutex::default);
/// 本次启动跳过（命中已截记录或正在截图）的链接次数，控制台「现在的情况」用。
static SKIPPED: AtomicU64 = AtomicU64::new(0);

/// 把链接归一成去重键：去掉 `#锚点` 与常见分享/统计参数，其余查询参数按名排序。
///
/// 同一篇文章从 QQ / 微信分享出来时常带不同的 `utm_*`、`share_source`、`ts`
/// 参数，不收拾的话会被当成不同网页。保留路径、主机与有意义的查询参数，不去猜
/// 站点自己的语义（例如 `id`、`p`、`page`）。
pub(super) fn url_key(url: &Url) -> String {
    let mut clean = url.clone();
    clean.set_fragment(None);
    let mut pairs: Vec<(String, String)> = clean
        .query_pairs()
        .filter(|(key, _)| !is_tracking_param(key))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    if pairs.is_empty() {
        clean.set_query(None);
    } else {
        pairs.sort();
        let mut query = clean.query_pairs_mut();
        query.clear().extend_pairs(pairs);
    }
    clean.to_string()
}

fn is_tracking_param(key: &str) -> bool {
    let key = key.trim().to_ascii_lowercase();
    key.starts_with("utm_")
        || matches!(
            key.as_str(),
            "spm"
                | "scm"
                | "fbclid"
                | "gclid"
                | "msclkid"
                | "dclid"
                | "twclid"
                | "igshid"
                | "mc_cid"
                | "mc_eid"
                | "email_hash"
                | "trk"
                | "cnl"
                | "share_source"
                | "share_source_id"
                | "share_from"
                | "share_tag"
                | "share_token"
                | "shareid"
                | "share_medium"
                | "sharesource"
                | "vd_source"
                | "from"
                | "isappinstalled"
                | "ts"
                | "si"
        )
}

/// 占着「截图中」名额的守卫：无论正常返回、失败还是任务被取消，离开作用域就释放。
struct InFlight {
    key: Key,
}

impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.key);
    }
}

/// 一条链接截图的去重租约。拿到它表示可以开始截图；`complete` 后才写入历史。
pub(super) struct Lease {
    key: Key,
    requester: String,
    window: u64,
    flight: Option<InFlight>,
}

impl Lease {
    /// 申请截图资格；返回 `None` 表示这个会话里的同一网页最近刚截过（或正在截）。
    ///
    /// `window_seconds == 0` 关闭去重：返回一个不记账的租约，每次照常截图。
    pub(super) async fn claim(
        target: &str,
        requester: &str,
        url: &str,
        window_seconds: u64,
    ) -> Option<Self> {
        let key = Key {
            target_id: target.to_owned(),
            url: url.to_owned(),
        };
        if window_seconds == 0 {
            return Some(Self {
                key,
                requester: requester.to_owned(),
                window: 0,
                flight: None,
            });
        }
        let window = window_seconds.min(MAX_WINDOW_SECONDS);
        let inserted = IN_FLIGHT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.clone());
        if !inserted {
            SKIPPED.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        // 插入之后立刻做成守卫：下面读盘失败或任务被取消都会自动把名额放回去。
        let flight = InFlight { key: key.clone() };
        let now = chrono::Utc::now().timestamp();
        let cross = CROSS_USER_WINDOW_SECONDS.min(window);
        let recent = STORE
            .read(|state| {
                state
                    .takes
                    .iter()
                    .any(|taken| taken.blocks(&key, requester, now, window, cross))
            })
            .await;
        if recent {
            drop(flight);
            SKIPPED.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Some(Self {
            key,
            requester: requester.to_owned(),
            window,
            flight: Some(flight),
        })
    }

    /// 截图已经成功发出：记下这次结果，窗口从此刻重新计算。
    pub(super) async fn complete(self) {
        if self.flight.is_none() {
            return;
        }
        let now = chrono::Utc::now().timestamp();
        let key = self.key.clone();
        let requester = self.requester.clone();
        let window = i64::try_from(self.window).unwrap_or(i64::MAX);
        STORE
            .with(|state| {
                state
                    .takes
                    .retain(|taken| taken.created_ts >= now.saturating_sub(window));
                state.takes.retain(|taken| {
                    !(taken.target_id == key.target_id
                        && taken.url == key.url
                        && taken.requester == requester)
                });
                state.takes.push(Taken {
                    target_id: key.target_id.clone(),
                    requester: requester.clone(),
                    url: key.url.clone(),
                    created_ts: now,
                });
                if state.takes.len() > MAX_ENTRIES {
                    state.takes.sort_by_key(|taken| taken.created_ts);
                    let excess = state.takes.len() - MAX_ENTRIES;
                    state.takes.drain(..excess);
                }
            })
            .await;
    }
}

/// 启动时把去重记录读进内存，控制台打开插件页时就能看到窗口内的条数。
pub(super) async fn preload() {
    STORE.preload().await;
}

/// 目前还在去重窗口内的记录数（只读快照，不落盘）。
pub(super) fn recent_count(window_seconds: u64) -> usize {
    let window = i64::try_from(window_seconds.min(MAX_WINDOW_SECONDS)).unwrap_or(i64::MAX);
    let now = chrono::Utc::now().timestamp();
    let Some(state) = STORE.peek() else {
        return 0;
    };
    state
        .takes
        .iter()
        .filter(|taken| taken.created_ts >= now.saturating_sub(window))
        .count()
}

/// 本次启动跳过（命中已截记录或正在截图）的链接次数。
pub(super) fn skipped_count() -> u64 {
    SKIPPED.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_key(target: &str, url: &str) -> Key {
        Key {
            target_id: target.into(),
            url: url.into(),
        }
    }

    #[test]
    fn url_key_strips_tracking_and_fragment_and_sorts_query() {
        let a =
            Url::parse("https://Example.com/post?id=7&utm_source=qq&share_source=qq#top").unwrap();
        let b =
            Url::parse("https://example.com/post?share_source=wx&id=7&utm_medium=social").unwrap();
        assert_eq!(url_key(&a), url_key(&b));
        assert_eq!(url_key(&a), "https://example.com/post?id=7");

        // 有意义的参数不能被抹掉，不同路径与主机仍是不同网页。
        let c = Url::parse("https://example.com/post?id=8").unwrap();
        let d = Url::parse("https://example.com/other?id=7").unwrap();
        assert_ne!(url_key(&a), url_key(&c));
        assert_ne!(url_key(&a), url_key(&d));
        // 无查询串时不要留下多余的 `?`。
        let bare = Url::parse("https://example.com/a/?utm_source=x#frag").unwrap();
        assert_eq!(url_key(&bare), "https://example.com/a/");
    }

    #[test]
    fn same_person_blocks_for_the_whole_window_and_others_only_briefly() {
        let now = 10_000;
        let key = make_key("g:1", "https://example.com/a");
        let taken = Taken {
            target_id: "g:1".into(),
            requester: "alice".into(),
            url: "https://example.com/a".into(),
            created_ts: now - 600,
        };
        // 同一人窗口（600 秒）内命中，窗口外放过。
        assert!(taken.blocks(&key, "alice", now, 600, 30));
        assert!(!taken.blocks(&key, "alice", now + 1, 600, 30));
        // 其他群友只在 30 秒的合并窗口里命中：600 秒前的记录不拦他们。
        assert!(!taken.blocks(&key, "bob", now, 600, 30));
        let recent = Taken {
            created_ts: now - 30,
            ..taken.clone()
        };
        assert!(recent.blocks(&key, "alice", now, 600, 30));
        assert!(recent.blocks(&key, "bob", now, 600, 30));
        let almost = Taken {
            created_ts: now - 31,
            ..taken.clone()
        };
        assert!(almost.blocks(&key, "alice", now, 600, 30));
        assert!(!almost.blocks(&key, "bob", now, 600, 30));
        // 不同会话或不同网页互不影响。
        assert!(!taken.blocks(&make_key("g:2", "https://example.com/a"), "alice", now, 600, 30));
        assert!(!taken.blocks(&make_key("g:1", "https://example.com/b"), "alice", now, 600, 30));
        // 关闭去重（窗口 0）一律不拦。
        assert!(!taken.blocks(&key, "alice", now, 0, 30));
    }
}
