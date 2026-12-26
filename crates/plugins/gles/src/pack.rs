//! 待出库增量打印包：防抖归拢、合并、推送、补单与旧包回收。
use crate::config::{Config, Subscription};
use crate::paper::*;
use crate::state::*;
use crate::util::*;
use acumen_sdk::PluginContext;
use anyhow::{Result, anyhow, ensure};
use std::path::Path;

pub struct BuiltPack {
    pub name: String,
    pub pages: u32,
    pub created: i64,
    pub items: Vec<PackItem>,
    pub size: u64,
    pub fresh: bool,
    pub skipped: usize,
    pub single_page_two: bool,
    /// 因单页排序单自动两份而额外补份的排序单数量。
    pub auto_two: usize,
}

pub fn pack_name(created: i64, items: &[PackItem], copies: u32, effective: &[u32]) -> String {
    let stamp = chrono::DateTime::from_timestamp(created, 0)
        .unwrap_or_else(|| chrono::DateTime::from_timestamp(0, 0).expect("epoch"))
        .with_timezone(&beijing())
        .format("%Y%m%d-%H%M")
        .to_string();
    let mut key = String::new();
    let mut auto_two = false;
    for (index, item) in items.iter().enumerate() {
        let actual = effective.get(index).copied().unwrap_or_else(|| item_copies(item, copies));
        if !is_delivery_item(item) && actual > item_copies(item, copies) {
            auto_two = true;
        }
        key.push_str(&item.name);
        key.push('|');
        key.push_str(&item.digest);
        key.push('|');
        key.push_str(&item.id);
        key.push('|');
        key.push_str(if is_delivery_item(item) {
            "delivery"
        } else {
            "board"
        });
        key.push('|');
        key.push_str(&actual.to_string());
        key.push('\n');
    }
    let hash = md5_hex(key.as_bytes());
    let tag = if copies > 1 && items.iter().any(|item| !is_delivery_item(item)) {
        format!("×{copies}")
    } else if auto_two {
        "单页×2".to_string()
    } else {
        String::new()
    };
    format!(
        "知微打印包-{stamp}-{}份{tag}-{}.pdf",
        items.len(),
        &hash[..8.min(hash.len())]
    )
}

pub async fn existing_pack_pages(root: &Path, name: &str) -> Option<u32> {
    let file = root.join("打印包").join(name);
    if !pdf_is_complete(&file).await {
        return None;
    }
    crate::paper_index::packs(root)
        .await
        .ok()
        .and_then(|packs| packs.get(name).map(|pack| pack.pages))
        .filter(|pages| *pages > 0)
}

pub async fn retire_superseded(root: &Path, state: Option<&PrintState>, keep: &str) -> usize {
    let manifests = match crate::paper_index::packs(root).await {
        Ok(manifests) => manifests,
        Err(error) => {
            eprintln!("[gles] warn: 旧打印包核对失败，本轮不清理：{error}");
            return 0;
        }
    };
    let Some(new_pack) = manifests.get(keep) else {
        return 0;
    };
    let mut retired = 0usize;
    for (old, pack) in &manifests {
        if old == keep
            || pack.items.is_empty()
            || pack.copies != new_pack.copies
            || pack.single_page_two != new_pack.single_page_two
        {
            continue;
        }
        let covered = pack.items.iter().all(|old_item| {
            old_item.mtime > 0
                && old_item.size > 0
                && new_pack.items.iter().any(|new_item| {
                    new_item.name == old_item.name
                        && new_item.mtime == old_item.mtime
                        && new_item.size == old_item.size
                })
        });
        if !covered {
            continue;
        }
        if let Some(mark) = state.and_then(|state| state.packs.get(old))
            && (mark.printed_at > 0 || mark.pinned_until > now_ms())
        {
            continue;
        }
        let path = root.join("打印包").join(old);
        let mut removed = false;
        if path.is_file() {
            match tokio::fs::remove_file(&path).await {
                Ok(()) => removed = true,
                Err(error) => eprintln!("[gles] warn: 被覆盖的旧打印包 {old} 删除失败：{error}"),
            }
        }
        if let Err(error) = crate::paper_index::forget_pack(root, old).await {
            eprintln!("[gles] warn: 旧打印包索引 {old} 删除失败：{error}");
        }
        if removed {
            retired += 1;
            eprintln!("[gles] info: 旧打印包已被更完整的新包替换：{old}");
        }
    }
    retired
}

pub async fn ensure_pack_file(
    root: &Path,
    items: &[PackItem],
    blobs: Vec<Vec<u8>>,
    copies: u32,
    single_page_two: bool,
    t: i64,
    print_state: Option<&PrintState>,
) -> Result<BuiltPack> {
    ensure!(items.len() >= 2, "至少需要两份纸单才值得合并");
    ensure!(blobs.len() == items.len(), "纸单数据与打印包清单不一致");
    let created = items
        .iter()
        .map(|item| item.created)
        .filter(|created| *created > 0)
        .min()
        .unwrap_or(t);
    // 先算每份实际份数：只有排序单且规则开启时才需要读页数。解析失败的
    // PDF 会在合并阶段给出更具体的错误；这里把错误带上纸单名直接返回。
    let mut effective = Vec::with_capacity(items.len());
    let mut auto_two = 0usize;
    for (item, bytes) in items.iter().zip(&blobs) {
        let base = item_copies(item, copies);
        if !is_delivery_item(item) && single_page_two && base < 2 {
            let pages = crate::merge_pdf::page_count(bytes)
                .map_err(|error| anyhow!("读取 {} 页数失败：{error}", item.name))?;
            let actual = crate::merge_pdf::effective_copies(pages, base, true);
            if actual > base {
                auto_two += 1;
            }
            effective.push(actual);
        } else {
            effective.push(base);
        }
    }
    let name = pack_name(created, items, copies, &effective);
    let file = root.join("打印包").join(&name);
    let mut pages = existing_pack_pages(root, &name).await;
    let fresh = pages.is_none();
    if let Some(pages) = pages {
        eprintln!("[gles] debug: 复用现成打印包：{name}（{pages} 页）");
    } else {
        let inputs: Vec<crate::merge_pdf::PackInput> = items
            .iter()
            .zip(blobs)
            .zip(effective)
            .map(|((item, bytes), actual)| {
                let door = crate::watermark::door_label(&item.part, is_delivery_item(item))
                    .map(str::to_string);
                // 份数已经按单页规则算好，交给合并器原样执行即可。
                crate::merge_pdf::PackInput {
                    bytes,
                    copies: actual,
                    door,
                    single_page_two: false,
                }
            })
            .collect();
        let merged = tokio::task::spawn_blocking(move || crate::merge_pdf::merge_pack(inputs))
            .await
            .map_err(|error| anyhow!("打印包合并被中断：{error}"))??;
        pages = Some(merged.pages as u32);
        write_pack_file(file.clone(), merged.bytes).await?;
    }
    let pages = pages.unwrap_or(0);
    let metadata = tokio::fs::metadata(&file)
        .await
        .map_err(|error| anyhow!("打印包落盘后读不到：{error}"))?;
    let entry = crate::paper_index::PackEntry {
        path: format!("打印包/{name}"),
        created,
        pages,
        copies,
        single_page_two,
        items: items
            .iter()
            .map(|item| crate::paper_index::PackItemEntry {
                id: item.id.clone(),
                name: item.name.clone(),
                path: item.path.clone(),
                kind: item.kind.clone(),
                supplier: item.supplier.clone(),
                suppliers: item.suppliers.clone(),
                part: item.part.clone(),
                seq: item.seq,
                board: item.board.clone(),
                outbound: item.outbound.clone(),
                direction: item.direction.clone(),
                summary: item.summary.clone(),
                created: item.created,
                event: item.event.clone(),
                digest: item.digest.clone(),
                mtime: item.mtime,
                size: item.size,
            })
            .collect(),
        at: now(),
    };
    crate::paper_index::remember_pack(root, &name, entry).await?;
    retire_superseded(root, print_state, &name).await;
    Ok(BuiltPack {
        name,
        pages,
        created,
        items: items.to_vec(),
        size: metadata.len(),
        fresh,
        skipped: 0,
        single_page_two,
        auto_two,
    })
}

async fn write_pack_file(path: std::path::PathBuf, bytes: Vec<u8>) -> Result<()> {
    ensure!(bytes.starts_with(b"%PDF-"), "打印包不是 PDF");
    ensure!(
        bytes.len() >= 1024 && bytes.windows(5).any(|window| window == b"%%EOF"),
        "打印包不完整"
    );
    let parent = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    tokio::task::spawn_blocking(move || write_atomic_public(&path, &bytes))
        .await
        .map_err(|error| anyhow!("打印包写盘被中断：{error}"))?
        .map_err(|error| anyhow!("打印包写盘失败（{parent}）：{error}"))?;
    Ok(())
}

pub async fn build_pack(
    _ctx: &PluginContext,
    c: &Config,
    root: &Path,
    items: &[PackItem],
    blobs: Vec<Vec<u8>>,
    t: i64,
    print_state: Option<&PrintState>,
) -> Result<BuiltPack> {
    ensure_pack_file(
        root,
        items,
        blobs,
        c.copies(),
        c.print_single_page_two,
        t,
        print_state,
    )
    .await
}

pub enum PackOutcome {
    Cleared,
    Built(BuiltPack),
}

pub async fn sync_pending_pack(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
    mode: SelectMode,
    apply_shift: bool,
    t: i64,
) -> Result<PackOutcome> {
    let states = plan_pending_states(ctx, c, route, apply_shift, t).await?;
    let items = filter_planned(states, mode);
    let root = paper_root();
    if items.len() < 2 {
        return Ok(PackOutcome::Cleared);
    }
    let (blobs, loaded, failed) = load_pack_sources_split(ctx, c, &root, &items, true).await?;
    if loaded.len() < 2
        && let Some((name, error)) = failed.first()
    {
        return Err(anyhow!("可合纸单不足两份，{name} 暂不可用（{error}）"));
    }
    let print_state = read_print_state().await;
    let mut pack = build_pack(ctx, c, &root, &loaded, blobs, t, print_state.as_ref()).await?;
    pack.skipped = failed.len();
    if pack.skipped > 0 {
        eprintln!(
            "[gles] info: {} 打印包先生成 {} 份，另有 {} 张配送单暂不可用，稍后自动补齐",
            route.label(),
            pack.items.len(),
            pack.skipped
        );
    }
    Ok(PackOutcome::Built(pack))
}

pub fn mark_items_packed(state: &mut Delivery, items: &[PackItem], at: i64) -> bool {
    let before = state.packed_items.len();
    state
        .packed_items
        .retain(|_, mark| mark.at >= at - PDF_KEEP);
    let mut changed = state.packed_items.len() != before;
    for item in items {
        let id = item.id.trim();
        if id.is_empty() {
            continue;
        }
        let mark = PackedMark {
            at,
            name: item.name.clone(),
            digest: item.digest.clone(),
            mtime: item.mtime,
            size: item.size,
        };
        if state.packed_items.get(id) != Some(&mark) {
            state.packed_items.insert(id.to_string(), mark);
            changed = true;
        }
    }
    changed
}

pub fn schedule_pack_retry(pack: &mut PendingPack, t: i64, delay: i64) -> bool {
    let due = t.saturating_add(delay.max(0));
    if pack.dirty && pack.due > 0 && pack.due <= due {
        let changed = pack.next != 0 || pack.tries != 0;
        pack.next = 0;
        pack.tries = 0;
        return changed;
    }
    let changed = !pack.dirty || pack.due != due || pack.next != 0 || pack.tries != 0;
    pack.dirty = true;
    pack.due = due;
    pack.next = 0;
    pack.tries = 0;
    pack.wave = pack.wave.wrapping_add(1);
    changed
}

fn pack_op_id(target: &str, name: &str) -> String {
    format!(
        "gles:pack:{}",
        md5_hex(format!("{target}|{name}").as_bytes())
    )
}

async fn send_pack_to_route(
    ctx: &PluginContext,
    route: &Subscription,
    pack: &BuiltPack,
) -> Result<()> {
    let file = pack_dir().join(&pack.name);
    let bytes = tokio::fs::read(&file)
        .await
        .map_err(|error| anyhow!("打印包读不回来：{error}"))?;
    let sender = crate::wechat::Route::resolve(ctx, &route.target)
        .await
        .map_err(|e| anyhow!("{e}"))?;
    match sender
        .send_file(&bytes, &pack.name, &pack_op_id(&route.target, &pack.name))
        .await
    {
        crate::wechat::Sent::Accepted => Ok(()),
        crate::wechat::Sent::Uncertain => Err(anyhow!("回执不明确，稍后按同一幂等键核对")),
        crate::wechat::Sent::Retry => Err(anyhow!("打印包未被接受")),
    }
}

pub async fn drain_pending_pack(
    ctx: &PluginContext,
    c: &Config,
    route: &Subscription,
) -> Result<usize> {
    if !(c.print_pack && route.print_pack) {
        return Ok(0);
    }
    let data_dir = ctx.data_dir();
    let key = route.key();
    let pending = peek(&key, |s| s.pending_pack.clone()).await?;
    if !pending.due_now(now()) {
        return Ok(0);
    }
    let t = now();
    let pending = peek(&key, |s| s.pending_pack.clone()).await?;
    if !pending.due_now(t) {
        return Ok(0);
    }
    match sync_pending_pack(ctx, c, route, SelectMode::Unpacked, true, t).await {
        Ok(PackOutcome::Cleared) => {
            update_if(&data_dir, &key, |s| {
                let changed = s.pending_pack.settle_wave(pending.wave);
                ((), changed)
            })
            .await?;
            Ok(1)
        }
        Ok(PackOutcome::Built(pack)) => {
            let name = pack.name.clone();
            if peek(&key, |s| s.pending_pack.wave).await? != pending.wave {
                let path = pack_dir().join(&name);
                if let Err(error) = tokio::fs::remove_file(&path).await {
                    eprintln!("[gles] warn: 收掉未发送的中间打印包 {name} 失败：{error}");
                }
                if let Err(error) = crate::paper_index::forget_pack(&paper_root(), &name).await {
                    eprintln!("[gles] warn: 收掉未发送的中间打印包索引 {name} 失败：{error}");
                }
                return Ok(1);
            }
            let push = c.print_pack_push;
            if !push {
                update_if(&data_dir, &key, |s| {
                    let wave_matches = s.pending_pack.wave == pending.wave;
                    let mut changed = {
                        let p = &mut s.pending_pack;
                        let changed = p.name != name
                            || p.sent != name
                            || p.due != 0
                            || p.next != 0
                            || p.tries != 0;
                        p.name = name.clone();
                        p.sent = name.clone();
                        p.next = 0;
                        p.tries = 0;
                        if wave_matches {
                            p.dirty = false;
                            p.due = 0;
                        }
                        changed
                    };
                    changed |= mark_items_packed(s, &pack.items, t);
                    if pack.skipped > 0 {
                        changed |= schedule_pack_retry(&mut s.pending_pack, t, 60);
                    }
                    ((), changed)
                })
                .await?;
            } else {
                update_if(&data_dir, &key, |s| {
                    let p = &mut s.pending_pack;
                    let wave_matches = p.wave == pending.wave;
                    let changed = p.name != name || p.due != 0 || p.next != 0 || p.tries != 0;
                    p.name = name.clone();
                    p.next = 0;
                    p.tries = 0;
                    if wave_matches {
                        p.dirty = false;
                        p.due = 0;
                    }
                    ((), changed)
                })
                .await?;
                if pending.sent != name {
                    match send_pack_to_route(ctx, route, &pack).await {
                        Ok(()) => {
                            update_if(&data_dir, &key, |s| {
                                let mut changed = mark_items_packed(s, &pack.items, t);
                                let p = &mut s.pending_pack;
                                changed |= p.name != name || p.sent != name;
                                p.name = name.clone();
                                p.sent = name.clone();
                                p.next = 0;
                                p.tries = 0;
                                if pack.skipped > 0 {
                                    changed |= schedule_pack_retry(p, t, 60);
                                }
                                ((), changed)
                            })
                            .await?;
                        }
                        Err(error) => {
                            let tries = pending.tries.saturating_add(1);
                            let delay =
                                PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
                            eprintln!(
                                "[gles] warn: {} 打印包未发出（{error}），{delay} 秒后再试",
                                route.label()
                            );
                            update_if(&data_dir, &key, |s| {
                                let p = &mut s.pending_pack;
                                if p.wave != pending.wave {
                                    return ((), false);
                                }
                                let changed = p.name != name || p.next != 0 || p.tries != tries;
                                p.name = name.clone();
                                p.tries = tries;
                                p.next = t + delay;
                                if !p.dirty {
                                    p.due = 0;
                                }
                                ((), changed)
                            })
                            .await?;
                            return Ok(1);
                        }
                    }
                } else {
                    update_if(&data_dir, &key, |s| {
                        let mut changed = mark_items_packed(s, &pack.items, t);
                        let p = &mut s.pending_pack;
                        changed |= p.sent != name || p.next != 0 || p.tries != 0;
                        p.sent = name.clone();
                        p.next = 0;
                        p.tries = 0;
                        if pack.skipped > 0 {
                            changed |= schedule_pack_retry(p, t, 60);
                        }
                        ((), changed)
                    })
                    .await?;
                }
            }
            eprintln!(
                "[gles] info: {} 打印包已就绪：{}（{} 份 · {} · {} 页 · {} KB · {}）",
                route.label(),
                pack.name,
                pack.items.len(),
                copies_text(
                    c.copies(),
                    pack.single_page_two,
                    pack.auto_two,
                    &pack.items
                ),
                pack.pages,
                pack.size / 1024,
                if pack.fresh { "新合并" } else { "复用" }
            );
            let _ = pack.created;
            Ok(1)
        }
        Err(error) => {
            let tries = pending.tries.saturating_add(1);
            let delay = PDF_BACKOFF[(tries as usize - 1).min(PDF_BACKOFF.len() - 1)];
            eprintln!(
                "[gles] warn: {} 打印包同步失败（第 {tries} 次）：{error}，{delay} 秒后再试",
                route.label()
            );
            update_if(&data_dir, &key, |s| {
                let p = &mut s.pending_pack;
                if p.wave != pending.wave {
                    return ((), false);
                }
                let changed = p.tries != tries
                    || p.next != t + delay
                    || !p.dirty
                    || (p.due != 0 && p.due <= t);
                p.dirty = true;
                if p.due <= t {
                    p.due = 0;
                }
                p.tries = tries;
                p.next = t + delay;
                ((), changed)
            })
            .await?;
            Ok(1)
        }
    }
}

pub async fn latest_pack_for_route(
    route: &Subscription,
    preferred: &str,
) -> Option<(String, crate::paper_index::PackEntry)> {
    let packs = crate::paper_index::packs(&paper_root()).await.ok()?;
    if !preferred.is_empty()
        && let Some(pack) = packs.get(preferred)
        && pack_dir().join(preferred).is_file()
    {
        return Some((preferred.to_string(), pack.clone()));
    }
    let mut best: Option<(i64, i64, String)> = None;
    for (name, pack) in &packs {
        if !pack.items.iter().any(|item| {
            let meta = crate::config::Meta {
                supplier: item.supplier.clone(),
                suppliers: item.suppliers.clone(),
                part: item.part.clone(),
                seq: item.seq,
                board: item.board.clone(),
                outbound: item.outbound.clone(),
                direction: item.direction.clone(),
                ..Default::default()
            };
            route.matches(&item.kind, &meta)
        }) {
            continue;
        }
        if !pack_dir().join(name).is_file() {
            continue;
        }
        let key = (pack.at, pack.created, name.clone());
        if best.as_ref().is_none_or(|old| key > *old) {
            best = Some(key);
        }
    }
    best.and_then(|(_, _, name)| packs.get(&name).cloned().map(|pack| (name, pack)))
}

pub async fn has_due_work(c: &Config, routes: &[Subscription]) -> bool {
    for route in routes {
        if !route.shift.active(now()) {
            continue;
        }
        let key = route.key();
        let due = peek(&key, |s| {
            let t = now();
            s.pdfs.values().any(|p| p.next <= t)
                || (c.print_pack && route.print_pack && s.pending_pack.due_now(t))
        })
        .await
        .unwrap_or(false);
        if due {
            return true;
        }
    }
    false
}

pub async fn drain_all(ctx: &PluginContext, c: &Config, routes: &[Subscription]) -> Result<usize> {
    let mut done = 0;
    for route in routes {
        if !route.shift.active(now()) {
            continue;
        }
        if ctx.is_cancelled() {
            break;
        }
        match drain_pdfs(ctx, c, route).await {
            Ok(n) => done += n,
            Err(error) => eprintln!("[gles] warn: {} 纸单补发中断：{error}", route.label()),
        }
        if ctx.is_cancelled() {
            break;
        }
        if c.print_pack && route.print_pack {
            match drain_pending_pack(ctx, c, route).await {
                Ok(n) => done += n,
                Err(error) => eprintln!("[gles] warn: {} 打印包处理中断：{error}", route.label()),
            }
        }
    }
    Ok(done)
}
