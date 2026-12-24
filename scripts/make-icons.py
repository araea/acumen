#!/usr/bin/env python3
"""Generate 知微 console / PWA icon set from one vector geometry.

Brand mark: two quiet arcs orbiting a single warm spark (知微: notice the small light).
Outputs: icon.svg, icon-192.png, icon-512.png, icon-maskable-192.png, icon-maskable-512.png,
icon-monochrome.svg, icon-monochrome-512.png, apple-touch-icon.png in res/console.
Run with --check to verify existing outputs match current geometry.
"""
import argparse, hashlib, io, math, sys
from pathlib import Path
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "res/console"
TILE = "#22343F"
TILE_EDGE = "#415868"
ARC_A = "#D3E7F3"
ARC_B = "#9FC1D4"
GOLD = "#F3C36D"
GOLD_DEEP = "#D9A44C"


def spark_points(cx, cy, r=98, pinch=24):
    """4-point soft spark sampled from four cubic Beziers."""
    pts = []
    ctrl = pinch * 2.6
    corners = [
        ((cx, cy - r), (cx + ctrl * 0.35, cy - r + r * 0.64), (cx + r - r * 0.64, cy - ctrl * 0.35), (cx + r, cy)),
        ((cx + r, cy), (cx + r - r * 0.64, cy + ctrl * 0.35), (cx + ctrl * 0.35, cy + r - r * 0.64), (cx, cy + r)),
        ((cx, cy + r), (cx - ctrl * 0.35, cy + r - r * 0.64), (cx - r + r * 0.64, cy + ctrl * 0.35), (cx - r, cy)),
        ((cx - r, cy), (cx - r + r * 0.64, cy - ctrl * 0.35), (cx - ctrl * 0.35, cy - r + r * 0.64), (cx, cy - r)),
    ]
    for p0, c1, c2, p3 in corners:
        for i in range(24):
            t = i / 24.0
            mt = 1 - t
            x = mt**3 * p0[0] + 3 * mt * mt * t * c1[0] + 3 * mt * t * t * c2[0] + t**3 * p3[0]
            y = mt**3 * p0[1] + 3 * mt * mt * t * c1[1] + 3 * mt * t * t * c2[1] + t**3 * p3[1]
            pts.append((x, y))
    return pts


def arc_points(cx, cy, r, start, end, steps=60):
    pts = []
    for i in range(steps + 1):
        a = math.radians(start + (end - start) * i / steps)
        pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def draw_mark(draw, scale, ox=0.0, oy=0.0, monochrome=None, full_bleed=False, tile=True, inset=0.0):
    """Draw the mark in 512-unit space scaled by scale with offset ox/oy."""
    def P(x, y):
        return (ox + x * scale, oy + y * scale)
    def S(v):
        return v * scale
    if tile:
        if full_bleed:
            draw.rectangle([ox, oy, ox + S(512), oy + S(512)], fill=monochrome or TILE)
        else:
            r = S(112 - inset)
            x0, y0 = P(inset, inset)
            x1, y1 = P(512 - inset, 512 - inset)
            draw.rounded_rectangle([x0, y0, x1, y1], radius=r, fill=monochrome or TILE)
            if not monochrome:
                draw.rounded_rectangle([x0 + S(6), y0 + S(6), x1 - S(6), y1 - S(6)], radius=max(1, r - S(6)), outline=TILE_EDGE, width=max(1, int(round(S(5)))))
    ca = monochrome or ARC_A
    cb = monochrome or ARC_B
    width = max(1, int(round(S(27))))
    for stroke, a0, a1 in ((ca, -148, 8), (cb, 32, 188)):
        outer = [P(x, y) for x, y in arc_points(256, 256, 136 + 13.5, a0, a1, 96)]
        inner = [P(x, y) for x, y in arc_points(256, 256, 136 - 13.5, a1, a0, 96)]
        draw.polygon(outer + inner, fill=stroke)
        rr = 13.5 * scale
        for ex, ey in (arc_points(256, 256, 136, a0, a0)[0], arc_points(256, 256, 136, a1, a1)[0]):
            x, y = P(ex, ey)
            draw.ellipse([x - rr, y - rr, x + rr, y + rr], fill=stroke)
    if monochrome:
        # punch a soft 4-point star out of a solid disc so the mark reads in one ink
        sp = [P(x, y) for x, y in spark_points(256, 256, 92, 24)]
        draw.polygon(sp, fill=monochrome)
    else:
        sp = [P(x, y) for x, y in spark_points(256, 256, 98, 25)]
        draw.polygon(sp, fill=GOLD)
        sp2 = [P(x, y) for x, y in spark_points(256, 256, 46, 20)]
        draw.polygon(sp2, fill="#FFE3AE")


def render_png(size, maskable=False, monochrome=False, apple=False):
    ss = 4
    W = size * ss
    img = Image.new("RGBA", (W, W), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    if monochrome:
        scale = W / 512.0
        draw_mark(d, scale, tile=False, monochrome="#000000")
    elif maskable or apple:
        scale = W / 512.0 * (0.90 if maskable else 1.0)
        ox = (W - 512 * scale) / 2.0
        oy = (W - 512 * scale) / 2.0
        draw_mark(d, scale, ox, oy, full_bleed=True, tile=True)
    else:
        scale = W / 512.0
        draw_mark(d, scale, tile=True)
    return img.resize((size, size), Image.LANCZOS)


def svg_text(maskable=False, monochrome=False):
    def arc(a0, a1):
        x0, y0 = 256 + 136 * math.cos(math.radians(a0)), 256 + 136 * math.sin(math.radians(a0))
        x1, y1 = 256 + 136 * math.cos(math.radians(a1)), 256 + 136 * math.sin(math.radians(a1))
        sweep = 1 if a1 > a0 else 0
        large = 1 if abs(a1 - a0) > 180 else 0
        return f"M{x0:.1f} {y0:.1f}A136 136 0 {large} {sweep} {x1:.1f} {y1:.1f}"
    def spark(r=98):
        c = r * 0.72
        return (f"M256 {256 - r}C{256 + 8} {256 - r + c * 0.55:.0f} {256 + r - c * 0.55:.0f} {256 - 8} {256 + r} 256"
                f"C{256 + r - c * 0.55:.0f} {256 + 8} {256 + 8} {256 + r - c * 0.55:.0f} 256 {256 + r}"
                f"C{256 - 8} {256 + r - c * 0.55:.0f} {256 - r + c * 0.55:.0f} {256 + 8} {256 - r} 256"
                f"C{256 - r + c * 0.55:.0f} {256 - 8} {256 - 8} {256 - r + c * 0.55:.0f} 256 {256 - r}Z")
    if monochrome:
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">'
                f'<g fill="none" stroke="#000" stroke-width="27" stroke-linecap="round"><path d="{arc(-148, 8)}"/><path d="{arc(32, 188)}"/></g>'
                f'<path d="{spark(92)}" fill="#000"/></svg>\n')
    bg = f'<rect width="512" height="512" fill="{TILE}"/>' if maskable else f'<rect x="0" y="0" width="512" height="512" rx="112" fill="{TILE}"/><rect x="6" y="6" width="500" height="500" rx="106" fill="none" stroke="{TILE_EDGE}" stroke-width="5"/>'
    scale_attr = ' transform="translate(25.6 25.6) scale(.9)"' if maskable else ''
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">'
            f'<g{scale_attr}>{bg}'
            f'<g fill="none" stroke-width="27" stroke-linecap="round"><path d="{arc(-148, 8)}" stroke="{ARC_A}"/><path d="{arc(32, 188)}" stroke="{ARC_B}"/></g>'
            f'<path d="{spark(98)}" fill="{GOLD}"/><path d="{spark(46)}" fill="#FFE3AE"/>'
            f'</g></svg>\n')


def outputs():
    out = {
        "icon.svg": svg_text().encode(),
        "icon-maskable.svg": svg_text(maskable=True).encode(),
        "icon-monochrome.svg": svg_text(monochrome=True).encode(),
    }
    def png(size, **kw):
        b = io.BytesIO(); render_png(size, **kw).save(b, format="PNG", optimize=True); return b.getvalue()
    out["icon-192.png"] = png(192)
    out["icon-512.png"] = png(512)
    out["icon-maskable-192.png"] = png(192, maskable=True)
    out["icon-maskable-512.png"] = png(512, maskable=True)
    out["icon-monochrome-512.png"] = png(512, monochrome=True)
    out["apple-touch-icon.png"] = png(180, apple=True)
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--out", default=str(OUT))
    args = ap.parse_args()
    out_dir = Path(args.out)
    files = outputs()
    if args.check:
        bad = []
        for name, data in files.items():
            p = out_dir / name
            if not p.exists() or p.read_bytes() != data:
                bad.append(name)
        print({"ok": not bad, "checked": len(files), "mismatch": bad})
        sys.exit(1 if bad else 0)
    out_dir.mkdir(parents=True, exist_ok=True)
    for name, data in files.items():
        (out_dir / name).write_bytes(data)
        print(name, len(data), hashlib.sha256(data).hexdigest()[:12])


if __name__ == "__main__":
    main()
