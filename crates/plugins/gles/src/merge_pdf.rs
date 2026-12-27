//! 把一批纸单按顺序拼成一份可打印的 PDF。
//!
//! 这里只做「页面搬运」：沿每份 PDF 的页面树取页，把页面的
//! `MediaBox / CropBox / Rotate / Resources / Contents / Group / UserUnit`
//! 以及它们引用到的对象递归复制进新文档；不栅格化、不重画，条码与文字仍是矢量。
//! 源文档的表单、书签、注释与结构树不参与打印，也不复制。
//!
//! 合并失败（加密、损坏、未知结构）时调用方会跳过这一个打印包并保留原版纸单，
//! 绝不悄悄丢页。页数与输出大小都有上限，防止坏文件把手机内存吃光。
#![allow(clippy::too_many_arguments)]

use anyhow::{Result, anyhow, ensure};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};

/// 一个打印包最多搬多少页；批量打印包可到 2000 页，封顶只防坏文件。
const MAX_PAGES: usize = 2000;
/// 打印份数上限：再多就是批量印刷，不是「人手一份」。
pub(crate) const MAX_COPIES: u32 = 5;
/// 单份源文件上限。
const MAX_INPUT_BYTES: u64 = 96 * 1024 * 1024;
/// 输出上限。
const MAX_OUTPUT_BYTES: usize = 384 * 1024 * 1024;
/// 单份源文档最多有多少个间接对象，防止异常文档把复制过程拖死。
const MAX_OBJECTS: usize = 200_000;

#[derive(Debug)]
pub(crate) struct Merged {
    pub bytes: Vec<u8>,
    pub pages: usize,
    /// 因「单页排序单两份」而额外补到 2 份的纸单数量。
    pub auto_two: usize,
}

/// 一份待合并纸单：原始字节、份数、门号水印与是否适用单页自动两份。
pub(crate) struct PackInput {
    pub bytes: Vec<u8>,
    pub copies: u32,
    pub door: Option<String>,
    pub single_page_two: bool,
}

impl PackInput {
    #[cfg(test)]
    pub(crate) fn new(bytes: Vec<u8>, copies: u32) -> Self {
        Self {
            bytes,
            copies,
            door: None,
            single_page_two: false,
        }
    }
}

/// 单页排序单自动两份：只有 PDF 恰好 1 页时才把份数补到至少 2；多页保持原份数。
pub(crate) fn effective_copies(pages: usize, requested: u32, single_page_two: bool) -> u32 {
    if single_page_two && pages == 1 {
        requested.max(2)
    } else {
        requested
    }
}

/// 只读取页数，供打印包与单份打印判断是否需要自动补份；不修改原文件。
pub(crate) fn page_count(bytes: &[u8]) -> Result<usize> {
    ensure!(bytes.starts_with(b"%PDF-"), "不是 PDF 文件");
    ensure!(
        bytes.len() as u64 <= MAX_INPUT_BYTES,
        "单份 PDF 太大，无法读取页数"
    );
    let doc = Document::load_mem(bytes).map_err(|error| anyhow!("PDF 解析失败：{error}"))?;
    ensure!(!doc.is_encrypted(), "PDF 已加密，无法读取页数");
    ensure!(doc.objects.len() <= MAX_OBJECTS, "PDF 对象过多");
    let count = doc.get_pages().len();
    ensure!(count > 0, "PDF 没有页面");
    Ok(count)
}

/// 按输入顺序拼成一份 PDF，所有纸单使用同一个打印份数。
///
/// `copies` 是打印份数：每份纸单的页连续排 `copies` 遍。填 2 时输出是
/// 左后、左后、右后、右后，现场按部位分好直接订，不必自己再拆。
#[cfg(test)]
pub(crate) fn merge(inputs: Vec<Vec<u8>>, copies: u32) -> Result<Merged> {
    ensure!(
        (1..=MAX_COPIES).contains(&copies),
        "打印份数须在 1 到 {MAX_COPIES} 之间"
    );
    merge_with_copies(inputs.into_iter().map(|bytes| (bytes, copies)).collect())
}

/// 按输入顺序拼成一份 PDF，每份纸单可以有自己的打印份数。
///
/// 打印包用它区分排序单与看板件配送单：排序单按配置重复，配送单永远只排 1 份。
/// 逐个读入、逐个释放，避免整批源文件与复制后的对象同时占两份内存。
#[cfg(test)]
pub(crate) fn merge_with_copies(inputs: Vec<(Vec<u8>, u32)>) -> Result<Merged> {
    merge_pack(
        inputs
            .into_iter()
            .map(|(bytes, copies)| PackInput::new(bytes, copies))
            .collect(),
    )
}

/// 单份 PDF 输出门号水印副本：原文件与缓存不变，页数不变。
pub(crate) fn watermark_pdf(bytes: &[u8], door: &str) -> Result<Vec<u8>> {
    merge_pack(vec![PackInput {
        bytes: bytes.to_vec(),
        copies: 1,
        door: Some(door.to_string()),
        single_page_two: false,
    }])
    .map(|merged| merged.bytes)
}

/// 单份纸单直发/附件的打印稿：按需叠加门号水印，并在开关开启时把单页排序单补到 2 份。
pub(crate) fn prepare_single_pdf(
    bytes: &[u8],
    copies: u32,
    door: Option<&str>,
    single_page_two: bool,
) -> Result<Merged> {
    merge_pack(vec![PackInput {
        bytes: bytes.to_vec(),
        copies,
        door: door.map(str::to_string),
        single_page_two,
    }])
}

/// 按输入顺序合并；每份可带自己的门号水印（只叠加在「零件汇总」页）。
pub(crate) fn merge_pack(inputs: Vec<PackInput>) -> Result<Merged> {
    ensure!(!inputs.is_empty(), "没有要合并的纸单");
    let input_count = inputs.len();
    let mut target = Document::with_version("1.7");
    let pages_id = target.new_object_id();
    let catalog_id = target.new_object_id();
    target.objects.insert(pages_id, Object::Null);
    target.objects.insert(catalog_id, Object::Null);
    let mut kids: Vec<Object> = Vec::new();
    let mut total_pages = 0usize;
    let mut max_copies = 0usize;
    let mut auto_two = 0usize;

    for (index, input) in inputs.into_iter().enumerate() {
        let PackInput {
            bytes,
            copies,
            door,
            single_page_two,
        } = input;
        ensure!(
            (1..=MAX_COPIES).contains(&copies),
            "第 {} 份打印份数须在 1 到 {MAX_COPIES} 之间",
            index + 1
        );
        ensure!(
            bytes.starts_with(b"%PDF-"),
            "第 {} 份不是 PDF（共 {input_count} 份）",
            index + 1
        );
        ensure!(
            bytes.len() as u64 <= MAX_INPUT_BYTES,
            "第 {} 份 PDF 太大",
            index + 1
        );
        let doc = Document::load_mem(&bytes)
            .map_err(|error| anyhow!("第 {} 份 PDF 解析失败：{error}", index + 1))?;
        ensure!(!doc.is_encrypted(), "第 {} 份 PDF 已加密", index + 1);
        ensure!(
            doc.objects.len() <= MAX_OBJECTS,
            "第 {} 份 PDF 对象过多",
            index + 1
        );
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        ensure!(!pages.is_empty(), "第 {} 份 PDF 没有页面", index + 1);
        let effective = effective_copies(pages.len(), copies, single_page_two);
        if effective > copies {
            auto_two += 1;
        }
        let copies = effective as usize;
        max_copies = max_copies.max(copies);
        total_pages += pages.len() * copies;
        ensure!(
            total_pages <= MAX_PAGES,
            if max_copies > 1 {
                format!("合并后超过 {MAX_PAGES} 页（含打印份数），请减少打印份数或分批打印")
            } else {
                format!("合并后超过 {MAX_PAGES} 页，请减少打印份数或分批打印")
            }
        );

        let overlays = match door.as_deref() {
            Some(door) => watermark_overlays(&doc, &pages, door)?,
            None => HashMap::new(),
        };
        let mut overlay_streams: HashMap<ObjectId, ObjectId> = HashMap::new();
        for (page_id, content) in overlays {
            let stream_id =
                target.add_object(Object::Stream(Stream::new(Dictionary::new(), content)));
            overlay_streams.insert(page_id, stream_id);
        }
        // 同一份纸单重复的那几份共用一个 memo：字体、图片与内容流只复制一次，
        // 打印包不会因为份数增加而成倍变大。
        let mut memo: HashMap<ObjectId, ObjectId> = HashMap::new();
        for _ in 0..copies {
            append_pages(
                &doc,
                &pages,
                &mut target,
                &mut kids,
                &mut memo,
                pages_id,
                index,
                &overlay_streams,
            )?;
        }
    }

    ensure!(total_pages > 0, "没有可打印的页面");
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(kids));
    pages.set("Count", Object::Integer(total_pages as i64));
    target.objects.insert(pages_id, Object::Dictionary(pages));

    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    // 打印对话框默认按页面大小出纸，避免系统把 A4 再缩放一次。
    let mut viewer = Dictionary::new();
    viewer.set("PrintScaling", Object::Name(b"AppDefault".to_vec()));
    catalog.set("ViewerPreferences", Object::Dictionary(viewer));
    target
        .objects
        .insert(catalog_id, Object::Dictionary(catalog));
    target.trailer.set("Root", Object::Reference(catalog_id));

    let mut bytes = Vec::new();
    target
        .save_to(&mut bytes)
        .map_err(|error| anyhow!("打印包写出失败：{error}"))?;
    ensure!(
        bytes.len() <= MAX_OUTPUT_BYTES,
        "合并后的 PDF 太大，请分批打印"
    );
    ensure!(
        bytes.starts_with(b"%PDF-") && bytes.windows(5).any(|window| window == b"%%EOF"),
        "打印包写出不完整"
    );
    // 独立再解析一遍，确认页数没有在复制中丢失。
    let check = Document::load_mem(&bytes).map_err(|error| anyhow!("打印包校验失败：{error}"))?;
    let count = check.get_pages().len();
    ensure!(
        count == total_pages,
        "打印包页数不一致：应为 {total_pages}，实际 {count}"
    );
    Ok(Merged {
        bytes,
        pages: total_pages,
        auto_two,
    })
}

/// 把一份纸单的每一页搬进打印包，顺序与页面树一致。
///
/// `memo` 由调用方持有：同一份纸单重复排几份时共用已复制的字体与图片。
fn append_pages(
    doc: &Document,
    pages: &[ObjectId],
    target: &mut Document,
    kids: &mut Vec<Object>,
    memo: &mut HashMap<ObjectId, ObjectId>,
    pages_id: ObjectId,
    index: usize,
    overlays: &HashMap<ObjectId, ObjectId>,
) -> Result<()> {
    for &page_id in pages {
        let page = doc
            .get_dictionary(page_id)
            .map_err(|error| anyhow!("页面字典读不出来：{error}"))?;
        let media = inherited(doc, page_id, b"MediaBox")
            .filter(|media| !media.is_null())
            .ok_or_else(|| anyhow!("第 {} 份 PDF 的页面没有 MediaBox", index + 1))?;
        let crop = inherited(doc, page_id, b"CropBox").filter(|value| !value.is_null());
        let rotate = inherited(doc, page_id, b"Rotate").filter(|value| !value.is_null());
        let resources = inherited(doc, page_id, b"Resources");
        let user_unit = inherited(doc, page_id, b"UserUnit").filter(|value| !value.is_null());
        let contents = page
            .get(b"Contents")
            .ok()
            .filter(|value| !value.is_null())
            .cloned();
        let group = page
            .get(b"Group")
            .ok()
            .filter(|value| !value.is_null())
            .cloned();

        let mut out = Dictionary::new();
        out.set("Type", Object::Name(b"Page".to_vec()));
        out.set("Parent", Object::Reference(pages_id));
        out.set("MediaBox", copy(doc, &media, target, memo)?);
        if let Some(crop) = crop {
            out.set("CropBox", copy(doc, &crop, target, memo)?);
        }
        if let Some(rotate) = rotate {
            out.set("Rotate", copy(doc, &rotate, target, memo)?);
        }
        out.set(
            "Resources",
            match resources.filter(|resources| !resources.is_null()) {
                Some(resources) => copy(doc, &resources, target, memo)?,
                None => Object::Dictionary(Dictionary::new()),
            },
        );
        let mut out_contents = if let Some(contents) = contents {
            copy(doc, &contents, target, memo)?
        } else {
            // PDF 里的流必须是间接对象；空内容流也一样。
            let empty =
                target.add_object(Object::Stream(Stream::new(Dictionary::new(), Vec::new())));
            Object::Reference(empty)
        };
        if let Some(overlay_id) = overlays.get(&page_id) {
            // 水印先画（页面底层），原页文字、表格与条码后画在最上层，不被遮挡。
            let overlay = Object::Reference(*overlay_id);
            out_contents = match out_contents {
                Object::Array(mut items) => {
                    items.insert(0, overlay);
                    Object::Array(items)
                }
                other => Object::Array(vec![overlay, other]),
            };
        }
        out.set("Contents", out_contents);
        if let Some(group) = group {
            out.set("Group", copy(doc, &group, target, memo)?);
        }
        if let Some(user_unit) = user_unit {
            out.set("UserUnit", copy(doc, &user_unit, target, memo)?);
        }
        let page_out = target.add_object(Object::Dictionary(out));
        kids.push(Object::Reference(page_out));
    }
    Ok(())
}

fn watermark_overlays(
    doc: &Document,
    pages: &[ObjectId],
    door: &str,
) -> Result<HashMap<ObjectId, Vec<u8>>> {
    let mut hits: Vec<ObjectId> = Vec::new();
    for &page_id in pages {
        if let Ok(content) = doc.get_page_content(page_id)
            && crate::watermark::is_summary(&content)
        {
            hits.push(page_id);
        }
    }
    if hits.is_empty()
        && let Some(&last) = pages.last()
    {
        hits.push(last);
    }
    let mut overlays = HashMap::new();
    for page_id in hits {
        let (x, y, width, height) = page_box(doc, page_id);
        if let Some(content) = crate::watermark::content(door, x, y, width, height) {
            overlays.insert(page_id, content);
        }
    }
    Ok(overlays)
}

fn resolve_object(doc: &Document, object: &Object) -> Object {
    match object {
        Object::Reference(id) => doc
            .get_object(*id)
            .map(|object| resolve_object(doc, object))
            .unwrap_or(Object::Null),
        other => other.clone(),
    }
}

fn number_value(object: &Object) -> Option<f64> {
    match object {
        Object::Integer(value) => Some(*value as f64),
        Object::Real(value) => Some(*value as f64),
        _ => None,
    }
}

fn page_box(doc: &Document, page_id: ObjectId) -> (f64, f64, f64, f64) {
    if let Some(media) = inherited(doc, page_id, b"MediaBox") {
        let resolved = resolve_object(doc, &media);
        if let Object::Array(items) = resolved
            && items.len() == 4
            && let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                number_value(&resolve_object(doc, &items[0])),
                number_value(&resolve_object(doc, &items[1])),
                number_value(&resolve_object(doc, &items[2])),
                number_value(&resolve_object(doc, &items[3])),
            )
            && x2 > x1
            && y2 > y1
        {
            return (x1, y1, x2 - x1, y2 - y1);
        }
    }
    (0.0, 0.0, 595.276, 841.89)
}

/// 页面属性可能继承自父节点（`/Parent`）。逐层向上找，限制深度，避免坏 PDF 成环。
fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page_id;
    let mut seen = HashSet::new();
    for _ in 0..32 {
        if !seen.insert(current) {
            return None;
        }
        let dict = doc.get_dictionary(current).ok()?;
        if let Ok(value) = dict.get(key) {
            // 保留引用，让复制器用 memo 共享字体/图片；展开成直接对象会让
            // 每一页都复制一份相同资源，打印包会大几十倍。
            return Some(value.clone());
        }
        let parent = dict.get(b"Parent").ok()?;
        current = match parent {
            Object::Reference(id) => *id,
            _ => return None,
        };
    }
    None
}

/// 递归复制一个对象。引用会分配新的对象号；同一个源对象只复制一次，
/// 因此共享字体、图片不会在输出里变成几十份。
fn copy(
    doc: &Document,
    value: &Object,
    target: &mut Document,
    memo: &mut HashMap<ObjectId, ObjectId>,
) -> Result<Object> {
    match value {
        Object::Reference(id) => {
            if let Some(new_id) = memo.get(id) {
                return Ok(Object::Reference(*new_id));
            }
            let object = doc
                .get_object(*id)
                .map_err(|error| anyhow!("缺少对象 {id:?}：{error}"))?;
            let new_id = target.new_object_id();
            memo.insert(*id, new_id);
            target.objects.insert(new_id, Object::Null);
            let copied = copy(doc, object, target, memo)?;
            target.objects.insert(new_id, copied);
            Ok(Object::Reference(new_id))
        }
        Object::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(copy(doc, item, target, memo)?);
            }
            Ok(Object::Array(out))
        }
        Object::Dictionary(dict) => {
            let mut out = Dictionary::new();
            // lopdf 的 Dictionary 只有 Deref，没有 IntoIterator for &Dictionary。
            #[allow(clippy::explicit_iter_loop)]
            for (key, item) in dict.iter() {
                out.set(key.clone(), copy(doc, item, target, memo)?);
            }
            Ok(Object::Dictionary(out))
        }
        Object::Stream(stream) => {
            let mut dict = Dictionary::new();
            #[allow(clippy::explicit_iter_loop)]
            for (key, item) in stream.dict.iter() {
                // 长度由新流自己写；源引用留着会复制一个无意义的长度对象。
                if key == b"Length" {
                    continue;
                }
                dict.set(key.clone(), copy(doc, item, target, memo)?);
            }
            let mut out = Stream::new(dict, stream.content.clone());
            out.allows_compression = stream.allows_compression;
            Ok(Object::Stream(out))
        }
        other => Ok(other.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    /// 两页 A4，第二页用父节点继承 Resources，验证合并不丢资源与页数。
    fn sample(label: &str, with_form: bool) -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });
        let content_id = doc.add_object(Stream::new(
            Dictionary::new(),
            format!("BT /F1 12 Tf 40 780 Td ({label}) Tj ET").into_bytes(),
        ));
        let form_id = if with_form {
            Some(doc.add_object(dictionary! {
                "Type" => "Annot",
                "Subtype" => "Widget",
                "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            }))
        } else {
            None
        };
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content_id,
        });
        let mut kids = vec![page_id.into()];
        if let Some(form) = form_id {
            let second = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
                "Contents" => content_id,
                "Annots" => vec![form.into()],
            });
            kids.push(second.into());
        }
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => 2,
            "Resources" => resources_id,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn merges_pages_in_order_and_keeps_vector_content() {
        let first = sample("第一张", false);
        let second = sample("第二张", true);
        let merged = merge(vec![first, second], 1).expect("合并成功");
        assert_eq!(merged.pages, 3);
        let doc = Document::load_mem(&merged.bytes).expect("输出能被独立解析");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 3);
        let content = doc
            .get_page_content(*pages.get(&1).unwrap())
            .expect("第一页内容");
        assert!(String::from_utf8_lossy(&content).contains("第一张"));
        let content = doc
            .get_page_content(*pages.get(&2).unwrap())
            .expect("继承的资源也要能用");
        assert!(String::from_utf8_lossy(&content).contains("第二张"));
        // 注释不参与打印，不应被带进输出。
        for page_id in pages.values() {
            let page = doc.get_dictionary(*page_id).unwrap();
            assert!(page.get(b"Annots").is_err());
        }
    }

    #[test]
    fn copies_repeat_each_paper_side_by_side() {
        let first = sample("第一张", false);
        let second = sample("第二张", true);
        let merged = merge(vec![first, second], 2).expect("合并成功");
        // 第一张 1 页、第二张 2 页；每份排两遍：1 1 2 2 2 2。
        assert_eq!(merged.pages, 6);
        let doc = Document::load_mem(&merged.bytes).expect("输出能被独立解析");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 6);
        for number in 1..=2 {
            let content = doc
                .get_page_content(*pages.get(&number).unwrap())
                .expect("第一张的页");
            assert!(String::from_utf8_lossy(&content).contains("第一张"));
        }
        for number in 3..=6 {
            let content = doc
                .get_page_content(*pages.get(&number).unwrap())
                .expect("第二张的页");
            assert!(String::from_utf8_lossy(&content).contains("第二张"));
        }
        // 份数不接受 0 或超过上限。
        assert!(merge(vec![sample("x", false)], 0).is_err());
        assert!(merge(vec![sample("x", false)], MAX_COPIES + 1).is_err());
    }

    #[test]
    fn per_paper_copies_keep_single_copy_papers_at_one() {
        let board = sample("排序单", false);
        let delivery = sample("配送单", true);
        let merged = merge_with_copies(vec![(board, 3), (delivery, 1)]).expect("合并成功");
        // 排序单 1 页 × 3 份，配送单 2 页 × 1 份：共 5 页，配送单不再重复。
        assert_eq!(merged.pages, 5);
        let doc = Document::load_mem(&merged.bytes).expect("输出能被独立解析");
        let pages = doc.get_pages();
        assert_eq!(pages.len(), 5);
        for number in 1..=3 {
            let content = doc
                .get_page_content(*pages.get(&number).unwrap())
                .expect("排序单的页");
            assert!(String::from_utf8_lossy(&content).contains("排序单"));
        }
        for number in 4..=5 {
            let content = doc
                .get_page_content(*pages.get(&number).unwrap())
                .expect("配送单的页");
            assert!(String::from_utf8_lossy(&content).contains("配送单"));
        }
        // 每份各自的份数同样限制在合法范围内。
        assert!(merge_with_copies(vec![(sample("x", false), 0)]).is_err());
        assert!(merge_with_copies(vec![(sample("x", false), MAX_COPIES + 1)]).is_err());
    }

    #[test]
    fn large_pack_supports_thousands_of_pages_without_blowing_up() {
        let one = sample("批量页", false);
        let mut inputs = Vec::new();
        for _ in 0..400 {
            inputs.push((one.clone(), 5));
        }
        let started = std::time::Instant::now();
        let merged = merge_with_copies(inputs).expect("2000 页批量包应能合并");
        assert_eq!(merged.pages, MAX_PAGES);
        let doc = Document::load_mem(&merged.bytes).expect("大包可独立解析");
        assert_eq!(doc.get_pages().len(), MAX_PAGES);
        assert!(started.elapsed().as_secs() < 30, "大包合并不应卡死");
        let mut too_many = Vec::new();
        for _ in 0..401 {
            too_many.push((one.clone(), 5));
        }
        let error = merge_with_copies(too_many).expect_err("超过页数上限应拒绝");
        assert!(error.to_string().contains("超过"));
    }

    #[test]
    fn summary_page_gets_door_watermark_only_where_requested() {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let plain = doc.add_object(Stream::new(
            Dictionary::new(),
            b"BT /F1 12 Tf 40 780 Td (plain) Tj ET".to_vec(),
        ));
        let summary_bytes: Vec<u8> = b"BT /F1 12 Tf 40 700 Td ("
            .iter()
            .copied()
            .chain([0x96, 0xf6, 0x4e, 0xf6, 0x6c, 0x47, 0x60, 0x3b])
            .chain(b") Tj ET".iter().copied())
            .collect();
        let summary = doc.add_object(Stream::new(Dictionary::new(), summary_bytes));
        let first = doc.add_object(lopdf::dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => plain,
        });
        let second = doc.add_object(lopdf::dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => summary,
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(lopdf::dictionary! {
                "Type" => "Pages",
                "Kids" => vec![first.into(), second.into()],
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let merged = merge_pack(vec![PackInput {
            bytes,
            copies: 2,
            door: Some("11号门".to_string()),
            single_page_two: false,
        }])
        .expect("带门号水印合并成功");
        assert_eq!(merged.pages, 4);
        let out = Document::load_mem(&merged.bytes).expect("输出可解析");
        let pages = out.get_pages();
        let content = |number: u32| {
            String::from_utf8_lossy(&out.get_page_content(*pages.get(&number).unwrap()).unwrap())
                .to_string()
        };
        assert!(!content(1).contains("0.55 g"));
        assert!(content(2).starts_with("q\n0.55 g\n"));
        assert!(!content(3).contains("0.55 g"));
        assert!(content(4).starts_with("q\n0.55 g\n"));
        assert_eq!(content(2).matches("0.55 g").count(), 1);
    }

    #[test]
    fn single_page_boards_auto_double_but_delivery_and_multi_page_do_not() {
        let one_page = sample("单页排序单", false);
        let two_page = sample("两页排序单", true);
        let delivery = sample("配送单", false);
        let merged = merge_pack(vec![
            PackInput {
                bytes: one_page.clone(),
                copies: 1,
                door: Some("4号门".to_string()),
                single_page_two: true,
            },
            PackInput {
                bytes: two_page.clone(),
                copies: 1,
                door: None,
                single_page_two: true,
            },
            PackInput {
                bytes: delivery.clone(),
                copies: 1,
                door: None,
                single_page_two: false,
            },
        ])
        .expect("单页自动两份合并成功");
        // 单页排序单 2 页 + 两页排序单 2 页 + 配送单 1 页 = 5 页。
        assert_eq!(merged.pages, 5);
        assert_eq!(merged.auto_two, 1);
        let doc = Document::load_mem(&merged.bytes).expect("输出可解析");
        assert_eq!(doc.get_pages().len(), 5);

        // 已配置 2 份以上不叠加；关闭开关时单页保持 1 份。
        let configured = merge_pack(vec![PackInput {
            bytes: one_page.clone(),
            copies: 3,
            door: None,
            single_page_two: true,
        }])
        .expect("配置 3 份");
        assert_eq!(configured.pages, 3);
        assert_eq!(configured.auto_two, 0);
        let single =
            prepare_single_pdf(&one_page, 1, Some("4号门"), true).expect("单份直发单页自动两份");
        assert_eq!(single.pages, 2);
        assert_eq!(single.auto_two, 1);
        let off = merge_pack(vec![PackInput {
            bytes: one_page,
            copies: 1,
            door: None,
            single_page_two: false,
        }])
        .expect("关闭开关");
        assert_eq!(off.pages, 1);
        assert_eq!(off.auto_two, 0);

        assert_eq!(page_count(&two_page).unwrap(), 2);
        assert_eq!(effective_copies(1, 1, true), 2);
        assert_eq!(effective_copies(2, 1, true), 1);
        assert_eq!(effective_copies(1, 3, true), 3);
    }

    #[test]
    fn malformed_or_encrypted_input_fails_instead_of_dropping_pages() {
        assert!(merge(vec![b"not a pdf".to_vec()], 1).is_err());
        let mut doc = Document::load_mem(&sample("x", false)).unwrap();
        let encrypt_id = doc.add_object(dictionary! { "Filter" => "Standard" });
        doc.trailer.set("Encrypt", Object::Reference(encrypt_id));
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        // 带 /Encrypt 的 PDF 无法在不知口令的情况下解密，直接拒绝而不是丢页。
        assert!(merge(vec![bytes], 1).is_err());
    }
}
