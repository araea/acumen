#!/usr/bin/env python3
"""Draw 知微 (初芽) icons, then sync HTML and manifest URLs with the output.

Run `python scripts/make-icons.py` after artwork changes or add --check to
verify. Only regenerating assets requires rsvg-convert (Termux: pkg install
librsvg). --out DIR exports the images alone, leaving the console untouched.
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
GRADIENT = (
    '<defs><linearGradient id="acumen-bg" x2="1" y2="1">'
    '<stop stop-color="#5E6A79"/><stop offset=".52" stop-color="#3C4652"/>'
    '<stop offset="1" stop-color="#222830"/></linearGradient></defs>'
)
# One silhouette with two eye cutouts, so it works in a single ink, too.
BUBBLE = (
    "M9 34C9 22 18 17 30 17H34C47 17 55 23 55 34C55 42 50 48 43 50"
    "L42 55C41.6 57.5 39.6 57.9 37.5 56.2L30 51C17 51 9 45 9 34Z"
    "M24 27a4 4 0 0 0-4 4v4a4 4 0 0 0 8 0v-4a4 4 0 0 0-4-4Z"
    "M40 27a4 4 0 0 0-4 4v4a4 4 0 0 0 8 0v-4a4 4 0 0 0-4-4Z"
)
LEAF = "M28 14C29 7 35.8 4 41.3 5.5C42.5 5.8 42.5 6.8 42 8C40 13 35 15 28 14Z"
# The favicon uses the pixel grid directly. Keep the 2 × 3 eyes apart
# and a one-pixel gap under the sprout even in a 16px browser tab.
SMALL = (
    '<g transform="scale(4)"><path fill="#FFFEFF" d="M2 8.75C2 6 4.25 4.75 7.25 4.5'
    'C10.5 4.25 13.75 5 13.75 8C14 10 13 11.5 11.25 12.25L11 13.5'
    'C10.95 14.375 10.25 14.475 9.75 14.05L8 13C4.75 13.25 2.25 12 2 8.75Z"'
    ' fill-rule="evenodd"/>'
    '<rect x="5" y="7" width="2" height="3" rx="1" fill="#3F4853"/>'
    '<rect x="9" y="6" width="2" height="3" rx="1" fill="#3F4853"/>'
    '<path fill="#8FDFC7" d="M6.25 3.5C6.375 1.5 7.75.75 10 1C10.5 1 10.625 1.375 10.5 1.75'
    'C9.75 3 8.5 3.75 6.25 3.5Z"/></g>'
)


# 旋转 -7° 后标记的包围盒中心约在 (32.25, 30.25)，最远点（芽尖）到中心 28.08。
# 把包围盒中心对齐画布中心，并按用途留足安全区：Android 自适应图标只保证中央
# 约 61%（半径 30.5%）可见，所以 maskable/monochrome 用 0.68；普通图标留 15% 边。
MARK_CENTER = (32.25, 30.25)
MARK_SCALES = {"any": 0.86, "maskable": 0.68, "monochrome": 0.68, "apple": 0.82}


def mark_transform(purpose):
    scale = MARK_SCALES.get(purpose, 0.86)
    tx = 32 - scale * MARK_CENTER[0]
    ty = 32 - scale * MARK_CENTER[1]
    return f"translate({tx:.2f} {ty:.2f}) scale({scale})"


def drawing(purpose="any"):
    mono = purpose == "monochrome"
    radius = 15 if purpose in ("any", "favicon") else 0
    tile = "" if mono else GRADIENT + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>'
    if purpose == "favicon":
        return tile + SMALL
    face, sprout = ("#000", "#000") if mono else ("#F8F3E7", "#9FE4CC")
    return (
        tile + f'<g transform="{mark_transform(purpose)} rotate(-7 32 32)">'
        f'<path fill="{face}" fill-rule="evenodd" d="{BUBBLE}"/>'
        f'<path fill="{sprout}" d="{LEAF}"/></g>'
    )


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
        ("memory", "search", "#DCEBE3", "#1C5A48"),
        ("installed", "grid", "#E1E3E7", "#25282C"),
        ("help", "book", "#F5EBD2", "#6B4A11"),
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
    # Chromium can skip fetching changed PWA icons unless the URL changes.
    def versioned(url):
        name = url.split("?")[0]
        digest = hashlib.sha256(files[name]).hexdigest()[:10]
        return f"{name}?v={digest}"

    manifest = json.loads((OUT / "manifest.webmanifest").read_text(encoding="utf-8"))
    for item in (manifest, *manifest.get("shortcuts", [])):
        for icon in item.get("icons", []):
            icon["src"] = versioned(icon["src"])
    files["manifest.webmanifest"] = (json.dumps(manifest, ensure_ascii=False, indent=2) + "\n").encode()

    html = (OUT / "index.html").read_text(encoding="utf-8")
    html = re.sub(r'(<link rel="(?:icon|apple-touch-icon|mask-icon)" href=")([^"]+)"',
                  lambda m: m[1] + versioned(m[2]) + '"', html)
    symbol = f'<symbol id="i-logo" {VIEWBOX}>{drawing()}</symbol>'
    html, replaced = re.subn(r'<symbol id="i-logo".*?</symbol>', symbol, html)
    if replaced != 1:
        raise SystemExit("Expected one inline i-logo symbol in index.html")
    files["index.html"] = html.encode()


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
