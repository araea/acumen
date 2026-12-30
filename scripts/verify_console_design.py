#!/usr/bin/env python3
"""设计系统与项目信息层可验证检查（Lumen 2027 / v13）。

检查：
1. 语义令牌完整（颜色、状态层、层级、密度、焦点、动效、降级透明度）。
2. 默认浅色/深色主题的正文、强调色、状态色对比度达到 WCAG AA 基线。
3. 组件样式确实消费语义令牌，而不是另起一套硬编码。
4. 构建产物体积预算；README 不罗列插件超链接（最多保留一个示例）。
5. 安装脚本默认核心模式并暴露批量安装/卸载入口。
"""
from __future__ import annotations

import gzip
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOKENS = ROOT / "res/console-src/styles/tokens.css"
STYLES = ROOT / "res/console-src/styles"
OUT = ROOT / "res/console"
README = ROOT / "README.md"
INSTALL = ROOT / "install.sh"

checks: list[dict] = []


def check(name: str, ok: bool, detail: object = "") -> None:
    checks.append({"name": name, "ok": bool(ok), "detail": str(detail)[:300]})


def parse_blocks(text: str):
    c = {k: v for k, v in re.findall(r"(--[\w-]+)\s*:\s*(#[0-9a-fA-F]{6})", text)}
    return c


def lum(hex_color: str) -> float:
    h = hex_color.lstrip("#")
    rgb = [int(h[i : i + 2], 16) / 255 for i in (0, 2, 4)]
    lin = [v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4 for v in rgb]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def contrast(a: str, b: str) -> float:
    la, lb = lum(a), lum(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def main() -> int:
    tokens = TOKENS.read_text(encoding="utf-8")
    all_css = "\n".join(p.read_text(encoding="utf-8") for p in sorted(STYLES.glob("*.css")))

    # 1) 令牌完整
    required = [
        "--bg", "--surface", "--ink", "--accent", "--accent-ink", "--line",
        "--state-hover", "--state-press", "--state-drag",
        "--elev-1", "--elev-2", "--elev-3",
        "--control-h", "--control-h-sm", "--focus-ring", "--focus-ring-color",
        "--scrim", "--scrim-soft", "--lightbox-bg", "--lightbox-ink",
        "--switch-thumb", "--seed-ink", "--toast-ok-ink", "--toast-err-ink",
        "--ease-emphasized", "--ease-expressive", "--dur-fast",
    ]
    missing = [t for t in required if t not in tokens]
    check("tokens_complete", not missing, missing)

    # 默认主题对比度（从 tokens.css 中解析第一个 :root 与 [data-theme="dark"] 块）
    blocks: dict[str, dict[str, str]] = {}
    for label, selector in (("light", ":root {"), ("dark", '[data-theme="dark"] {')):
        idx = tokens.find(selector)
        if idx < 0:
            blocks[label] = {}
            continue
        end = tokens.find("\n}", idx)
        blocks[label] = parse_blocks(tokens[idx:end])
    pairs = [
        ("--ink", "--bg", 7.0, "body"),
        ("--ink-2", "--surface", 4.5, "secondary"),
        ("--ink-3", "--surface", 4.5, "tertiary"),
        ("--accent", "--bg", 4.5, "accent-on-canvas"),
        ("--accent-ink", "--accent", 4.5, "accent-ink"),
        ("--err-soft-ink", "--err-soft", 4.5, "error-soft"),
        ("--warn-soft-ink", "--warn-soft", 4.5, "warn-soft"),
        ("--ok-soft-ink", "--ok-soft", 4.5, "ok-soft"),
        ("--info-soft-ink", "--info-soft", 4.5, "info-soft"),
        ("--inverse-ink", "--inverse", 7.0, "inverse"),
    ]
    for theme in ("light", "dark"):
        b = blocks.get(theme, {})
        bad = []
        for fg, bg, minimum, name in pairs:
            if fg not in b or bg not in b:
                bad.append(f"{name}:missing")
                continue
            ratio = contrast(b[fg], b[bg])
            if ratio < minimum:
                bad.append(f"{name}:{ratio:.2f}<{minimum}")
        check(f"contrast_{theme}", not bad, bad)

    # 3) 组件消费语义令牌
    for token, style_file in [
        ("--control-h", "components.css"),
        ("--ease-emphasized", "components.css"),
        ("--state-layer", "components.css"),
        ("--scrim", "overlay.css"),
        ("--switch-thumb", "components.css"),
        ("--live-dot", "pages.css"),
        ("--seed-ink", "pages.css"),
    ]:
        text = (STYLES / style_file).read_text(encoding="utf-8")
        check(f"token_used_{token}", f"var({token})" in text, token)

    # 无障碍与降级契约存在
    check("reduced_transparency", "prefers-reduced-transparency" in all_css)
    check("forced_colors", "forced-colors: active" in all_css)
    check("reduced_motion", "prefers-reduced-motion" in all_css)

    # 4) 构建产物预算（先运行 node scripts/build_console.mjs）
    budgets = {"console.css": (140_000, 40_000), "app.js": (480_000, 150_000), "theme.js": (15_000, 6_000)}
    for name, (raw_max, gz_max) in budgets.items():
        p = OUT / name
        if not p.is_file():
            check(f"bundle_{name}", False, "missing build output")
            continue
        raw = p.stat().st_size
        gz = len(gzip.compress(p.read_bytes(), compresslevel=9))
        check(f"bundle_{name}", raw <= raw_max and gz <= gz_max, {"raw": raw, "gzip": gz, "budget": [raw_max, gz_max]})

    # 5) 项目信息层：README 最多一个插件链接
    readme = README.read_text(encoding="utf-8")
    links = re.findall(r"\]\((crates/plugins/[^)]+)\)", readme)
    check("readme_plugin_links_max_one", len(links) <= 1, links)
    check("readme_code_first", "代码结构" in readme and len(readme.splitlines()) <= 40, len(readme.splitlines()))

    # 6) 安装契约：默认核心、--with-plugins 与批量卸载入口
    install = INSTALL.read_text(encoding="utf-8")
    check("installer_core_default", 'WITH_PLUGINS="${ACUMEN_WITH_PLUGINS:-0}"' in install)
    check("installer_with_plugins_flag", "--with-plugins" in install)
    check("installer_batch_entry", "remove --batch" in install and "install --batch" in install)

    passed = sum(1 for c in checks if c["ok"])
    total = len(checks)
    for c in checks:
        if not c["ok"]:
            print("FAIL", c["name"], c["detail"])
    print(f"design checks: {passed}/{total}")
    return 0 if passed == total else 1


if __name__ == "__main__":
    sys.exit(main())
