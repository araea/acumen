//! 长跑留下的垃圾：每次启动扫一遍。
//!
//! 这些文件正常退出时都会自己清掉，只有进程被 SIGKILL、或某个版本忘了收尾，
//! 才会一直留在盘上。手机上这点空间经不起它们按月累积：
//!
//! - `*.tmp-*`：原子写的中途文件（[`crate::storage::write_atomic`]）；
//! - `runs/<hex>/`：一次智能体调用的工作目录（`ScratchDir` 的 `Drop` 清）；
//! - `video_parse/job-*/`、`*.part`：取片下载被打断的工作目录与残片；
//! - `media/`、`mj-images/`：生成出来只为当次发送的成品；
//! - `*.backup-*` / `*.before-*` / `*.bak-*`：人设、配置文件每次保存抄的一份旧稿；
//! - svlogd 目录里的 `@*.u`：旧版本挂了日志处理器时留下的「未处理」档，svlogd
//!   自己只认 `@*.s`，一辈子不打扫它们（实测攒到 144 MB）。
//!
//! 判据一律是「够旧」：启动这一刻还在写的东西不会超过一小时，够旧的只可能是
//! 上一个进程的遗物。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 启动时扫掉的残留：正常退出会自己清，留下的是崩溃或旧版本的遗物。
pub fn sweep() {
    let data = crate::storage::data_root();
    if let Ok(root) = &data {
        sweep_data(root);
    }
    sweep_logs();
}

/// `data/` 下的扫描。目录很浅（`data/<插件>/<子目录>`），自己走一层就够，
/// 不必为它引进一个 walkdir 依赖。
fn sweep_data(root: &Path) {
    let now = SystemTime::now();
    let mut removed = Sweep::default();
    walk(root, 0, now, &mut removed);
    if removed.count > 0 {
        info!(
            target: "Maintenance",
            "清掉 {} 个残留文件，释放 {}",
            removed.count,
            human(removed.bytes)
        );
    }
}

#[derive(Default)]
struct Sweep {
    count: usize,
    bytes: u64,
}

impl Sweep {
    fn remove(&mut self, path: &Path) {
        let bytes = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if fs::remove_file(path).is_ok() {
            self.count += 1;
            self.bytes += bytes;
        }
    }

    fn remove_tree(&mut self, path: &Path) {
        let bytes = tree_size(path);
        if fs::remove_dir_all(path).is_ok() {
            self.count += 1;
            self.bytes += bytes;
        }
    }
}

fn walk(dir: &Path, depth: usize, now: SystemTime, sweep: &mut Sweep) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let mut subdirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            subdirs.push(entry.path());
        } else if meta.is_file() {
            files.push((
                entry.path(),
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                meta.len(),
            ));
        }
    }

    let name = dir.file_name().and_then(|name| name.to_str()).unwrap_or("");
    prune_media(name, &files, now, sweep);
    prune_backups(&files, sweep);
    for (path, modified, _) in &files {
        let file = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let age = now.duration_since(*modified).unwrap_or_default();
        // 原子写的中途文件：一小时前还没改名，写它的进程早就不在了。
        if file.contains(".tmp-") && age > Duration::from_hours(1) {
            sweep.remove(path);
        }
        // 取片被打断的残片；正常路径由 video_parse 自己收。
        if file.ends_with(".part") && age > Duration::from_hours(6) {
            sweep.remove(path);
        }
    }

    for sub in subdirs {
        let child_name = sub.file_name().and_then(|name| name.to_str()).unwrap_or("");
        if name == "video_parse"
            && child_name
                .strip_prefix("job-")
                .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            if fs::symlink_metadata(&sub).is_ok_and(|meta| {
                meta.is_dir()
                    && meta.modified().is_ok_and(|mtime| {
                        now.duration_since(mtime).unwrap_or_default() > Duration::from_hours(6)
                    })
            }) {
                sweep.remove_tree(&sub);
            }
            continue;
        }
        let name = child_name;
        // 一轮智能体的工作目录活不过一次调用；留六个小时，够避开另一个进程正在跑的。
        if name == "runs" {
            prune_runs(&sub, now, sweep);
            continue;
        }
        if depth < 4 {
            walk(&sub, depth + 1, now, sweep);
        }
    }
}

/// 生成出来的成品只给当次发送用，没有长期保留的意义。
fn prune_media(
    dir_name: &str,
    files: &[(PathBuf, SystemTime, u64)],
    now: SystemTime,
    sweep: &mut Sweep,
) {
    let retention = match dir_name {
        // 画图、写歌、拍片的落点。
        "media" => Retention {
            max_age: Duration::from_hours(24 * 7),
            max_files: 64,
            max_bytes: 256 << 20,
        },
        // 早期 Midjourney 放大结果的缓存，只留最近的一批。
        "mj-images" => Retention {
            max_age: Duration::from_hours(24 * 30),
            max_files: 200,
            max_bytes: 512 << 20,
        },
        _ => return,
    };
    prune_files(files, retention, now, sweep);
}

/// 每次保存都抄一份旧稿，留最近几份就够回头看一眼。
fn prune_backups(files: &[(PathBuf, SystemTime, u64)], sweep: &mut Sweep) {
    const KEEP: usize = 3;
    const MARKERS: [&str; 3] = [".backup-", ".before-", ".bak-"];
    let mut groups: std::collections::HashMap<String, Vec<&(PathBuf, SystemTime, u64)>> =
        std::collections::HashMap::new();
    for file in files {
        let name = file
            .0
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        let Some((stem, _)) = MARKERS
            .iter()
            .find_map(|marker| name.find(marker).map(|at| name.split_at(at)))
        else {
            continue;
        };
        groups.entry(stem.to_string()).or_default().push(file);
    }
    for mut group in groups.into_values() {
        group.sort_by_key(|file| std::cmp::Reverse(file.1));
        for file in group.into_iter().skip(KEEP) {
            sweep.remove(&file.0);
        }
    }
}

/// `runs/` 里每个子目录都是一次调用的工作目录。启动这一刻还活着的可能性只有
/// 「另一个进程正在跑」，所以只收够旧的。
fn prune_runs(runs: &Path, now: SystemTime, sweep: &mut Sweep) {
    let Ok(entries) = fs::read_dir(runs) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if age > Duration::from_hours(6) {
            sweep.remove_tree(&entry.path());
        }
    }
}

fn prune_files(
    files: &[(PathBuf, SystemTime, u64)],
    retention: Retention,
    now: SystemTime,
    sweep: &mut Sweep,
) {
    let mut sorted: Vec<&(PathBuf, SystemTime, u64)> = files.iter().collect();
    sorted.sort_by_key(|file| std::cmp::Reverse(file.1));
    let mut kept = 0usize;
    let mut bytes = 0u64;
    for file in sorted {
        let age = now.duration_since(file.1).unwrap_or_default();
        let fits = kept < retention.max_files
            && bytes + file.2 <= retention.max_bytes
            && age <= retention.max_age;
        if fits {
            kept += 1;
            bytes += file.2;
        } else {
            sweep.remove(&file.0);
        }
    }
}

struct Retention {
    max_age: Duration,
    max_files: usize,
    max_bytes: u64,
}

/// svlogd 的日志目录：`@*.u` 是旧版本留下的，它自己不打扫；`@*.s` 超出配置
/// 份数的也顺手收掉（换过 config 的目录会攒下几十份）。
fn sweep_logs() {
    let prefix =
        std::env::var("PREFIX").unwrap_or_else(|_| "/data/data/com.termux/files/usr".into());
    for (service, default) in [("acumen", 5usize), ("acumen-panel", 2)] {
        let dir = PathBuf::from(&prefix).join("var/log/sv").join(service);
        if !dir.is_dir() {
            continue;
        }
        let keep = retention(&dir).unwrap_or(default);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let now = SystemTime::now();
        let mut rotated: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let file_name = entry.file_name();
            let file_name = file_name.to_string_lossy();
            if !file_name.starts_with('@') {
                continue;
            }
            let age = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|modified| now.duration_since(modified).ok())
                .unwrap_or_default();
            if file_name.ends_with(".u") {
                if age > Duration::from_mins(10) {
                    let _ = fs::remove_file(entry.path());
                }
                continue;
            }
            if file_name.ends_with(".s") {
                rotated.push(entry.path());
            }
        }
        // 名字里的 TAI64N 时间戳按字典序就是按时间。
        rotated.sort();
        let excess = rotated.len().saturating_sub(keep);
        for path in rotated.into_iter().take(excess) {
            let _ = fs::remove_file(path);
        }
    }
}

/// 读 svlogd 配置里的 `n`（保留份数）；没有就交给默认值。
fn retention(dir: &Path) -> Option<usize> {
    let config = fs::read_to_string(dir.join("config")).ok()?;
    config.lines().find_map(|line| {
        line.strip_prefix('n')
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|keep| *keep >= 2)
    })
}

fn tree_size(path: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => tree_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

fn human(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / (1u64 << 20) as f64)
    } else if bytes >= 1 << 10 {
        format!("{:.0} KB", bytes as f64 / (1u64 << 10) as f64)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "acumen-maintenance-{name}-{}-{:x}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path, age: Duration) -> SystemTime {
        let mut file = fs::File::create(path).unwrap();
        file.write_all(b"x").unwrap();
        let when = SystemTime::now() - age;
        file.set_modified(when).unwrap();
        when
    }

    fn age_dir(dir: &Path, age: Duration) {
        let file = fs::File::open(dir).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    #[test]
    fn orphaned_temp_writes_are_swept_but_fresh_ones_keep() {
        let root = scratch("tmp");
        let plugin = root.join("plugin");
        fs::create_dir_all(&plugin).unwrap();
        touch(&plugin.join("state.json.tmp-1-0"), Duration::from_hours(2));
        touch(&plugin.join("state.json.tmp-2-1"), Duration::from_secs(3));
        sweep_data(&root);
        let names: Vec<_> = fs::read_dir(&plugin)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["state.json.tmp-2-1"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_run_directories_are_collected() {
        let root = scratch("runs");
        let runs = root.join("oai").join("runs");
        let old = runs.join("a");
        let old_dir = runs.join("b");
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&old_dir).unwrap();
        touch(&old.join("image.png"), Duration::from_hours(30));
        touch(&old_dir.join("image.png"), Duration::from_hours(30));
        age_dir(&old, Duration::from_hours(30));
        age_dir(&old_dir, Duration::from_hours(30));
        sweep_data(&root);
        assert!(!old.exists());
        assert!(!old_dir.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
