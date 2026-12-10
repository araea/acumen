//! 纸单目录根下的只读索引：知微写，打印 App 读。
//!
//! 文件名已经带上供应商、部位、序、看板与出库单，但文件名里的中文分隔无法可靠
//! 还原成字段，App 也不该去猜。这里把站点给的结构化事实原样存一份，App 只读。
//! 索引不是打印状态：`printed_at` 仍只由 App 写进 `.zhimei-print-state.json`。
//!
//! 索引损坏、版本不认识或写不进去时只降级显示（App 从文件名回退），绝不影响打印。

use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

use crate::storage::write_atomic_public;

/// 文件名与 App 的约定。放在纸单根目录，和月份目录同级。
pub(crate) const INDEX_FILE: &str = ".zhimei-paper-index.json";

/// 当前索引版本。App 只认 1；以后加字段仍兼容，删改字段才递增。
const VERSION: i64 = 1;

/// 一条纸单事实。字段全部可缺省，App 按需显示。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Entry {
    /// 相对 `知微纸单` 的路径：`2026-12/美辰-雾灯-第12序-看板….pdf`。
    pub path: String,
    /// `board`（排序单）或 `delivery`（看板件配送单）。
    pub kind: String,
    pub supplier: String,
    pub suppliers: Vec<String>,
    pub part: String,
    /// 第几序；配送单没有。
    pub seq: Option<i64>,
    pub board: String,
    pub outbound: String,
    pub direction: String,
    /// 出单时间（Unix 秒，站点给的时间，不是文件 mtime）。
    pub created: i64,
    /// 一句话认单：`6 种零件 · 48 EA · 48 个地址 · 库位 1P06`。
    pub summary: String,
    /// 站点内容指纹。同一份文件重新渲染时看它有没有变。
    pub digest: String,
    /// 站点事件键，例如 `id:18437373`。排查「这份文件是哪次推送来的」用。
    pub event: String,
    /// 写入时的文件 mtime（毫秒）与大小。与磁盘对不上时 App 仍按文件名认，
    /// 但可以提示索引稍旧。
    pub mtime: i64,
    pub size: u64,
    /// 这条索引写入时刻（Unix 秒）。
    pub at: i64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    version: i64,
    updated_at: i64,
    papers: BTreeMap<String, Entry>,
}

/// 写索引的串行锁。纸单补发一次一份，清理与补发也可能同时碰索引；
/// 文件很小，串行读写比合并并发修改更不容易丢条目。
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 记一份纸单事实。`name` 是文件名（不含月份目录），重复写同一份会更新它。
///
/// 写失败只记日志：文件已经落盘，微信与打印都不该因为索引失败而失败。
pub(crate) async fn remember(root: &Path, name: &str, entry: Entry) -> Result<()> {
    let _guard = LOCK.lock().await;
    let path = root.join(INDEX_FILE);
    let mut index = read(&path).await.unwrap_or_else(|error| {
        crate::warn!(target: "Plugin/GLES", "纸单索引读取失败，先重建：{error}");
        Index::default()
    });
    index.version = VERSION;
    index.updated_at = now();
    index.papers.insert(name.to_string(), entry);
    // 写入时不逐个 stat：常驻的纸单可能有上百条，每写一份都扫一遍 FUSE 太浪费。
    // 只按出单时间丢掉两个月前的；文件是否真的还在，交给每 6 小时的 prune。
    let oldest = now() - 62 * 86_400;
    index.papers.retain(|_, entry| {
        let created = if entry.created > 0 { entry.created } else { entry.at };
        created >= oldest
    });
    let raw = serde_json::to_vec(&index)?;
    write_atomic_public(&path, &raw)
        .map_err(|error| anyhow!("纸单索引写不进去（{}）：{error}", path.display()))?;
    Ok(())
}

/// 清掉文件已经不存在的条目。App 扫不到文件就不会显示它，但索引也不该攒着。
pub(crate) async fn prune(root: &Path) -> Result<()> {
    let _guard = LOCK.lock().await;
    let path = root.join(INDEX_FILE);
    if !path.is_file() {
        return Ok(());
    }
    let mut index = read(&path).await?;
    let before = index.papers.len();
    retain_existing(&mut index, root, now() - 62 * 86_400).await;
    if index.papers.len() == before {
        return Ok(());
    }
    index.updated_at = now();
    let raw = serde_json::to_vec(&index)?;
    write_atomic_public(&path, &raw)
        .map_err(|error| anyhow!("纸单索引写不进去（{}）：{error}", path.display()))?;
    Ok(())
}

/// 只保留最近 `oldest` 秒内出单、且磁盘上真的还有这份 PDF 的条目。
async fn retain_existing(index: &mut Index, root: &Path, oldest: i64) {
    let mut drop = Vec::new();
    for (name, entry) in &index.papers {
        let created = if entry.created > 0 { entry.created } else { entry.at };
        if created < oldest {
            drop.push(name.clone());
            continue;
        }
        let rel = if entry.path.is_empty() {
            name.clone()
        } else {
            entry.path.clone()
        };
        if !tokio::fs::metadata(root.join(rel)).await.is_ok_and(|meta| meta.is_file()) {
            drop.push(name.clone());
        }
    }
    for name in drop {
        index.papers.remove(&name);
    }
}

async fn read(path: &Path) -> Result<Index> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|error| anyhow!("读不到：{error}"))?;
    ensure!(meta.len() <= 4 * 1024 * 1024, "索引太大");
    let raw = tokio::fs::read(path)
        .await
        .map_err(|error| anyhow!("读不到：{error}"))?;
    let index: Index = serde_json::from_slice(&raw)?;
    ensure!(
        index.version == VERSION,
        "索引版本 {} 不认识",
        index.version
    );
    Ok(index)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, created: i64) -> (String, Entry) {
        (
            name.to_string(),
            Entry {
                path: format!("2026-12/{name}"),
                kind: "board".into(),
                created,
                ..Default::default()
            },
        )
    }

    #[tokio::test]
    async fn round_trip_and_prune_missing_files() {
        let dir = std::env::temp_dir().join(format!("zhimei-index-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("2026-12")).unwrap();
        let (name, fact) = entry("美辰-雾灯-第1序-看板RLN1-出库单PDO1.pdf", now());
        std::fs::write(dir.join(&fact.path), b"%PDF-1.4\n").unwrap();
        remember(&dir, &name, fact.clone()).await.unwrap();

        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        let index: Index = serde_json::from_slice(&raw).unwrap();
        assert_eq!(index.version, VERSION);
        assert_eq!(index.papers[&name].part, "");

        // 文件被删掉后，下一次 prune 不再留着这条。
        std::fs::remove_file(dir.join(&fact.path)).unwrap();
        prune(&dir).await.unwrap();
        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        let index: Index = serde_json::from_slice(&raw).unwrap();
        assert!(index.papers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unknown_version_is_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("zhimei-index-v-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(dir.join("2026-12")).unwrap();
        std::fs::write(dir.join("2026-12/x.pdf"), b"%PDF-1.4\n").unwrap();
        std::fs::write(
            dir.join(INDEX_FILE),
            br#"{"version":9,"papers":{"x":{"path":"x"}}}"#,
        )
        .unwrap();
        let (name, fact) = entry("x.pdf", now());
        // 版本不认识时 remember 会重建索引，而不是把未来版本的内容合并进来。
        remember(&dir, &name, fact).await.unwrap();
        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        let index: Index = serde_json::from_slice(&raw).unwrap();
        assert_eq!(index.version, VERSION);
        assert!(index.papers.contains_key(&name));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
