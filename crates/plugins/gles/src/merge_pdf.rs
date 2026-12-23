use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{HashMap, HashSet};

const MAX_PAGES: usize = 800;
pub const MAX_COPIES: u32 = 5;

pub struct Merged {
    pub bytes: Vec<u8>,
    pub pages: usize,
}

pub fn merge_with_copies(inputs: Vec<(Vec<u8>, u32)>) -> Result<Merged, String> {
    if inputs.is_empty() { return Err("没有要合并的纸单".into()); }
    let mut target = Document::with_version("1.7");
    let pages_id = target.new_object_id();
    let catalog_id = target.new_object_id();
    target.objects.insert(pages_id, Object::Null);
    target.objects.insert(catalog_id, Object::Null);
    let mut kids: Vec<Object> = Vec::new();
    let mut total_pages = 0usize;
    for (index, (bytes, copies)) in inputs.into_iter().enumerate() {
        if !(1..=MAX_COPIES).contains(&copies) { return Err(format!("第 {} 份打印份数须在 1 到 {} 之间", index + 1, MAX_COPIES)); }
        if !bytes.starts_with(b"%PDF-") { return Err(format!("第 {} 份不是 PDF", index + 1)); }
        let doc = Document::load_mem(&bytes).map_err(|e| format!("第 {} 份 PDF 解析失败：{e}", index + 1))?;
        if doc.is_encrypted() { return Err(format!("第 {} 份 PDF 已加密", index + 1)); }
        let pages: Vec<ObjectId> = doc.get_pages().into_values().collect();
        if pages.is_empty() { return Err(format!("第 {} 份 PDF 没有页面", index + 1)); }
        total_pages += pages.len() * copies as usize;
        if total_pages > MAX_PAGES { return Err(format!("合并后超过 {MAX_PAGES} 页，请减少打印份数或分批打印")); }
        let mut memo: HashMap<ObjectId, ObjectId> = HashMap::new();
        for _ in 0..copies {
            append_pages(&doc, &pages, &mut target, &mut kids, &mut memo, pages_id, index)?;
        }
    }
    if total_pages == 0 { return Err("没有可打印的页面".into()); }
    let mut pages = Dictionary::new();
    pages.set("Type", Object::Name(b"Pages".to_vec()));
    pages.set("Kids", Object::Array(kids));
    pages.set("Count", Object::Integer(total_pages as i64));
    target.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", Object::Name(b"Catalog".to_vec()));
    catalog.set("Pages", Object::Reference(pages_id));
    let mut viewer = Dictionary::new();
    viewer.set("PrintScaling", Object::Name(b"AppDefault".to_vec()));
    catalog.set("ViewerPreferences", Object::Dictionary(viewer));
    target.objects.insert(catalog_id, Object::Dictionary(catalog));
    target.trailer.set("Root", Object::Reference(catalog_id));
    let mut bytes = Vec::new();
    target.save_to(&mut bytes).map_err(|e| format!("打印包写出失败：{e}"))?;
    if !bytes.starts_with(b"%PDF-") || !bytes.windows(5).any(|w| w == b"%%EOF") {
        return Err("打印包写出不完整".into());
    }
    let check = Document::load_mem(&bytes).map_err(|e| format!("打印包校验失败：{e}"))?;
    let count = check.get_pages().len();
    if count != total_pages { return Err(format!("打印包页数不一致：应为 {total_pages}，实际 {count}")); }
    Ok(Merged { bytes, pages: total_pages })
}

fn append_pages(doc: &Document, pages: &[ObjectId], target: &mut Document, kids: &mut Vec<Object>, memo: &mut HashMap<ObjectId, ObjectId>, pages_id: ObjectId, index: usize) -> Result<(), String> {
    for &page_id in pages {
        let page = doc.get_dictionary(page_id).map_err(|e| format!("页面字典读不出来：{e}"))?;
        let media = inherited(doc, page_id, b"MediaBox").filter(|v| !v.is_null()).ok_or_else(|| format!("第 {} 份 PDF 的页面没有 MediaBox", index + 1))?;
        let crop = inherited(doc, page_id, b"CropBox").filter(|v| !v.is_null());
        let rotate = inherited(doc, page_id, b"Rotate").filter(|v| !v.is_null());
        let resources = inherited(doc, page_id, b"Resources");
        let user_unit = inherited(doc, page_id, b"UserUnit").filter(|v| !v.is_null());
        let contents = page.get(b"Contents").ok().filter(|v| !v.is_null()).cloned();
        let group = page.get(b"Group").ok().filter(|v| !v.is_null()).cloned();
        let mut out = Dictionary::new();
        out.set("Type", Object::Name(b"Page".to_vec()));
        out.set("Parent", Object::Reference(pages_id));
        out.set("MediaBox", copy(doc, &media, target, memo)?);
        if let Some(v) = crop { out.set("CropBox", copy(doc, &v, target, memo)?); }
        if let Some(v) = rotate { out.set("Rotate", copy(doc, &v, target, memo)?); }
        out.set("Resources", match resources.filter(|v| !v.is_null()) {
            Some(v) => copy(doc, &v, target, memo)?,
            None => Object::Dictionary(Dictionary::new()),
        });
        out.set("Contents", match contents {
            Some(v) => copy(doc, &v, target, memo)?,
            None => {
                let empty = target.add_object(Object::Stream(Stream::new(Dictionary::new(), Vec::new())));
                Object::Reference(empty)
            }
        });
        if let Some(v) = group { out.set("Group", copy(doc, &v, target, memo)?); }
        if let Some(v) = user_unit { out.set("UserUnit", copy(doc, &v, target, memo)?); }
        let page_out = target.add_object(Object::Dictionary(out));
        kids.push(Object::Reference(page_out));
    }
    Ok(())
}

fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page_id;
    let mut seen = HashSet::new();
    for _ in 0..32 {
        if !seen.insert(current) { return None; }
        let dict = doc.get_dictionary(current).ok()?;
        if let Ok(value) = dict.get(key) { return Some(value.clone()); }
        match dict.get(b"Parent").ok()? {
            Object::Reference(id) => current = *id,
            _ => return None,
        }
    }
    None
}

fn copy(doc: &Document, value: &Object, target: &mut Document, memo: &mut HashMap<ObjectId, ObjectId>) -> Result<Object, String> {
    match value {
        Object::Reference(id) => {
            if let Some(new_id) = memo.get(id) { return Ok(Object::Reference(*new_id)); }
            let object = doc.get_object(*id).map_err(|e| format!("缺少对象 {id:?}：{e}"))?;
            let new_id = target.new_object_id();
            memo.insert(*id, new_id);
            target.objects.insert(new_id, Object::Null);
            let copied = copy(doc, object, target, memo)?;
            target.objects.insert(new_id, copied);
            Ok(Object::Reference(new_id))
        }
        Object::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items { out.push(copy(doc, item, target, memo)?); }
            Ok(Object::Array(out))
        }
        Object::Dictionary(dict) => {
            let mut out = Dictionary::new();
            for (key, item) in dict.iter() { out.set(key.clone(), copy(doc, item, target, memo)?); }
            Ok(Object::Dictionary(out))
        }
        Object::Stream(stream) => {
            let mut dict = Dictionary::new();
            for (key, item) in stream.dict.iter() {
                if key == b"Length" { continue; }
                dict.set(key.clone(), copy(doc, item, target, memo)?);
            }
            let mut out = Stream::new(dict, stream.content.clone());
            out.allows_compression = stream.allows_compression;
            Ok(Object::Stream(out))
        }
        other => Ok(other.clone()),
    }
}
