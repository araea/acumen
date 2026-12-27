#!/usr/bin/env python3
"""Draw 知微 (Acumen A · 微瞳) icons, then sync HTML and manifest URLs with the output.

The mark is a geometric "A" (Acumen) with an emerald seed/iris floating in its counter:
insight (see the small) + growth (a living bot), reduced to three vector elements so it
stays crisp from a 16 px favicon to a 512 px maskable icon. Run
`python scripts/make-icons.py` after artwork changes or add --check to verify. Only
regenerating assets requires rsvg-convert (Termux: pkg install librsvg). --out DIR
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
# shadcn/ui Zinc 950 ink tile + single emerald signal seed.
GRADIENT = (
    '<defs>'
    '<linearGradient id="acumen-bg" x2="1" y2="1">'
    '<stop stop-color="#3A3A42"/><stop offset=".5" stop-color="#1D1D21"/>'
    '<stop offset="1" stop-color="#0B0B0D"/></linearGradient>'
    '<radialGradient id="acumen-glow" cx=".8" cy=".14" r=".62">'
    '<stop stop-color="#34D399" stop-opacity=".28"/>'
    '<stop offset="1" stop-color="#34D399" stop-opacity="0"/></radialGradient>'
    '</defs>'
)
CREAM = "#FAFAFA"
EMERALD = "#34D399"
A_BODY = (
    '<path d="M18 49 L32 15 L46 49" fill="none" stroke="{ink}" stroke-width="6.4" '
    'stroke-linecap="round" stroke-linejoin="round"/>'
    '<path d="M24 38.4 H40" fill="none" stroke="{ink}" stroke-width="5.2" stroke-linecap="round"/>'
    '<circle cx="32" cy="27.4" r="4" fill="{seed}"/>'
)
# 16 px pixel-optimised mark on a 16-unit grid, scaled 4× into the 64-unit tile.
SMALL = (
    '<g transform="scale(4)">'
    '<path d="M4.35 11.7 L8 4.55 L11.65 11.7" fill="none" stroke="#FAFAFA" stroke-width="2.05" '
    'stroke-linecap="round" stroke-linejoin="round"/>'
    '<path d="M5.95 9.55 H10.05" fill="none" stroke="#FAFAFA" stroke-width="1.65" stroke-linecap="round"/>'
    '<circle cx="8" cy="7.05" r="1" fill="#34D399"/>'
    '</g>'
)


def drawing(purpose="any"):
    mono = purpose == "monochrome"
    radius = 15 if purpose in ("any", "favicon") else 0
    if purpose == "favicon":
        tile = (
            f'<rect width="64" height="64" rx="{radius}" fill="#17171B"/>'
            f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
        )
        rim = f'<rect x=".5" y=".5" width="63" height="63" rx="{radius - 0.5}" fill="none" stroke="#FFFFFF" stroke-opacity=".16"/>'
        return GRADIENT + tile + SMALL + rim
    if mono:
        tile = ""
    else:
        tile = (
            GRADIENT
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-bg)"/>'
            + f'<rect width="64" height="64" rx="{radius}" fill="url(#acumen-glow)"/>'
        )
    ink = "#000" if mono else CREAM
    seed = "#000" if mono else EMERALD
    # Optical scale per purpose: regular icons fill the tile; maskable/monochrome stay
    # inside the 80% safe circle; Apple touch leaves a little more breathing room.
    scale = 0.864 if purpose in ("maskable", "monochrome") else 0.95 if purpose == "apple" else 1.08
    mark = (
        f'<g transform="translate(32 32) scale({scale:.4f}) translate(-32 -32)">'
        + A_BODY.format(ink=ink, seed=seed)
        + '</g>'
    )
    if not mono:
        mark += f'<rect x=".5" y=".5" width="63" height="63" rx="{max(radius - 0.5, 0)}" fill="none" stroke="#FFFFFF" stroke-opacity=".16"/>'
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
