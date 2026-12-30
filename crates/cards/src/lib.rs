//! 知微统一卡片设计系统。
//!
//! - `folio`：Lumen Folio 2030 原生设计系统（令牌 / 排字 / 光栅 / 组件 / 审计），
//!   由 OAI 回复卡片使用，不依赖浏览器与 CSS 排版；
//! - `CARD_CSS`：Lumen Ink 2027 的 CSS 版式层，保留给其余仍走 HTML 截图的插件
//!   （help / ai-news / gles / stats 走势图等），与 `folio` 的语义令牌同源。

pub mod folio;

pub const CARD_CSS: &str = include_str!("../assets/lumen-card.css");

/// HTML 文本转义（属性与文本节点通用）。
pub fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// 线性图标集（24 网格、描边 1.9、圆头圆角），供卡片分节复用。
pub fn icon(name: &str) -> &'static str {
    match name {
        "chat" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M20.5 11.5a7.5 7.5 0 0 1-7.5 7.3c-1.3 0-2.6-.3-3.6-.7L4 19l1.2-4.6A7.3 7.3 0 0 1 5 11a7.5 7.5 0 0 1 15.5.5Z\"/><path d=\"M9 11.5h.01M12 11.5h.01M15 11.5h.01\"/></svg>"
        }
        "sliders" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"><path d=\"M4 7h16M4 12h16M4 17h16\"/><circle cx=\"9\" cy=\"7\" r=\"2.1\" fill=\"currentColor\" stroke=\"none\"/><circle cx=\"15.5\" cy=\"12\" r=\"2.1\" fill=\"currentColor\" stroke=\"none\"/><circle cx=\"8\" cy=\"17\" r=\"2.1\" fill=\"currentColor\" stroke=\"none\"/></svg>"
        }
        "rooms" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"><rect x=\"3.5\" y=\"4\" width=\"17\" height=\"6.2\" rx=\"2.5\"/><rect x=\"3.5\" y=\"13.8\" width=\"17\" height=\"6.2\" rx=\"2.5\"/><path d=\"M7 7.1h.01M7 16.9h.01\"/></svg>"
        }
        "models" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linejoin=\"round\"><path d=\"M12 3 20 7.4v9.2L12 21l-8-4.4V7.4Z\"/><path d=\"m4.5 7.6 7.5 4.2 7.5-4.2M12 11.8V21\"/></svg>"
        }
        "history" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M3.5 12a8.5 8.5 0 1 0 2.6-6.1\"/><path d=\"M3.5 4.4v4.6h4.6M12 7.5V12l3 2\"/></svg>"
        }
        "prompt" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"><path d=\"M5 6.5h14M5 11h11M5 15.5h8\"/></svg>"
        }
        "spark" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linejoin=\"round\"><path d=\"M12 3.5 14 10l6.5 2-6.5 2-2 6.5-2-6.5-6.5-2 6.5-2Z\"/></svg>"
        }
        "stats" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M4 20V10M10 20V4M16 20v-7M22 20H2\"/></svg>"
        }
        "chart" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M3.5 17.5 9 11l4 3.5 7.5-8\"/><path d=\"M15 6.5h5.5V12\"/></svg>"
        }
        "help" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M9.4 9.2a2.8 2.8 0 1 1 4.3 2.4c-.9.6-1.7 1.1-1.7 2.2M12 17.2h.01\"/></svg>"
        }
        "search" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"><circle cx=\"10.5\" cy=\"10.5\" r=\"6\"/><path d=\"m15 15 4.5 4.5\"/></svg>"
        }
        "check" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"m5 12.5 4.4 4.3L19 7\"/></svg>"
        }
        "warn" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M12 3.8 21 19.5H3Z\"/><path d=\"M12 9.5v4.5M12 16.8h.01\"/></svg>"
        }
        "info" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 11v5M12 8h.01\"/></svg>"
        }
        "book" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M4 5.5c2.8-.8 5.4-.5 8 1 2.6-1.5 5.2-1.8 8-1V18c-2.8-.8-5.4-.5-8 1-2.6-1.5-5.2-1.8-8-1Z\"/><path d=\"M12 6.5V19\"/></svg>"
        }
        "puzzle" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linejoin=\"round\"><path d=\"M10 4.5a2 2 0 1 1 4 0V6h3.5a1.5 1.5 0 0 1 1.5 1.5V11h-1.5a2 2 0 1 0 0 4H19v3.5a1.5 1.5 0 0 1-1.5 1.5H14v-1.5a2 2 0 1 0-4 0V20H6.5A1.5 1.5 0 0 1 5 18.5V15h1.5a2 2 0 1 0 0-4H5V7.5A1.5 1.5 0 0 1 6.5 6H10Z\"/></svg>"
        }
        "clock" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 7.5V12l3 2\"/></svg>"
        }
        "layers" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"m12 3.5 8.5 4.5L12 12.5 3.5 8Z\"/><path d=\"m3.5 12 8.5 4.5 8.5-4.5M3.5 16l8.5 4.5 8.5-4.5\"/></svg>"
        }
        "shield" => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"M12 3.5 19.5 6v5.4c0 4.4-3 8-7.5 9.1-4.5-1.1-7.5-4.7-7.5-9.1V6Z\"/><path d=\"m9 12 2.2 2.2L15.2 10\"/></svg>"
        }
        _ => {
            "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.9\" stroke-linecap=\"round\"><circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 11v5M12 8h.01\"/></svg>"
        }
    }
}

/// 品牌图形渐变定义（页面内放一次）。
pub fn brand_defs() -> &'static str {
    r##"<svg width="0" height="0" style="position:absolute;left:-999px" aria-hidden="true"><defs>
    <linearGradient id="zwbg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#2b3036"/><stop offset=".55" stop-color="#181b20"/><stop offset="1" stop-color="#0a0c10"/></linearGradient>
    <radialGradient id="zwglow" cx=".78" cy=".12" r=".72"><stop offset="0" stop-color="#34D399" stop-opacity=".24"/><stop offset="1" stop-color="#34D399" stop-opacity="0"/></radialGradient>
    <linearGradient id="zwseed" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="#0a9c70"/><stop offset="1" stop-color="#6ee7b7"/></linearGradient>
    </defs></svg>"##
}

/// 知微品牌磁贴（翡翠明眸 / 双叶嫩芽，统一于 WebUI 的「翡翠明眸」标志）。
pub fn brand_tile(class: &str) -> String {
    format!(
        r##"<svg class="{class}" viewBox="0 0 64 64" aria-hidden="true"><rect width="64" height="64" rx="16" fill="url(#zwbg)"/><rect width="64" height="64" rx="16" fill="url(#zwglow)"/><path d="M15.2 34.2C19.8 24.8 25.5 21 32 21C38.5 21 44.2 24.8 48.8 34.2C44.2 42.4 38.5 45.6 32 45.6C25.5 45.6 19.8 42.4 15.2 34.2Z" fill="none" stroke="#F8FAF9" stroke-width="4.2" stroke-linejoin="round"/><circle cx="32" cy="33.3" r="6.2" fill="url(#zwseed)"/><path d="M34.2 21C35.6 16.9 38.6 14.6 42.6 14.3C42.5 18.2 40 20.9 36.2 21.7Z" fill="url(#zwseed)"/><path d="M29.8 21C28.4 17.2 25.7 15 22.2 14.7C22.3 18.3 24.5 20.8 27.9 21.6Z" fill="url(#zwseed)" opacity=".82"/><rect x=".5" y=".5" width="63" height="63" rx="15.5" fill="none" stroke="#FFFFFF" stroke-opacity=".16"/></svg>"##,
        class = class
    )
}
