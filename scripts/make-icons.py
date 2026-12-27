#!/usr/bin/env python3
"""Draw the 知微 (Acumen · 明眸微芽) icon family, then sync HTML and manifest URLs.

The mark is a calm lens with an emerald seed and a small sprout.  The lens keeps the
original insight cue while the seed gives the console one unmistakable signal color.
Its geometry is intentionally simple so it stays legible in a 16 px favicon, a PWA
launcher icon, and the responsive navigation rail.  Run `python scripts/make-icons.py`
after artwork changes or add --check to verify.  Only regenerating assets requires
rsvg-convert (Termux: pkg install librsvg).  --out DIR exports the images alone,
leaving the console untouched.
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

# shadcn/ui Zinc tile + single emerald signal (matches console --primary / --signal).
GRADIENT = (
    '<defs>'
    '<linearGradient id="acumen-bg" x1="0" y1="0" x2="1" y2="1">'
    '<stop stop-color="#27272A"/><stop offset=".55" stop-color="#18181B"/>'
    '<stop offset="1" stop-color="#09090B"/></linearGradient>'
    '<radialGradient id="acumen-glow" cx=".78" cy=".12" r=".72">'
    '<stop stop-color="#34D399" stop-opacity=".28"/>'
    '<stop offset="1" stop-color="#34D399" stop-opacity="0"/></radialGradient>'
    '<linearGradient id="acumen-seed" x1="0" y1="1" x2="1" y2="0">'
    '<stop stop-color="#10B981"/><stop offset="1" stop-color="#6EE7B7"/></linearGradient>'
    '</defs>'
)
EYE = (
    'M15.2 34.2C19.8 24.8 25.5 21 32 21C38.5 21 44.2 24.8 48.8 34.2'
    'C44.2 42.4 38.5 45.6 32 45.6C25.5 45.6 19.8 42.4 15.2 34.2Z'
)
# Two leaves sprouting from the upper lid: the first path keeps the M34.2 21
# origin used by brand checks, the second adds the expressive 初芽 silhouette.
LEAF = 'M34.2 21C34.5 16.8 37.6 13.9 42.7 13.1C42.1 17.5 39.4 20.6 34.2 21Z'
LEAF_SMALL = 'M34.8 22C33.8 19 34.2 16.1 36 13.5C37.9 16 38 19.1 34.8 22Z'
SEED_HI = 'M27.6 31.2C28.8 29.6 30.8 29 32.8 29.4'

# Dedicated 16px pixel-grid mark (drawn on a 16-unit grid, scaled 4× into 64).
PIXEL = (
    '<g transform="scale(4)">'
    '<path d="M2.25 8Q4.5 4.2 8 4.2Q11.5 4.2 13.75 8Q11.5 11.8 8 11.8Q4.5 11.8 2.25 8Z" '
    'fill="none" stroke="#FAFAFA" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>'
    '<circle cx="8" cy="8" r="2.2" fill="#34D399"/>'
    '<path d="M8.6 5.7Q9 3.6 11.3 2.9Q11 5.1 8.6 5.7Z" fill="#6EE7B7"/>'
    '<path d="M8.9 5.8Q10.3 4.4 12.1 4.6Q11.1 6 8.9 5.8Z" fill="#34D399"/>'
    '</g>'
)

def drawing(purpose="any"):
    mono = purpose == "monochrome"
    radius = 15 if purpose in ("any", "favicon") else 0
    if purpose == "favicon":
        tile = (
            f'<rect width="64" height="64" rx="{radius}" fill="#18181B"/>'
            f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
        )
        rim = f'<rect x=".5" y=".5" width="63" height="63" rx="{radius - 0.5}" fill="none" stroke="#FFFFFF" stroke-opacity=".14"/>'
        return GRADIENT + tile + PIXEL + rim
    if mono:
        tile = ""
    else:
        tile = (
            GRADIENT
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>'
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
        )
    ink = "#000" if mono else "#FAFAFA"
    seed = "#000" if mono else "url(#acumen-seed)"
    # Optical scale per purpose: the mark no longer fills the whole tile; maskable/monochrome
    # stay comfortably inside the 80% safe circle and Apple touch keeps a little breathing room.
    scale = 0.86 if purpose in ("maskable", "monochrome") else 0.94 if purpose == "apple" else 1.0
    hi = "" if mono else f'<path d="{SEED_HI}" fill="none" stroke="#ECFDF5" stroke-width="1.35" stroke-linecap="round" opacity=".55"/>'
    mark = (
        f'<g transform="translate(32 32) scale({scale:.4f}) translate(-32 -32)">'
        f'<path d="{EYE}" fill="none" stroke="{ink}" stroke-width="4.1" stroke-linecap="round" stroke-linejoin="round"/>'
        f'<circle cx="32" cy="33.8" r="6.2" fill="{seed}"/>'
        f'<path d="{LEAF}" fill="{seed}"/>'
        f'<path d="{LEAF_SMALL}" fill="{seed}"/>'
        f'{hi}'
        '</g>'
    )
    if not mono:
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
    html = html.replace('rel="mask-icon"', 'rel="mask-icon"')
    html = re.sub(r'(<link rel="mask-icon" href="[^"]+" color=")[^"]+"', r'\1#18181b"', html)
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
