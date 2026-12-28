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

# Acumen aperture mark.  The ink tile keeps the mark readable on launcher surfaces,
# while the emerald aperture and two leaves carry the product's insight/growth cue.
# The drawing is intentionally shared by the in-app sprite, PWA icons and favicon.
GRADIENT = (
    '<defs>'
    '<linearGradient id="acumen-bg" x1="0" y1="0" x2="1" y2="1">'
    '<stop stop-color="#273443"/><stop offset=".52" stop-color="#16232d"/>'
    '<stop offset="1" stop-color="#0a1118"/></linearGradient>'
    '<radialGradient id="acumen-glow" cx=".79" cy=".12" r=".76">'
    '<stop stop-color="#5eead4" stop-opacity=".34"/>'
    '<stop offset=".48" stop-color="#34d399" stop-opacity=".11"/>'
    '<stop offset="1" stop-color="#34d399" stop-opacity="0"/></radialGradient>'
    '<radialGradient id="acumen-halo" cx=".5" cy=".57" r=".34">'
    '<stop stop-color="#6ee7b7" stop-opacity=".24"/><stop offset="1" stop-color="#6ee7b7" stop-opacity="0"/>'
    '</radialGradient>'
    '<linearGradient id="acumen-seed" x1="0" y1="1" x2="1" y2="0">'
    '<stop stop-color="#10b981"/><stop offset=".56" stop-color="#34d399"/><stop offset="1" stop-color="#a7f3d0"/></linearGradient>'
    '</defs>'
)
EYE = (
    'M13.1 33.7C17.7 25.5 24.1 21.2 32 21.2C39.9 21.2 46.3 25.5 50.9 33.7'
    'C46.3 41.9 39.9 46.1 32 46.1C24.1 46.1 17.7 41.9 13.1 33.7Z'
)
# Two leaves sprouting from the upper lid.  Their shared stem makes the symbol
# read as one mark at launcher size, while the second leaf adds a small expressive
# asymmetry at navigation size.
LEAF = 'M34.4 21.5C34.8 16.9 38.2 13.4 43.4 12.7C42.9 17.6 39.8 21 34.4 21.5Z'
LEAF_SMALL = 'M34.9 22.2C33.6 18.9 34 15.8 36.1 13.1C38 16 37.8 19.8 34.9 22.2Z'
SEED_HI = 'M27.4 31.1C29.2 29.4 31 29 32.8 29.6'
SEED_GLINT = 'M35.9 31.8l.45 1.15 1.15.45-1.15.45-.45 1.15-.45-1.15-1.15-.45 1.15-.45Z'

# Dedicated 16px pixel-grid mark (drawn on a 16-unit grid, scaled 4× into 64).
PIXEL = (
    '<g transform="scale(4)">'
    '<path d="M2.25 8Q4.45 4.25 8 4.25Q11.55 4.25 13.75 8Q11.55 11.75 8 11.75Q4.45 11.75 2.25 8Z" '
    'fill="none" stroke="#f8fafc" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round"/>'
    '<circle cx="8" cy="8.2" r="2.25" fill="#34d399"/>'
    '<path d="M8.6 5.75Q9 3.5 11.35 2.8Q11 5.15 8.6 5.75Z" fill="#a7f3d0"/>'
    '<path d="M8.9 5.85Q10.35 4.35 12.2 4.55Q11.05 6.05 8.9 5.85Z" fill="#34d399"/>'
    '<path d="m9.55 8.2.45.45m-.45 0 .45-.45" stroke="#ecfdf5" stroke-width=".42" stroke-linecap="round"/>'
    '</g>'
)

def drawing(purpose="any"):
    mono = purpose == "monochrome"
    radius = 15 if purpose in ("any", "favicon") else 0
    if purpose == "favicon":
        tile = (f'<rect width="64" height="64" rx="{radius}" fill="#16232d"/>'
                f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>')
        rim = f'<rect x=".5" y=".5" width="63" height="63" rx="{radius - 0.5}" fill="none" stroke="#FFFFFF" stroke-opacity=".14"/>'
        return GRADIENT + tile + PIXEL + rim
    if mono:
        tile = ""
    else:
        tile = (
            GRADIENT
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>'
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-halo)"/>'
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
        f'<circle cx="32" cy="33.8" r="10.1" fill="url(#acumen-halo)"/>'
        f'<circle cx="32" cy="33.8" r="6.25" fill="{seed}"/>'
        f'<path d="{LEAF}" fill="{seed}"/>'
        f'<path d="{LEAF_SMALL}" fill="{seed}"/>'
        f'{hi}'
        + ('' if mono else f'<path d="{SEED_GLINT}" fill="#ecfdf5" opacity=".72"/>')
        + '</g>'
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
