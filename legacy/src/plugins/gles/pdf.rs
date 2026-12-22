//! 把 WMS 的看板件配送单从 100×70 mm 横版标签放到 A4 竖版的不干胶格位。
//!
//! 站点给的是 JasperReports 原版：`MediaBox` 199×284 pt、`/Rotate 90`，显示出来
//! 是一张 100×70 mm 的横版标签。华为打印预览只按 A4 竖版出纸，非 A4 页面会被
//! 拒绝或截断。这里不重画内容，也不栅格化：把原页内容作为一段内容流，按原页
//! 的显示方向旋转后**保持原尺寸**，放到 2×4 不干胶 A4 的左上格；条码和文字仍是矢量。
//! 格位坐标取自现有的 `看板件配送单-A4不干胶8格.pdf`：标签 283.46×198.43 pt，
//! 左上格原点 (13.64, 618.24)。不放大、不居中，撕下来就是原来的 100×70。
//!
//! 只处理配送单；排序单本来就是 A4，调用方不会送进来。

use anyhow::{Result, anyhow, bail};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// A4，单位 pt（1 pt = 1/72 inch）。
const A4_W: f32 = 595.276;
const A4_H: f32 = 841.89;
/// 100×70 mm 不干胶标签；与 A4 八格模板一致。
const LABEL_W: f32 = 283.46;
const LABEL_H: f32 = 198.43;
/// 2×4 模板的左上格原点（PDF 左下角坐标），来自现有八格 PDF。
const LABEL_X: f32 = 13.64;
const LABEL_Y: f32 = 618.24;

/// 转成 A4 竖版。已经是 A4 竖版、无需旋转的页面原样保留。
pub fn a4_portrait(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut doc = Document::load_mem(bytes).map_err(|error| anyhow!("PDF 解析失败：{error}"))?;
    let pages = doc.get_pages();
    if pages.is_empty() {
        bail!("PDF 没有页面");
    }
    let mut changed = false;
    for (_, page_id) in pages {
        changed |= transform_page(&mut doc, page_id)?;
    }
    if !changed {
        return Ok(bytes.to_vec());
    }
    // 原始内容刚被解压过；统一压一遍，避免转换后文件明显变大。
    doc.compress();
    let mut out = Vec::new();
    doc.save_to(&mut out)
        .map_err(|error| anyhow!("A4 PDF 写出失败：{error}"))?;
    if !out.starts_with(b"%PDF-") || !out.windows(5).any(|window| window == b"%%EOF") {
        bail!("转换后的 PDF 不完整");
    }
    Ok(out)
}

fn transform_page(doc: &mut Document, page_id: ObjectId) -> Result<bool> {
    let media = inherited(doc, page_id, b"MediaBox")
        .as_ref()
        .and_then(rect);
    let crop = inherited(doc, page_id, b"CropBox")
        .as_ref()
        .and_then(rect);
    let crop_differs = match (media, crop) {
        (Some(media), Some(crop)) => media != crop,
        (None, Some(_)) => true,
        _ => false,
    };
    let box_ = match (media, crop) {
        (Some(media), Some(crop)) => intersect(media, crop).unwrap_or(media),
        (Some(media), None) => media,
        (None, Some(crop)) => crop,
        (None, None) => return Err(anyhow!("PDF 页面没有 MediaBox")),
    };
    let (llx, lly, urx, ury) = box_;
    let width = urx - llx;
    let height = ury - lly;
    if width <= 1.0 || height <= 1.0 {
        return Err(anyhow!("PDF 页面尺寸无效"));
    }
    let rotation = inherited(doc, page_id, b"Rotate")
        .as_ref()
        .and_then(|value| value.as_i64().ok())
        .map(|value| value.rem_euclid(360) as i32)
        .unwrap_or(0);
    let (shown_w, shown_h) = if matches!(rotation, 90 | 270) {
        (height, width)
    } else {
        (width, height)
    };
    if rotation == 0 && (width - A4_W).abs() < 1.0 && (height - A4_H).abs() < 1.0 {
        return Ok(false);
    }

    // 不放大：原标签已经是 100×70，只做 0.2% 的微小取整以精确贴合格位。
    let scale = (LABEL_W / shown_w)
        .min(LABEL_H / shown_h)
        .clamp(0.001, 1.0);
    let (a, b, c, d, e, f) = placement(rotation, scale, box_);

    let old = doc
        .get_page_content(page_id)
        .map_err(|error| anyhow!("PDF 页面内容读取失败：{error}"))?;
    let mut content = Vec::with_capacity(old.len() + 160);
    content.extend_from_slice(
        format!("q\n{a:.5} {b:.5} {c:.5} {d:.5} {e:.5} {f:.5} cm\n").as_bytes(),
    );
    // 原页显式声明了与 MediaBox 不同的 CropBox 时，裁到可见区域，
    // 避免裁剪框外的内容被变换后打印到 A4 相邻格位。
    if crop_differs {
        content.extend_from_slice(
            format!("{llx:.5} {lly:.5} {width:.5} {height:.5} re W n\n").as_bytes(),
        );
    }
    content.extend_from_slice(&old);
    content.extend_from_slice(b"\nQ\n");
    let stream_id = doc.add_object(Object::Stream(Stream::new(Dictionary::new(), content)));

    let page = doc
        .get_object_mut(page_id)
        .and_then(Object::as_dict_mut)
        .map_err(|error| anyhow!("PDF 页面字典无效：{error}"))?;
    page.set("Contents", Object::Reference(stream_id));
    page.set("MediaBox", a4_box());
    page.set("CropBox", a4_box());
    for key in [b"Rotate".as_slice(), b"Annots", b"TrimBox", b"BleedBox", b"ArtBox"] {
        page.remove(key);
    }
    Ok(true)
}

/// 把原页用户坐标映射成 A4 左上格的显示坐标；旋转矩阵与 PDF /Rotate 顺时针一致。
fn placement(rotation: i32, scale: f32, (llx, lly, urx, ury): (f32, f32, f32, f32)) -> (f32, f32, f32, f32, f32, f32) {
    let tx = LABEL_X;
    let ty = LABEL_Y;
    match rotation {
        90 => (
            0.0,
            -scale,
            scale,
            0.0,
            tx - scale * lly,
            ty + scale * urx,
        ),
        180 => (
            -scale,
            0.0,
            0.0,
            -scale,
            tx + scale * urx,
            ty + scale * ury,
        ),
        270 => (
            0.0,
            scale,
            -scale,
            0.0,
            tx + scale * ury,
            ty - scale * llx,
        ),
        _ => (
            scale,
            0.0,
            0.0,
            scale,
            tx - scale * llx,
            ty - scale * lly,
        ),
    }
}

fn intersect(left: (f32, f32, f32, f32), right: (f32, f32, f32, f32)) -> Option<(f32, f32, f32, f32)> {
    let llx = left.0.max(right.0);
    let lly = left.1.max(right.1);
    let urx = left.2.min(right.2);
    let ury = left.3.min(right.3);
    (urx - llx > 1.0 && ury - lly > 1.0).then_some((llx, lly, urx, ury))
}

fn a4_box() -> Object {
    Object::Array(vec![
        Object::from(0.0f32),
        Object::from(0.0f32),
        Object::from(A4_W),
        Object::from(A4_H),
    ])
}

fn rect(value: &Object) -> Option<(f32, f32, f32, f32)> {
    let items = value.as_array().ok()?;
    if items.len() != 4 {
        return None;
    }
    let mut out = [0.0f32; 4];
    for (index, item) in items.iter().enumerate() {
        out[index] = item.as_float().ok()?;
    }
    Some((out[0], out[1], out[2], out[3]))
}

/// 页面属性可能继承自父节点（`/Parent`）。逐层向上找，限制深度，避免坏 PDF 成环。
fn inherited(doc: &Document, page_id: ObjectId, key: &[u8]) -> Option<Object> {
    let mut current = page_id;
    for _ in 0..16 {
        let dict = doc.get_dictionary(current).ok()?;
        if let Ok(value) = dict.get(key) {
            return Some(match value {
                Object::Reference(id) => doc.get_object(*id).ok()?.clone(),
                other => other.clone(),
            });
        }
        let parent = dict.get(b"Parent").ok()?;
        current = match parent {
            Object::Reference(id) => *id,
            _ => return None,
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::dictionary;

    fn sample() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"0 0 1 rg\n0 0 100 100 re f\n".to_vec();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 199.into(), 284.into()],
            "Rotate" => 90,
            "Contents" => content_id,
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
            "MediaBox" => vec![0.into(), 0.into(), 199.into(), 284.into()],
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

    /// 维护者手动验证用：把一份真实配送单转成 A4，确认格位与条码。
    /// 不设环境变量时跳过，测试集里不放客户 PDF。
    #[test]
    fn convert_a_real_delivery_note_when_asked() {
        let Ok(input) = std::env::var("GLES_SAMPLE_PDF") else {
            return;
        };
        let bytes = std::fs::read(&input).expect("读取样例 PDF");
        let out = a4_portrait(&bytes).expect("转 A4");
        let target = std::env::var("GLES_SAMPLE_OUT").expect("指定输出路径");
        std::fs::write(&target, &out).expect("写出 A4 PDF");
        let doc = Document::load_mem(&out).unwrap();
        let (_, page_id) = doc.get_pages().into_iter().next().unwrap();
        let page = doc.get_dictionary(page_id).unwrap();
        let box_ = rect(page.get(b"MediaBox").unwrap()).unwrap();
        assert!((box_.2 - A4_W).abs() < 0.1);
        assert!((box_.3 - A4_H).abs() < 0.1);
    }

    #[test]
    fn rotated_label_becomes_a4_portrait() {
        let out = a4_portrait(&sample()).unwrap();
        let doc = Document::load_mem(&out).unwrap();
        let (_, page_id) = doc.get_pages().into_iter().next().unwrap();
        let page = doc.get_dictionary(page_id).unwrap();
        let box_ = rect(page.get(b"MediaBox").unwrap()).unwrap();
        assert!((box_.2 - A4_W).abs() < 0.1);
        assert!((box_.3 - A4_H).abs() < 0.1);
        assert!(page.get(b"Rotate").is_err());
        let content = doc.get_page_content(page_id).unwrap();
        assert!(content.starts_with(b"q\n"));
        assert!(content.ends_with(b"\nQ\n"));
        // 放到左上格，而不是居中或铺满。
        let matrix = String::from_utf8_lossy(&content);
        assert!(matrix.contains("13.64000"));
        // 旋转 90° 后 y 平移落在左上格顶边附近（618.24 + 198.43）。
        assert!(matrix.contains("816."));
    }

    #[test]
    fn all_rotations_fit_inside_top_left_label() {
        let rect = (0.0, 0.0, 199.0, 284.0);
        for rotation in [0, 90, 180, 270] {
            let (shown_w, shown_h) = if matches!(rotation, 90 | 270) {
                (284.0, 199.0)
            } else {
                (199.0, 284.0)
            };
            let scale = (LABEL_W / shown_w).min(LABEL_H / shown_h).min(1.0);
            let (a, b, c, d, e, f) = placement(rotation, scale, rect);
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            for (x, y) in [
                (rect.0, rect.1),
                (rect.0, rect.3),
                (rect.2, rect.1),
                (rect.2, rect.3),
            ] {
                xs.push(a * x + c * y + e);
                ys.push(b * x + d * y + f);
            }
            let min_x = xs.iter().copied().fold(f32::INFINITY, f32::min);
            let max_x = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let min_y = ys.iter().copied().fold(f32::INFINITY, f32::min);
            let max_y = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            assert!((min_x - LABEL_X).abs() < 0.05, "rotation {rotation} x");
            assert!((min_y - LABEL_Y).abs() < 0.05, "rotation {rotation} y");
            assert!(max_x <= LABEL_X + LABEL_W + 0.05, "rotation {rotation} right");
            assert!(max_y <= LABEL_Y + LABEL_H + 0.05, "rotation {rotation} top");
        }
    }

    #[test]
    fn explicit_crop_box_is_clipped() {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"0 0 1 rg\n0 0 100 100 re f\n".to_vec();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 199.into(), 284.into()],
            "CropBox" => vec![10.into(), 10.into(), 150.into(), 200.into()],
            "Rotate" => 90,
            "Contents" => content_id,
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut input = Vec::new();
        doc.save_to(&mut input).unwrap();
        let out = a4_portrait(&input).unwrap();
        let doc = Document::load_mem(&out).unwrap();
        let (_, page_id) = doc.get_pages().into_iter().next().unwrap();
        let content = String::from_utf8_lossy(&doc.get_page_content(page_id).unwrap()).to_string();
        assert!(content.contains("10.00000 10.00000 140.00000 190.00000 re W n"));
    }

    #[test]
    fn already_a4_portrait_is_returned_verbatim() {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let content = b"BT ET\n".to_vec();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.276f32.into(), 841.89f32.into()],
            "Contents" => content_id,
        });
        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        let mut input = Vec::new();
        doc.save_to(&mut input).unwrap();
        assert_eq!(a4_portrait(&input).unwrap(), input);
    }
}
