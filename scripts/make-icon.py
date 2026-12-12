#!/usr/bin/env python3
"""一次生成页面标记、PWA 与桌面图标。运行 python scripts/make-icon.py。

环向左下收出气泡尾，右上缺口留给星光。maskable 标记缩进半径 33 的安全圆，
普通图标放大到小尺寸仍然清楚。需要 chromium-browser、materialyoucolor 与 Pillow。
"""

import re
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
# 108 方格。两个路径也用在首帧、顶栏和解锁页。
BUBBLE = (
    "M52 25C35 25 23 38 23 54Q23 63 29 71L26 81Q25 85 30 84L43 80"
    "Q49 83 56 83C72 83 85 70 85 54A6.5 6.5 0 0 0 72 54"
    "C72 63 65 70 55 70Q49 70 45 67L39 69L41 63Q36 59 36 53"
    "C36 44 43 38 52 38A6.5 6.5 0 0 0 52 25Z"
)
SPARK = (
    "M70 24Q72 20 74 24C76 30 77 31 83 33Q87 35 83 37"
    "C77 39 76 40 74 46Q72 50 70 46C68 40 67 39 61 37Q57 35 61 33"
    "C67 31 68 30 70 24Z"
)
TILE = "M54 0C99 0 108 9 108 54S99 108 54 108 0 99 0 54 9 0 54 0Z"
LAMP_COLOR = "#ffce64"


def palette():
    # 图标是品牌的脸，用种子自己的彩度；标记取 97 调，几乎是白但不刺眼。
    seed = TonalPalette.from_hct(Hct.from_int(SEED))
    tone = lambda t: "#%06x" % (seed.tone(t) & 0xFFFFFF)
    return tone(45), tone(12), tone(97)


def inline_mark() -> None:
    glyph = (
        '<svg class="brand-glyph" viewBox="20 17 70 70" focusable="false">'
        f'<path class="brand-ring" d="{BUBBLE}"/><path class="brand-bead" d="{SPARK}"/></svg>'
    )
    for file in ("index.html", "app.js"):
        path = OUT / file
        path.write_text(re.sub(r'<svg class="brand-glyph".*?</svg>', glyph, path.read_text()))


def svg(tile: str, light: str, dark: str, mark: str) -> str:
    base = ""
    scale = 1.18
    lamp = LAMP_COLOR
    if tile == "mono":
        lamp = mark = "#fff"
    else:
        shape = f'<path d="{TILE}"' if tile == "any" else '<rect width="108" height="108"'
        base = (
            '<defs><linearGradient id="g" x2="0.85" y2="1">'
            f'<stop stop-color="{light}"/><stop offset="1" stop-color="{dark}"/>'
            f'</linearGradient></defs>{shape} fill="url(#g)"/>'
        )
        if tile == "maskable":
            scale = 0.75
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 108 108" role="img" aria-label="知微">'
        f'<title>知微</title>{base}<g transform="translate(54 54) scale({scale}) translate(-54 -52)">'
        f'<path d="{BUBBLE}" fill="{mark}"/><path d="{SPARK}" fill="{lamp}"/></g></svg>\n'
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

    inline_mark()
    any_icon = svg("any", light, dark, on)
    full = svg("maskable", light, dark, on)
    apple = svg("apple", light, dark, on)
    mono = svg("mono", light, dark, on)
    (OUT / "icon.svg").write_text(any_icon)
    (OUT / "icon-monochrome.svg").write_text(mono)

    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        rasterize(any_icon, 192, OUT / "icon-192.png", browser, work)
        rasterize(any_icon, 512, OUT / "icon-512.png", browser, work)
        rasterize(full, 512, OUT / "icon-maskable-512.png", browser, work, opaque=True)
        rasterize(apple, 180, OUT / "apple-touch-icon.png", browser, work, opaque=True)
    stale = OUT / "icon-monochrome-512.png"
    if stale.exists():
        stale.unlink()
    print(f"已生成：icon.svg、icon-monochrome.svg 与四张 PNG（底色 {light}→{dark}，标记 {on}）")


if __name__ == "__main__":
    main()
