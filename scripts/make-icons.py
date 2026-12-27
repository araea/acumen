#!/usr/bin/env python3
"""Draw the 知微 (Acumen · 微芽气泡) icon family, then sync HTML and manifest URLs.

The mark is a friendly chat bubble with two bright eyes and an emerald sprout — the
same mark rendered on oai reply cards, refined here into a balanced brand tile:
- 64-unit vector artwork: violet-indigo tile + white bubble + mint sprout (3 colours)
- dedicated 16px pixel-grid drawing so favicons stay crisp, not blurry
- maskable / monochrome / apple-touch variants kept inside their safe areas

Run `python scripts/make-icons.py` after artwork changes or add --check to verify.
Only regenerating assets requires rsvg-convert (Termux: pkg install librsvg). --out DIR
exports the images alone, leaving the console untouched.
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

# Brand palette shared with the oai reply cards (crates/plugins/oai/src/card.rs).
GRADIENT = (
    '<defs>'
    '<linearGradient id="acumen-bg" x1="0" y1="0" x2="1" y2="1">'
    '<stop stop-color="#7C6BFF"/><stop offset=".52" stop-color="#573BDD"/>'
    '<stop offset="1" stop-color="#332196"/></linearGradient>'
    '<radialGradient id="acumen-glow" cx=".82" cy=".1" r=".68">'
    '<stop stop-color="#7CFFD9" stop-opacity=".26"/>'
    '<stop offset="1" stop-color="#7CFFD9" stop-opacity="0"/></radialGradient>'
    '<linearGradient id="acumen-leaf" x1="0" y1="1" x2="1" y2="0">'
    '<stop stop-color="#2BD7A2"/><stop offset="1" stop-color="#9BFFE4"/></linearGradient>'
    '</defs>'
)
BUBBLE = (
    'M10.2 34.2C10.2 23.3 19.1 18.2 32 18.2C44.9 18.2 53.8 23.3 53.8 34.2'
    'C53.8 44.9 45 50.2 32.4 50.2C29.1 50.2 26 49.7 23.4 48.8'
    'L13.8 55.4C12.4 56.4 10.6 55.4 10.6 53.7V45.8C9.6 42.3 9.4 38.4 10.2 34.2Z'
)
EYE_L = 'M24.2 27.7a4.1 4.1 0 0 0-4.1 4.1v3.6a4.1 4.1 0 0 0 8.2 0v-3.6a4.1 4.1 0 0 0-4.1-4.1Z'
EYE_R = 'M39.8 27.7a4.1 4.1 0 0 0-4.1 4.1v3.6a4.1 4.1 0 0 0 8.2 0v-3.6a4.1 4.1 0 0 0-4.1-4.1Z'
LEAF = 'M31 18.3C31.6 11.4 36.8 6.7 45.2 6.6C45.7 13.3 40.7 18 33.2 18.9Z'

# Dedicated 16px pixel-grid mark (drawn on a 16-unit grid, scaled 4× into 64).
PIXEL = (
    '<g transform="scale(4)">'
    '<rect x="2" y="4" width="12" height="9" rx="4" fill="#FFFFFF"/>'
    '<path d="M4.5 11.5 2.5 15V12Z" fill="#FFFFFF"/>'
    '<rect x="5" y="7" width="2" height="3" rx="1" fill="#552FCC"/>'
    '<rect x="9" y="7" width="2" height="3" rx="1" fill="#552FCC"/>'
    '<path d="M8 4C8.3 2.2 9.5 1 12 1C12 3 10.5 4.6 8.4 4.8Z" fill="#5BE8C0"/>'
    '</g>'
)


def drawing(purpose="any"):
    mono = purpose == "monochrome"
    radius = 15 if purpose in ("any", "favicon") else 0
    if purpose == "favicon":
        tile = (
            f'<rect width="64" height="64" rx="{radius}" fill="#5B43E0"/>'
            f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
        )
        rim = f'<rect x=".5" y=".5" width="63" height="63" rx="{radius - 0.5}" fill="none" stroke="#FFFFFF" stroke-opacity=".16"/>'
        return GRADIENT + tile + PIXEL + rim
    if mono:
        tile = ""
    else:
        tile = (
            GRADIENT
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>'
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
        )
    ink = "#000" if mono else "#FFFEFF"
    leaf = "#000" if mono else "url(#acumen-leaf)"
    # Optical scale per purpose: regular icons fill the tile; maskable/monochrome stay
    # inside the 80% safe circle; Apple touch leaves a little more breathing room.
    scale = 0.84 if purpose in ("maskable", "monochrome") else 0.94 if purpose == "apple" else 1.0
    mark = (
        f'<g transform="rotate(-7 32 32) translate(32 32) scale({scale:.4f}) translate(-32 -32)">'
        f'<path fill="{ink}" fill-rule="evenodd" d="{BUBBLE} {EYE_L} {EYE_R}"/>'
        f'<path fill="{leaf}" d="{LEAF}"/>'
        '</g>'
    )
    if not mono:
        mark += f'<rect x=".5" y=".5" width="63" height="63" rx="{max(radius - 0.5, 0)}" fill="none" stroke="#FFFFFF" stroke-opacity=".18"/>'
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
