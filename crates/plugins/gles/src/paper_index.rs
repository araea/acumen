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

use crate::util::write_atomic_public;

/// 文件名与 App 的约定。放在纸单根目录，和月份目录同级。
pub(crate) const INDEX_FILE: &str = ".zhimei-paper-index.json";

/// 当前索引版本。2 起多了 `packs`（打印包清单）；App 认 1 也认 2。
/// 以后加字段仍兼容，删改字段才递增。
const VERSION: i64 = 2;

/// 一条纸单事实。字段全部可缺省，App 按需显示。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Entry {
    /// 站点原单与速查共用的出库单 ID。
    pub id: String,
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

impl Entry {
    /// 除写入时刻外完全相同：轮询合并重算同一份事实时不重写索引，
    /// 避免 App 的索引缓存白白失效。
    fn same_fact(&self, other: &Self) -> bool {
        self.id == other.id
            && self.path == other.path
            && self.kind == other.kind
            && self.supplier == other.supplier
            && self.suppliers == other.suppliers
            && self.part == other.part
            && self.seq == other.seq
            && self.board == other.board
            && self.outbound == other.outbound
            && self.direction == other.direction
            && self.created == other.created
            && self.summary == other.summary
            && self.digest == other.digest
            && self.event == other.event
            && self.mtime == other.mtime
            && self.size == other.size
    }
}

/// 一份打印包的清单。App 用它知道包里有哪些纸单、各是哪一版；
/// 打印包本身只是 `打印包/<name>.pdf`，不在这里重复存字节。
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PackEntry {
    /// 相对 `知微纸单` 的路径：`打印包/知微打印包-….pdf`。
    pub path: String,
    /// 这一批最早一张单的出单时间（Unix 秒）。
    pub created: i64,
    pub pages: u32,
    /// 合并时每份纸单配置排了几份；旧索引没有这一项时按 1 算。
    pub copies: u32,
    /// 合并时是否开启「单页排序单自动两份」。
    pub single_page_two: bool,
    pub items: Vec<PackItemEntry>,
    /// 这条清单写入时刻（Unix 秒）。
    pub at: i64,
}

impl PackEntry {
    fn same_fact(&self, other: &Self) -> bool {
        self.path == other.path
            && self.created == other.created
            && self.pages == other.pages
            && self.copies == other.copies
            && self.single_page_two == other.single_page_two
            && self.items.len() == other.items.len()
            && self.items.iter().zip(&other.items).all(|(left, right)| {
                left.id == right.id
                    && left.name == right.name
                    && left.path == right.path
                    && left.kind == right.kind
                    && left.supplier == right.supplier
                    && left.suppliers == right.suppliers
                    && left.part == right.part
                    && left.seq == right.seq
                    && left.board == right.board
                    && left.outbound == right.outbound
                    && left.direction == right.direction
                    && left.summary == right.summary
                    && left.created == right.created
                    && left.event == right.event
                    && left.digest == right.digest
                    && left.mtime == right.mtime
                    && left.size == right.size
            })
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PackItemEntry {
    /// 出库单 id。旧索引没有这一项；有了它才能把包成员记回增量去重账本。
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub path: String,
    pub kind: String,
    pub supplier: String,
    pub suppliers: Vec<String>,
    pub part: String,
    pub seq: Option<i64>,
    pub board: String,
    pub outbound: String,
    pub direction: String,
    pub summary: String,
    pub created: i64,
    pub event: String,
    pub digest: String,
    pub mtime: i64,
    pub size: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Index {
    version: i64,
    updated_at: i64,
    /// 知微当前的纸单保留天数（0 = 不自动清理），供手机 App 直接提示清理策略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pdf_keep_days: Option<i64>,
    papers: BTreeMap<String, Entry>,
    packs: BTreeMap<String, PackEntry>,
}

/// 写索引的串行锁。纸单补发一次一份，清理与补发也可能同时碰索引；
/// 文件很小，串行读写比合并并发修改更不容易丢条目。
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 记一份纸单事实。`name` 是文件名（不含月份目录），重复写同一份会更新它。
///
/// 写失败只记日志：文件已经落盘，微信与打印都不该因为索引失败而失败。
pub(crate) async fn remember(root: &Path, name: &str, entry: Entry) -> Result<()> {
    remember_many(root, vec![(name.to_string(), entry)]).await
}

/// 一次写入多条纸单事实。合并一批纸单时把整批索引合并成一次原子写，
/// 不再为每一份纸单各读一遍、写一遍 JSON。
pub(crate) async fn remember_many(
    root: &Path,
    entries: impl IntoIterator<Item = (String, Entry)>,
) -> Result<()> {
    let _guard = LOCK.lock().await;
    let path = root.join(INDEX_FILE);
    let mut index = read(&path).await.unwrap_or_else(|error| {
        eprintln!("[gles] warn: 纸单索引读取失败，先重建：{error}");
        Index::default()
    });
    index.version = VERSION;
    index.updated_at = now();
    let mut changed = false;
    for (name, entry) in entries {
        if index
            .papers
            .get(&name)
            .is_some_and(|old| old.same_fact(&entry))
        {
            continue;
        }
        index.papers.insert(name, entry);
        changed = true;
    }
    if !changed {
        return Ok(());
    }
    // 写入时不逐个 stat：常驻的纸单可能有上百条，每写一份都扫一遍 FUSE 太浪费。
    // 只按出单时间丢掉两个月前的；文件是否真的还在，交给每 6 小时的 prune。
    let oldest = now() - 62 * 86_400;
    index.papers.retain(|_, entry| {
        let created = if entry.created > 0 {
            entry.created
        } else {
            entry.at
        };
        created >= oldest
    });
    let raw = serde_json::to_vec(&index)?;
    write_atomic_public(&path, &raw)
        .map_err(|error| anyhow!("纸单索引写不进去（{}）：{error}", path.display()))?;
    Ok(())
}

/// 读当前纸单索引（只读快照）。索引缺失返回空表，损坏返回错误由调用方降级。
pub(crate) async fn entries(root: &Path) -> Result<BTreeMap<String, Entry>> {
    let path = root.join(INDEX_FILE);
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    Ok(read(&path).await?.papers)
}

/// 把当前的纸单保留天数写进索引，App 的清理设置页据此显示真实策略。
/// 索引损坏或版本不认识时不覆盖原文件，避免把未来版本的内容改坏。
pub(crate) async fn remember_keep_days(root: &Path, days: i64) -> Result<()> {
    let _guard = LOCK.lock().await;
    let path = root.join(INDEX_FILE);
    let mut index = if path.is_file() {
        read(&path).await?
    } else {
        Index::default()
    };
    if index.version == VERSION && index.pdf_keep_days == Some(days) {
        return Ok(());
    }
    index.version = VERSION;
    index.pdf_keep_days = Some(days);
    index.updated_at = now();
    let raw = serde_json::to_vec(&index)?;
    write_atomic_public(&path, &raw)
        .map_err(|error| anyhow!("纸单索引写不进去（{}）：{error}", path.display()))?;
    Ok(())
}

/// 记一份打印包清单。重复写同一个包名会更新它；包文件已经落盘才会走到这里。
pub(crate) async fn remember_pack(root: &Path, name: &str, entry: PackEntry) -> Result<()> {
    let _guard = LOCK.lock().await;
    let path = root.join(INDEX_FILE);
    let mut index = read(&path).await.unwrap_or_else(|error| {
        eprintln!("[gles] warn: 纸单索引读取失败，先重建：{error}");
        Index::default()
    });
    let unchanged = index
        .packs
        .get(name)
        .is_some_and(|old| old.same_fact(&entry));
    if unchanged {
        return Ok(());
    }
    index.version = VERSION;
    index.updated_at = now();
    index.packs.insert(name.to_string(), entry);
    let oldest = now() - 62 * 86_400;
    index.packs.retain(|_, pack| {
        let created = if pack.created > 0 {
            pack.created
        } else {
            pack.at
        };
        created >= oldest
    });
    let raw = serde_json::to_vec(&index)?;
    write_atomic_public(&path, &raw)
        .map_err(|error| anyhow!("纸单索引写不进去（{}）：{error}", path.display()))?;
    Ok(())
}

/// 读所有打印包清单。索引缺失时返回空表；索引损坏时返回错误，清理逻辑
/// 据此整轮跳过打印包，避免把「读不出来」当成「没有清单」而误删。
pub(crate) async fn packs(root: &Path) -> Result<BTreeMap<String, PackEntry>> {
    let path = root.join(INDEX_FILE);
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    Ok(read(&path).await?.packs)
}

/// 删除一个打印包清单。包文件被清理后调用；索引本身坏掉时只记日志由下次重建。
pub(crate) async fn forget_pack(root: &Path, name: &str) -> Result<()> {
    let _guard = LOCK.lock().await;
    let path = root.join(INDEX_FILE);
    if !path.is_file() {
        return Ok(());
    }
    let mut index = read(&path).await?;
    if index.packs.remove(name).is_none() {
        return Ok(());
    }
    index.updated_at = now();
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
    let before = index.papers.len() + index.packs.len();
    retain_existing(&mut index, root, now() - 62 * 86_400).await;
    if index.papers.len() + index.packs.len() == before {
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
        let created = if entry.created > 0 {
            entry.created
        } else {
            entry.at
        };
        if created < oldest {
            drop.push(name.clone());
            continue;
        }
        let rel = if entry.path.is_empty() {
            name.clone()
        } else {
            entry.path.clone()
        };
        if !tokio::fs::metadata(root.join(rel))
            .await
            .is_ok_and(|meta| meta.is_file())
        {
            drop.push(name.clone());
        }
    }
    for name in drop {
        index.papers.remove(&name);
    }
    let mut drop = Vec::new();
    for (name, pack) in &index.packs {
        let created = if pack.created > 0 {
            pack.created
        } else {
            pack.at
        };
        if created < oldest {
            drop.push(name.clone());
            continue;
        }
        let rel = if pack.path.is_empty() {
            format!("打印包/{name}")
        } else {
            pack.path.clone()
        };
        if !tokio::fs::metadata(root.join(rel))
            .await
            .is_ok_and(|meta| meta.is_file())
        {
            drop.push(name.clone());
        }
    }
    for name in drop {
        index.packs.remove(&name);
    }
}

async fn read(path: &Path) -> Result<Index> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|error| anyhow!("读不到：{error}"))?;
    ensure!(meta.len() <= 16 * 1024 * 1024, "索引太大");
    let raw = tokio::fs::read(path)
        .await
        .map_err(|error| anyhow!("读不到：{error}"))?;
    let mut index: Index = serde_json::from_slice(&raw)?;
    ensure!(
        index.version == 1 || index.version == VERSION,
        "索引版本 {} 不认识",
        index.version
    );
    // 1 的结构是 2 的子集：老索引直接读成新结构，下一次写入自然升级。
    index.version = VERSION;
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
        // 同一份事实再记一次不重写索引（App 的索引缓存不会白白失效）。
        remember(&dir, &name, fact.clone()).await.unwrap();
        assert_eq!(std::fs::read(dir.join(INDEX_FILE)).unwrap(), raw);

        // 文件被删掉后，下一次 prune 不再留着这条。
        std::fs::remove_file(dir.join(&fact.path)).unwrap();
        prune(&dir).await.unwrap();
        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        let index: Index = serde_json::from_slice(&raw).unwrap();
        assert!(index.papers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pack_manifest_round_trips_and_prunes_with_the_file() {
        let dir = std::env::temp_dir().join(format!("zhimei-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("打印包")).unwrap();
        let name = "知微打印包-20261210-1310-2份-deadbeef.pdf";
        std::fs::write(dir.join("打印包").join(name), b"%PDF-1.4\n%%EOF\n").unwrap();
        let entry = PackEntry {
            path: format!("打印包/{name}"),
            created: now(),
            pages: 3,
            copies: 2,
            single_page_two: true,
            items: vec![PackItemEntry {
                id: "1".into(),
                name: "美辰-雾灯-第1序-看板RLN1-出库单PDO1.pdf".into(),
                path: "2026-12/美辰-雾灯-第1序-看板RLN1-出库单PDO1.pdf".into(),
                mtime: 123,
                size: 456,
                ..Default::default()
            }],
            at: now(),
        };
        remember_pack(&dir, name, entry.clone()).await.unwrap();
        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        remember_pack(&dir, name, entry).await.unwrap();
        assert_eq!(std::fs::read(dir.join(INDEX_FILE)).unwrap(), raw);
        let read_back = packs(&dir).await.unwrap();
        assert_eq!(read_back[name].pages, 3);
        assert_eq!(read_back[name].copies, 2);
        assert!(read_back[name].single_page_two);
        assert_eq!(read_back[name].items[0].mtime, 123);
        // 文件被删掉后，prune 不再留着这条清单。
        std::fs::remove_file(dir.join("打印包").join(name)).unwrap();
        prune(&dir).await.unwrap();
        assert!(packs(&dir).await.unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn keep_days_round_trips_without_touching_entries() {
        let dir = std::env::temp_dir().join(format!("zhimei-keep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (name, fact) = entry("美辰-雾灯-第1序-看板RLN1-出库单PDO1.pdf", now());
        remember(&dir, &name, fact).await.unwrap();
        remember_keep_days(&dir, 7).await.unwrap();
        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        let index: Index = serde_json::from_slice(&raw).unwrap();
        assert_eq!(index.pdf_keep_days, Some(7));
        assert!(index.papers.contains_key(&name));
        remember_keep_days(&dir, 0).await.unwrap();
        let raw = std::fs::read(dir.join(INDEX_FILE)).unwrap();
        let index: Index = serde_json::from_slice(&raw).unwrap();
        assert_eq!(index.pdf_keep_days, Some(0));
        assert!(index.papers.contains_key(&name));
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
