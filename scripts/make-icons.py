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
# shadcn/ui Zinc 950 深色底板 + 单一翡翠信号色
GRADIENT = (
    '<defs><linearGradient id="acumen-bg" x2="1" y2="1">'
    '<stop stop-color="#3F3F46"/><stop offset=".48" stop-color="#18181B"/>'
    '<stop offset="1" stop-color="#09090B"/></linearGradient></defs>'
)
LEAF_LEFT = "M30 48C30 37 24 27 14 20C13 33 19 44 30 48Z"
LEAF_RIGHT = "M34 48C34 35 40 24 51 17C52 31 45 43 34 48Z"
STEM = "M32 47V55"
# 16px 像素版：保留两片叶子与中轴，不依赖细线。
SMALL = (
    '<g transform="scale(4)">'
    '<path fill="#FFFFFF" d="M7.4 12.2C7.5 9.2 6 6.8 3.2 5.2C3 8.5 4.6 11.2 7.4 12.2Z"/>'
    '<path fill="#34D399" d="M8.6 12.2C8.6 8.9 10.3 6.4 12.9 4.8C13.2 8.1 11.4 11.1 8.6 12.2Z"/>'
    '<rect x="7.6" y="12" width="1.4" height="2.6" rx=".7" fill="#A1A1AA"/>'
    '</g>'
)


def drawing(purpose="any"):
    mono = purpose == "monochrome"
    radius = 15 if purpose in ("any", "favicon") else 0
    tile = "" if mono else GRADIENT + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>'
    if not mono:
        tile = tile.replace(f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>', f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>')
    if purpose == "favicon":
        return tile + SMALL
    if mono:
        left, right, stem = "#000", "#000", "#000"
    else:
        left, right, stem = "#FAFAFA", "#34D399", "#A1A1AA"
    scale = 0.68 if purpose in ("maskable", "monochrome") else 0.82 if purpose == "apple" else 0.86
    tx = 32 - scale * 32
    ty = 32 - scale * 32 - 1
    mark = (
        f'<g transform="translate({tx:.2f} {ty:.2f}) scale({scale})">'
        f'<path fill="{left}" d="{LEAF_LEFT}"/>'
        f'<path fill="{right}" d="{LEAF_RIGHT}"/>'
        f'<path d="{STEM}" fill="none" stroke="{stem}" stroke-width="2.4" stroke-linecap="round"/>'
        '</g>'
    )
    if purpose not in ("monochrome",) and not mono:
        mark += f'<rect x=".5" y=".5" width="63" height="63" rx="{max(radius - 0.5, 0)}" fill="none" stroke="#FFFFFF" stroke-opacity=".14"/>'
    return tile + mark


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
        ("memory", "search", "#ECFDF5", "#047857"),
        ("installed", "grid", "#F4F4F5", "#18181B"),
        ("help", "book", "#FEFCE8", "#A16207"),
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
