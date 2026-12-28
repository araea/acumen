#!/usr/bin/env python3
"""Draw the 知微 (Acumen · 明眸微芽) icon family, then sync HTML and manifest URLs.

Lumen 澄明 version: the icon is the console's signal color taken at full strength —
a deep emerald tile (#007650, the default Lumen accent) carrying a paper-white eye,
a mint seed-pupil and a two-leaf sprout.  No gradients, glows or sparkles: the same
flat, calm geometry works as a 16 px tab icon, a maskable launcher icon, a monochrome
themed icon and the in-app sprite symbol.

Run `python scripts/make-icons.py` after artwork changes or add --check to verify.
Only regenerating assets requires rsvg-convert (Termux: pkg install librsvg).
--out DIR exports the images alone, leaving the console untouched.
"""
import argparse
import hashlib
import json
import re
import shutil
import subprocess
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "res/console"
VIEWBOX = 'viewBox="0 0 64 64"'

# Lumen 澄明默认牌面：晨白纸面 + 翡翠信号色。图标以强调色为底、纸白为形、薄荷为瞳，
# 与界面主按钮/开关/在线状态共用同一组令牌色，不再是独立的深蓝渐变插画。
BG = "#007650"
INK = "#F7FEFA"
MINT = "#A7F3D0"
RIM = 0.14

# 杏仁形明眸（上睑略高、下睑饱满）+ 瞳孔中的种子 + 右上方双叶嫩芽。
EYE = (
    "M13.1 33.7C17.7 25.5 24.1 21.2 32 21.2C39.9 21.2 46.3 25.5 50.9 33.7"
    "C46.3 41.9 39.9 46.1 32 46.1C24.1 46.1 17.7 41.9 13.1 33.7Z"
)
LEAF = "M34.4 21.5C34.8 16.9 38.2 13.4 43.4 12.7C42.9 17.6 39.8 21 34.4 21.5Z"
LEAF_SMALL = "M34.9 22.2C33.6 18.9 34 15.8 36.1 13.1C38 16 37.8 19.8 34.9 22.2Z"
PUPIL = (32, 33.4, 6.3)

# 16 px tab icon: same composition redrawn on the 16-unit pixel grid (scaled 4x into 64)
# so the eyelid stroke, seed and sprout stay crisp at one CSS pixel.
PIXEL = (
    '<g transform="scale(4)">'
    '<path d="M2.5 8.15C4.3 5.85 6.1 4.75 8 4.75C9.9 4.75 11.7 5.85 13.5 8.15'
    'C11.7 10.3 9.9 11.3 8 11.3C6.1 11.3 4.3 10.3 2.5 8.15Z" '
    'fill="none" stroke="#F7FEFA" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>'
    f'<circle cx="8" cy="8.1" r="1.6" fill="{MINT}"/>'
    f'<path d="M8.65 5.2C8.85 3.6 9.95 2.65 11.7 2.45C11.5 4.05 10.45 5.05 8.65 5.2Z" fill="{MINT}"/>'
    '</g>'
)


def mark(ink, mint, scale):
    cx, cy, r = PUPIL
    return (
        f'<g transform="translate(32 32) scale({scale:.4f}) translate(-32 -32)">'
        f'<path d="{EYE}" fill="none" stroke="{ink}" stroke-width="4.1" stroke-linecap="round" stroke-linejoin="round"/>'
        f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="{mint}"/>'
        f'<path d="{LEAF}" fill="{mint}"/>'
        f'<path d="{LEAF_SMALL}" fill="{mint}"/>'
        '</g>'
    )


def rim(radius):
    return (
        f'<rect x=".5" y=".5" width="63" height="63" rx="{max(radius - 0.5, 0)}" fill="none" '
        f'stroke="#FFFFFF" stroke-opacity="{RIM}"/>'
    )


def drawing(purpose="any"):
    """purpose: any | favicon | maskable | monochrome | apple"""
    if purpose == "favicon":
        return (
            f'<g transform="scale(4)"><rect width="16" height="16" rx="3.5" fill="{BG}"/></g>'
            + PIXEL
            + f'<g transform="scale(4)"><rect x=".125" y=".125" width="15.75" height="15.75" rx="3.375" '
              f'fill="none" stroke="#FFFFFF" stroke-opacity="{RIM}"/></g>'
        )
    if purpose == "monochrome":
        # Android themed icons tint the alpha channel; solid black shapes only.
        return mark("#000", "#000", 0.86)
    if purpose == "maskable":
        return f'<rect width="64" height="64" fill="{BG}"/>' + mark(INK, MINT, 0.86)
    if purpose == "apple":
        # iOS applies its own corner mask; fill the square and keep breathing room.
        return f'<rect width="64" height="64" fill="{BG}"/>' + mark(INK, MINT, 0.94)
    return f'<rect width="64" height="64" rx="15" fill="{BG}"/>' + mark(INK, MINT, 1.0) + rim(15)


def vector(purpose):
    return f'<svg xmlns="http://www.w3.org/2000/svg" {VIEWBOX}>{drawing(purpose)}</svg>\n'.encode()


def png(source, size):
    return subprocess.check_output(["rsvg-convert", "-w", str(size), "-h", str(size)], input=source)


def outputs():
    if not shutil.which("rsvg-convert"):
        raise SystemExit("rsvg-convert required (Termux: pkg install librsvg)")
    files = {}
    for name, purpose, sizes in (
        ("icon", "any", (32, 192, 512)),
        ("icon-maskable", "maskable", (192, 512)),
        ("icon-monochrome", "monochrome", (512,)),
        ("apple-touch-icon", "apple", (180,)),
        ("icon", "favicon", (16,)),
    ):
        source = vector(purpose)
        if purpose not in ("apple", "favicon"):
            files[f"{name}.svg"] = source
        for size in sizes:
            filename = f"{name}.png" if purpose == "apple" else f"{name}-{size}.png"
            files[filename] = png(source, size)
    # Keep launcher actions recognizable by sharing the console's symbols.
    html = (OUT / "index.html").read_text(encoding="utf-8")
    for name, symbol, bg, ink in (
        ("memory", "search", "#E0F7EA", "#006443"),
        ("installed", "grid", "#EEEEEA", "#17181B"),
        ("help", "book", "#FBF1DF", "#8A4B03"),
    ):
        body = re.search(fr'<symbol id="i-{symbol}"[^>]*>(.*?)</symbol>', html).group(1)
        source = (
            '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36">'
            f'<circle cx="18" cy="18" r="18" fill="{bg}"/>'
            f'<g transform="translate(6 6)" stroke="{ink}" fill="none" stroke-width="2.35" '
            f'stroke-linecap="round" stroke-linejoin="round">{body}</g></svg>'
        )
        files[f"shortcut-{name}.png"] = png(source.encode(), 192)
    return files


def sync_references(files):
    # Chromium/PWA shells cache icons and manifests aggressively: version every URL by content hash.
    def versioned(url, data):
        name = url.split("?")[0]
        return f"{name}?v={hashlib.sha256(data).hexdigest()[:10]}"

    manifest = json.loads((OUT / "manifest.webmanifest").read_text(encoding="utf-8"))
    for item in (manifest, *manifest.get("shortcuts", [])):
        for icon in item.get("icons", []):
            icon["src"] = versioned(icon["src"], files[icon["src"].split("?")[0]])
    manifest_bytes = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode()
    files["manifest.webmanifest"] = manifest_bytes
    manifest_url = versioned("manifest.webmanifest", manifest_bytes)

    html = (OUT / "index.html").read_text(encoding="utf-8")
    html = re.sub(r'(<link rel="(?:icon|apple-touch-icon|mask-icon)" href=")([^"]+)"',
                  lambda m: m[1] + versioned(m[2], files[m[2].split("?")[0]]) + '"', html)
    html = re.sub(r'(<link rel="manifest" href=")[^"]+"',
                  lambda m: m[1] + manifest_url + '"', html)
    html = re.sub(r'(<link rel="mask-icon" href="[^"]+" color=")[^"]+"', r'\g<1>' + BG + '"', html)
    symbol = f'<symbol id="i-logo" {VIEWBOX}>{drawing()}</symbol>'
    html, replaced = re.subn(r'<symbol id="i-logo".*?</symbol>', lambda m: symbol, html)
    if replaced != 1:
        raise SystemExit("Expected one inline i-logo symbol in index.html")
    files["index.html"] = html.encode()

    # 同一份标志同步到源 sprite 与宿主兜底页：三处不再各写一份、永不漂移。
    sprite_path = OUT.parent / "console-src/sprite.html"
    sprite = sprite_path.read_text(encoding="utf-8")
    sprite, n = re.subn(r'<symbol id="i-logo".*?</symbol>', lambda m: symbol, sprite, flags=re.S)
    if n != 1:
        raise SystemExit("Expected one inline i-logo symbol in sprite.html")
    files["../console-src/sprite.html"] = sprite.encode()
    mod_path = OUT.parents[1] / "crates/host/src/console/mod.rs"
    mod = mod_path.read_text(encoding="utf-8")
    logo = f'<svg class="logo" xmlns="http://www.w3.org/2000/svg" {VIEWBOX}>{drawing()}</svg>'
    mod, n = re.subn(r'<svg class="logo".*?</svg>', lambda m: logo, mod, count=1, flags=re.S)
    if n != 1:
        raise SystemExit("Expected one fallback logo in host console/mod.rs")
    files["../../crates/host/src/console/mod.rs"] = mod.encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--out", type=Path, help="Export images only")
    args = parser.parse_args()
    dest = args.out or OUT
    files = outputs()
    if not args.out:
        sync_references(files)
    if args.check:
        bad = [name for name, data in files.items() if not (dest / name).is_file() or (dest / name).read_bytes() != data]
        print({"ok": not bad, "checked": len(files), "mismatch": bad})
        return int(bool(bad))
    dest.mkdir(parents=True, exist_ok=True)
    for name, data in files.items():
        path = dest / name
        if not path.exists() or path.read_bytes() != data:
            path.write_bytes(data)
            print(name, len(data))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
