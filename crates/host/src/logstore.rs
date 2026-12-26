//! 系统日志增量缓存：只解析各日志文件新增的字节，常驻最近 80000 行。
//!
//! 旧实现每次 `/api/logs` 都会重新读取并脱敏目录下全部日志文件（生产 5 MiB 约 35ms）；
//! 这里按文件记录字节偏移、mtime 与行号，只在文件追加时读取尾部新内容，查询直接从内存
//! 过滤并保持原有排序口径（时间戳 → 文件最近修改顺序 → 行号）。

use crate::configapi::LogsQuery;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

const LOG_CAP: usize = 80_000;
const READ_CHUNK: u64 = 2 * 1024 * 1024;
/// 同一瞬间的重复查询不再反复 read_dir/stat 全部日志文件；250ms 内复用目录快照。
/// 实时日志页通过 SSE 推送新行，轮询回退间隔为 4s，不受此窗口影响。
const REFRESH_TTL_MS: u64 = 250;

pub struct LogStore {
    inner: Mutex<Inner>,
}

struct Inner {
    dir: PathBuf,
    entries: VecDeque<Entry>,
    files: HashMap<String, FileState>,
    file_metas: Vec<(String, u64, i64)>,
    last_refresh_ms: u64,
    seq: u64,
    sorted: bool,
    revision: u64,
    cache: HashMap<String, (u64, Arc<Vec<u8>>)>,
}

struct Entry {
    ts: i64,
    order: u64,
    file: String,
    idx: u64,
    level: &'static str,
    text: String,
}

struct FileState {
    offset: u64,
    mtime_ns: u128,
    inode: u64,
    idx: u64,
    order: u64,
    pending: Vec<u8>,
}

impl LogStore {
    pub fn new(dir: &PathBuf) -> Self {
        Self {
            inner: Mutex::new(Inner {
                dir: dir.clone(),
                entries: VecDeque::new(),
                files: HashMap::new(),
                file_metas: Vec::new(),
                last_refresh_ms: 0,
                seq: 0,
                sorted: true,
                revision: 0,
                cache: HashMap::new(),
            }),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn query(&self, q: &LogsQuery) -> Value {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.ensure_fresh();
        inner.build(q)
    }

    /// 控制台 JSON 字节响应：同一目录修订与查询条件直接复用序列化结果，避免重复构造 2000 条 Value 与 JSON。
    pub fn query_bytes(&self, q: &LogsQuery) -> Arc<Vec<u8>> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.ensure_fresh();
        let revision = inner.revision;
        let key = format!(
            "{}|{}|{}|{}|{}",
            revision,
            q.file.as_deref().unwrap_or(""),
            q.limit,
            q.level.trim().to_ascii_lowercase(),
            q.query.trim().to_ascii_lowercase()
        );
        if let Some((rev, bytes)) = inner.cache.get(&key) {
            if *rev == revision {
                return bytes.clone();
            }
        }
        let value = inner.build(q);
        let bytes = Arc::new(serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec()));
        if inner.cache.len() >= 24 {
            inner.cache.clear();
        }
        inner.cache.insert(key, (revision, bytes.clone()));
        bytes
    }
}

impl Inner {
    fn ensure_fresh(&mut self) {
        let now = crate::util::now_ms();
        if now.saturating_sub(self.last_refresh_ms) >= REFRESH_TTL_MS {
            self.refresh();
            self.last_refresh_ms = now;
        }
    }

    fn ensure_sorted(&mut self) {
        if !self.sorted {
            let entries = self.entries.make_contiguous();
            entries.sort_by(|a, b| {
                a.ts.cmp(&b.ts)
                    .then(a.order.cmp(&b.order))
                    .then(a.idx.cmp(&b.idx))
            });
            self.sorted = true;
        }
    }

    fn build(&mut self, q: &LogsQuery) -> Value {
        self.ensure_sorted();
        let files: Vec<Value> = self
            .file_metas
            .iter()
            .map(|(name, size, mtime)| json!({"name": name, "size": size, "mtime": mtime}))
            .collect();
        let limit = q.limit.clamp(1, 5000);
        let qlow = q.query.trim().to_ascii_lowercase();
        let lvl = q.level.trim().to_ascii_lowercase();
        let file_filter = q.file.as_deref().unwrap_or("").trim();
        let unfiltered =
            file_filter.is_empty() && (lvl.is_empty() || lvl == "all") && qlow.is_empty();
        let (entries, lines, total): (Vec<Value>, Vec<String>, usize) = if unfiltered {
            // 高频路径：无筛选时从队尾反向取最近 limit 条，O(limit) 而非扫描全部常驻行。
            let total = self.entries.len();
            let take = limit.min(total);
            let mut entries = Vec::with_capacity(take);
            let mut lines = Vec::with_capacity(take);
            for entry in self.entries.iter().rev().take(take) {
                lines.push(entry.text.clone());
                entries.push(json!({"file": entry.file, "level": entry.level, "text": entry.text}));
            }
            entries.reverse();
            lines.reverse();
            (entries, lines, total)
        } else {
            let mut matched: Vec<&Entry> = Vec::new();
            for entry in &self.entries {
                if !file_filter.is_empty() && entry.file != file_filter {
                    continue;
                }
                if !lvl.is_empty() && lvl != "all" && entry.level != lvl {
                    continue;
                }
                if !qlow.is_empty() && !entry.text.to_ascii_lowercase().contains(&qlow) {
                    continue;
                }
                matched.push(entry);
            }
            let total = matched.len();
            let start = total.saturating_sub(limit);
            let picked = &matched[start..];
            let entries: Vec<Value> = picked
                .iter()
                .map(|e| json!({"file": e.file, "level": e.level, "text": e.text}))
                .collect();
            let lines: Vec<String> = picked.iter().map(|e| e.text.clone()).collect();
            (entries, lines, total)
        };
        json!({"ok": true, "lines": lines, "entries": entries, "files": files, "total": total, "returned": lines.len()})
    }

    fn refresh(&mut self) {
        let mut changed = false;
        let mut found: Vec<(String, PathBuf, u64, i64, u128, u64)> = Vec::new();
        let Ok(read) = std::fs::read_dir(&self.dir) else {
            self.file_metas.clear();
            return;
        };
        for entry in read.flatten() {
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if !name.ends_with(".log") || name.contains('/') || name.contains('\\') {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            #[cfg(unix)]
            let inode = {
                use std::os::unix::fs::MetadataExt;
                meta.ino()
            };
            #[cfg(not(unix))]
            let inode = 0u64;
            found.push((name, path, meta.len(), mtime, mtime_ns, inode));
        }
        // 与旧 read_logs 一致：最近修改的文件在前，同名稳定排序。
        found.sort_by(|a, b| b.3.cmp(&a.3).then(a.0.cmp(&b.0)));
        let present: HashSet<&str> = found.iter().map(|f| f.0.as_str()).collect();
        let before_files = self.files.len();
        let before_entries = self.entries.len();
        let old_metas: Vec<(String, u64, i64)> = found
            .iter()
            .map(|(name, _, size, mtime, _, _)| (name.clone(), *size, *mtime))
            .collect();
        if old_metas != self.file_metas {
            changed = true;
        }
        self.files.retain(|name, _| present.contains(name.as_str()));
        if self.files.len() != before_files {
            changed = true;
        }
        if self
            .entries
            .iter()
            .any(|e| !present.contains(e.file.as_str()))
        {
            self.entries.retain(|e| present.contains(e.file.as_str()));
            changed = true;
        }
        for (order, (name, path, len, _, mtime_ns, inode)) in found.iter().enumerate() {
            let order = order as u64;
            let state = self.files.entry(name.clone()).or_insert_with(|| FileState {
                offset: 0,
                mtime_ns: 0,
                inode: 0,
                idx: 0,
                order,
                pending: Vec::new(),
            });
            let reset = *len < state.offset
                || (*inode != 0 && state.inode != 0 && *inode != state.inode)
                || (*len == state.offset
                    && state.mtime_ns != 0
                    && *mtime_ns != state.mtime_ns
                    && state.offset > 0);
            if reset {
                self.entries.retain(|e| e.file != *name);
                state.offset = 0;
                state.idx = 0;
                state.pending.clear();
                self.sorted = false;
                changed = true;
            }
            state.order = order;
            state.mtime_ns = *mtime_ns;
            state.inode = *inode;
            if *len > state.offset {
                if let Ok(mut file) = std::fs::File::open(path) {
                    if file.seek(SeekFrom::Start(state.offset)).is_err() {
                        continue;
                    }
                    let want = (*len - state.offset).min(READ_CHUNK) as usize;
                    let mut bytes = vec![0u8; want];
                    let Ok(n) = file.read(&mut bytes) else {
                        continue;
                    };
                    bytes.truncate(n);
                    state.offset += n as u64;
                    let mut combined = std::mem::take(&mut state.pending);
                    combined.extend_from_slice(&bytes);
                    let mut start = 0usize;
                    for (i, b) in combined.iter().enumerate() {
                        if *b != b'\n' {
                            continue;
                        }
                        let raw = &combined[start..i];
                        start = i + 1;
                        let text = String::from_utf8_lossy(raw);
                        let text = text.trim_end_matches('\r');
                        if text.trim().is_empty() {
                            continue;
                        }
                        let text = crate::console::redact_log_line(text);
                        let level = crate::configapi::line_level(&text);
                        let ts = line_timestamp(&text);
                        let entry = Entry {
                            ts,
                            order,
                            file: name.clone(),
                            idx: state.idx,
                            level,
                            text,
                        };
                        state.idx += 1;
                        self.seq += 1;
                        if self.entries.len() >= LOG_CAP {
                            self.entries.pop_front();
                        }
                        if let Some(last) = self.entries.back() {
                            if last.ts > entry.ts {
                                self.sorted = false;
                            }
                        }
                        self.entries.push_back(entry);
                        changed = true;
                    }
                    if start < combined.len() {
                        state.pending = combined[start..].to_vec();
                    }
                }
            }
        }
        if self.entries.len() != before_entries {
            changed = true;
        }
        self.file_metas = old_metas;
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

fn line_timestamp(text: &str) -> i64 {
    let digits: String = text
        .trim_start_matches(|c: char| !c.is_ascii_digit())
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if digits.is_empty() {
        return 0;
    }
    if digits.len() >= 19 && !digits.contains('.') {
        // 旧版并发写入把两条时间戳粘在一起（如 17980235811798023581），取前 10 位秒。
        digits[..10].parse::<i64>().unwrap_or(0)
    } else {
        digits
            .parse::<f64>()
            .ok()
            .map(|v| {
                if v > 1e12 {
                    (v / 1000.0) as i64
                } else {
                    v as i64
                }
            })
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logstore_reads_incrementally_and_filters() {
        let dir = std::env::temp_dir().join(format!("acumen-logs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("plugin-host.log"),
            "100 hello config\n101 warn warn line\n",
        )
        .unwrap();
        std::fs::write(dir.join("plugin-echo.log"), "102 echo line\n").unwrap();
        let store = LogStore::new(&dir);
        let q = LogsQuery {
            file: None,
            limit: 100,
            query: String::new(),
            level: String::new(),
        };
        let v = store.query(&q);
        assert_eq!(v["entries"].as_array().unwrap().len(), 3);
        let filtered = store.query(&LogsQuery {
            file: Some("plugin-host.log".into()),
            limit: 100,
            query: "config".into(),
            level: String::new(),
        });
        assert_eq!(filtered["entries"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["entries"][0]["text"], "100 hello config");
        let warn = store.query(&LogsQuery {
            file: None,
            limit: 100,
            query: String::new(),
            level: "warn".into(),
        });
        assert_eq!(warn["entries"].as_array().unwrap().len(), 1);
        // 追加只读新字节并保留旧记录（超过 250ms 目录快照窗口后刷新）
        std::thread::sleep(std::time::Duration::from_millis(270));
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join("plugin-host.log"))
            .unwrap();
        use std::io::Write;
        writeln!(f, "103 appended error").unwrap();
        let after = store.query(&q);
        assert_eq!(after["entries"].as_array().unwrap().len(), 4);
        let err = store.query(&LogsQuery {
            file: None,
            limit: 100,
            query: "appended".into(),
            level: String::new(),
        });
        assert_eq!(err["entries"].as_array().unwrap().len(), 1);
        assert_eq!(err["entries"][0]["level"], "error");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
