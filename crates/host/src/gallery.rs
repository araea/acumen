//! 图库宿主接线：路径域校验在宿主，图片校验/裁剪/缩略图/原子落盘在 acumen-media-core。

use crate::instance::Instance;
use serde_json::Value;
use std::path::PathBuf;

pub use acumen_media_core::GalleryError;

fn bed(plugin: &str) -> Option<&'static str> {
    match plugin {
        "welcome" => Some("welcome"),
        _ => None,
    }
}

fn data_dir(inst: &Instance, plugin: &str) -> Result<PathBuf, GalleryError> {
    let Some(name) = bed(plugin) else {
        return Err(GalleryError::NotFound(format!("no gallery for {plugin}")));
    };
    Ok(inst.plugin_data_dir(name))
}

pub async fn list(inst: &Instance, plugin: &str) -> Result<Value, GalleryError> {
    let dir = data_dir(inst, plugin)?;
    acumen_media_core::list(&dir, plugin).await
}

pub async fn upload(
    inst: &Instance,
    plugin: &str,
    original: Option<&str>,
    content_type: &str,
    body: Vec<u8>,
) -> Result<Value, GalleryError> {
    let dir = data_dir(inst, plugin)?;
    acumen_media_core::upload(&dir, plugin, original, content_type, body).await
}

pub async fn read_asset(
    inst: &Instance,
    plugin: &str,
    name: &str,
    width: Option<u32>,
) -> Result<(Vec<u8>, &'static str), GalleryError> {
    let dir = data_dir(inst, plugin)?;
    acumen_media_core::read_asset(&dir, name, width).await
}

pub async fn delete_asset(
    inst: &Instance,
    plugin: &str,
    name: &str,
) -> Result<Value, GalleryError> {
    let dir = data_dir(inst, plugin)?;
    acumen_media_core::delete_asset(&dir, name).await
}
