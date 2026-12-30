//! Lumen Folio 2030 —— 知微原生卡片设计系统（对话即刊本）。
//!
//! 模块图：
//! - [`tokens`]：三层令牌（原始色 → 语义角色 → 组件别名）与尺度常量；
//! - [`text`]：字体发现、HarfRust 塑形、CJK 断行禁则、字形/emoji 缓存；
//! - [`paint`]：排版 IR（`Page`/`Op`）与 tiny-skia 光栅画家、PNG 编码；
//! - [`md`] / [`md_render`]：Markdown 解析与刊本式渲染；
//! - [`kit`]：通用版块（分节头 / 仪表带 / 指令表 / 芯片格 / 键值面板 / 提示块 / 空态）；
//! - [`audit`]：排版零容忍审计（越界、重叠、字号下限）。

pub mod audit;
pub mod kit;
pub mod md;
pub mod md_render;
pub mod mirror;
pub mod paint;
pub mod text;
pub mod tokens;

pub use audit::{audit_page, Violation};
pub use kit::{Doc, TextStyle};
pub use md::parse_markdown;
pub use md_render::{render_blocks, render_markdown, MdStyle};
pub use paint::{render_png, Op, OpKind, Page, ShapeOp, Tag};
pub use text::{fonts, Align, FontBook, StyledSpan};
pub use tokens::{Mode, Palette, Rgba, Role, Theme, ToneColors, ToneRole};

#[cfg(test)]
mod tests;
