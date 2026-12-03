#!/usr/bin/env python3
"""生成知微的应用图标：一处几何，六份产物。

标记是一枚「环抱一粒光」的印：一个开口朝右上的圆环，环的缺口里嵌着一粒
暖色光珠。环是「看见的整体」，光珠是「被看见的细处」——知微，见微知著。
环口与光珠都朝右上，静态里带一点方向感；光珠比环略略探出一点，像刚被托起。

几何全部落在自适应图标的安全圆内（108 画布，半径 33）：环的外缘 29.8，
光珠中心到画布中心 23.6、半径 7.2，最远 30.8。16px 下环宽约 1.8 个设备
像素，光珠约 2.1 像素，两者都还分得开。

底板是连续曲率的超椭圆（n=5），不是圆角矩形。只有 any 那一份自带底板；
maskable 与 Apple 180 铺满不透明方底，由系统自己裁形；monochrome 透明底纯白。

颜色取自 scripts/make-tokens.py 同一个种子的 HCT 色调板，图标不跟随明暗。

位图由无头 Chromium 直接渲染同一份 SVG，保证矢量与位图同源。
运行：python3 scripts/make-icon.py（需要 chromium-browser、materialyoucolor 与 Pillow）
"""

import math
import shutil
import subprocess
import tempfile
from pathlib import Path

from materialyoucolor.hct.hct import Hct
from materialyoucolor.palettes.tonal_palette import TonalPalette
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "res/console"

SEED = 0xFF3F51B5
GRID = 108.0
C = GRID / 2

# 环与光珠。
RING_R = 23.6          # 环的中线半径
RING_W = 12.4          # 环宽（描边宽度）
GAP_DEG = 84.0         # 缺口的圆心角（含两端圆头）
GAP_ROT = -45.0        # 缺口朝向：右上
BEAD_R = 7.2           # 光珠半径
BEAD_AT = 23.6         # 光珠中心到画布中心的距离（正好落在环的中线上）
HALO_R = 13.4          # 光珠外的柔光
ROT = -3.0             # 让缺口的中心正对 GAP_ROT，整枚标记略向左上收一点
SAFE = 33.0
LAMP_COLOR = "#ffc65c"

CIRC = 2 * math.pi * RING_R
DASH = CIRC * (360 - GAP_DEG) / 360
# 圆头会伸进缺口 W/2，真正空出来的角度要扣掉两头。
GAP_EFF = GAP_DEG - 2 * math.degrees(math.asin((RING_W / 2) / RING_R))

assert RING_R + RING_W / 2 <= SAFE, "环的外缘超出了安全圆"
assert BEAD_AT + BEAD_R <= SAFE, "光珠超出了安全圆"
assert GAP_EFF / 180 * math.pi * BEAD_AT > BEAD_R * 2 + 2.0, "缺口太窄，光珠会碰到环"
assert RING_W / GRID * 16 >= 1.0, "16px 下环会细到看不见"
assert BEAD_R * 2 / GRID * 16 >= 1.5, "16px 下光珠会小到看不见"


def palette():
    # 图标是品牌的脸，用种子自己的彩度；标记取 97 调，几乎是白但不刺眼。
    seed = TonalPalette.from_hct(Hct.from_int(SEED))
    tone = lambda t: "#%06x" % (seed.tone(t) & 0xFFFFFF)
    return tone(45), tone(12), tone(97)


def squircle(n: float = 5.0, half: float = GRID / 2) -> str:
    """|x|^n + |y|^n = 1 的超椭圆；作为底板。"""
    steps = 320
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        ct, st = math.cos(t), math.sin(t)
        x = half * math.copysign(abs(ct) ** (2 / n), ct)
        y = half * math.copysign(abs(st) ** (2 / n), st)
        pts.append(f"{C + x:.2f} {C + y:.2f}")
    return "M" + "L".join(pts) + "Z"


def bead() -> tuple[float, float]:
    rad = math.radians(GAP_ROT)
    return C + BEAD_AT * math.cos(rad), C + BEAD_AT * math.sin(rad)


def svg(background: str, *, tile: str | None, mark: str, lamp: str, gradient: tuple[str, str] | None,
        halo: bool = True) -> str:
    defs, fill = "", background
    if gradient:
        defs = (
            '<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">'
            f'<stop offset="0" stop-color="{gradient[0]}"/><stop offset="1" stop-color="{gradient[1]}"/>'
            "</linearGradient>"
            '<radialGradient id="hl" cx="0.3" cy="0.2" r="0.85">'
            '<stop offset="0" stop-color="#ffffff" stop-opacity="0.16"/>'
            '<stop offset="0.7" stop-color="#ffffff" stop-opacity="0"/>'
            "</radialGradient></defs>"
        )
        fill = "url(#g)"
    base = ""
    if tile == "squircle":
        base = f'<path d="{squircle()}" fill="{fill}"/><path d="{squircle()}" fill="url(#hl)"/>'
    elif tile == "square":
        base = f'<rect width="108" height="108" fill="{fill}"/>'
    bx, by = bead()
    glow = (
        f'<circle cx="{bx:.2f}" cy="{by:.2f}" r="{HALO_R}" fill="{lamp}" opacity="0.16"/>'
        if halo else ""
    )
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 108 108" role="img" aria-label="知微">'
        f"<title>知微</title>{defs}{base}{glow}"
        f'<circle cx="{C:.2f}" cy="{C:.2f}" r="{RING_R}" fill="none" stroke="{mark}" '
        f'stroke-width="{RING_W}" stroke-linecap="round" stroke-dasharray="{DASH:.2f} {CIRC - DASH:.2f}" '
        f'transform="rotate({ROT} {C:.2f} {C:.2f})"/>'
        f'<circle cx="{bx:.2f}" cy="{by:.2f}" r="{BEAD_R}" fill="{lamp}"/></svg>\n'
    )


def rasterize(markup: str, size: int, target: Path, browser: str, work: Path, opaque: bool = False) -> None:
    page = work / f"{target.stem}.html"
    page.write_text(
        "<!doctype html><meta charset=utf-8><style>html,body{margin:0;background:transparent}"
        f"img{{display:block;width:{size}px;height:{size}px}}</style>"
        f'<img src="{target.stem}.svg">'
    )
    (work / f"{target.stem}.svg").write_text(markup)
    subprocess.run(
        [browser, "--headless=new", "--no-sandbox", "--disable-gpu", "--hide-scrollbars",
         "--default-background-color=00000000", f"--window-size={size},{size}",
         f"--screenshot={target}", page.as_uri()],
        check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=60,
    )
    # 截图是未压缩级别的 PNG；重新编码一次，内容不变、体积小一半以上。
    image = Image.open(target)
    if opaque:
        image = image.convert("RGB")
    image.save(target, optimize=True)


def main() -> None:
    light, dark, on = palette()
    browser = shutil.which("chromium-browser") or shutil.which("chromium") or shutil.which("google-chrome")
    if not browser:
        raise SystemExit("找不到 Chromium：pkg install chromium")

    any_icon = svg(dark, tile="squircle", mark=on, lamp=LAMP_COLOR, gradient=(light, dark))
    full = svg(dark, tile="square", mark=on, lamp=LAMP_COLOR, gradient=(light, dark))
    mono = svg("none", tile=None, mark="#ffffff", lamp="#ffffff", gradient=None, halo=False)
    (OUT / "icon.svg").write_text(any_icon)
    (OUT / "icon-monochrome.svg").write_text(mono)

    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        rasterize(any_icon, 192, OUT / "icon-192.png", browser, work)
        rasterize(any_icon, 512, OUT / "icon-512.png", browser, work)
        rasterize(full, 512, OUT / "icon-maskable-512.png", browser, work, opaque=True)
        rasterize(full, 180, OUT / "apple-touch-icon.png", browser, work, opaque=True)
    stale = OUT / "icon-monochrome-512.png"
    if stale.exists():
        stale.unlink()
    print(f"已生成：icon.svg、icon-monochrome.svg 与四张 PNG（底色 {light}→{dark}，标记 {on}）")


if __name__ == "__main__":
    main()
