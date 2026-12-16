#!/usr/bin/env python3
"""一次生成页面标记、PWA 与桌面图标。运行 python scripts/make-icon.py。

同心圆弧沿右上对角线开口，圆头与星芒留出负空间。普通图标的标记约占画布六成；
maskable / monochrome 会再被桌面启动器放进 72/108 的自适应图标可见区，所以按更小的
光学比例生成，四周留出呼吸。生成后会量出渲染后的标记边界与半径并断言。

需要 chromium-browser、materialyoucolor 与 Pillow。
"""

import hashlib
import math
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
# 圆心 (54, 54)，中径 50，开口 102°。圆头与四角星关于 x+y=108 对称。
RING = (
    "M50.71 22.67A31.5 31.5 0 1 0 85.33 57.29"
    "A6.5 6.5 0 0 0 72.4 55.93A18.5 18.5 0 1 1 52.07 35.6"
    "A6.5 6.5 0 0 0 50.71 22.67Z"
)
SPARK = (
    "M70.8 23C71.6 20.3 74.4 20.3 75.2 23"
    "C77.1 29.5 78.5 30.9 85 32.8C87.7 33.6 87.7 36.4 85 37.2"
    "C78.5 39.1 77.1 40.5 75.2 47C74.4 49.7 71.6 49.7 70.8 47"
    "C68.9 40.5 67.5 39.1 61 37.2C58.3 36.4 58.3 33.6 61 32.8"
    "C67.5 30.9 68.9 29.5 70.8 23Z"
)
TILE = "M54 0C99 0 108 9 108 54S99 108 54 108 0 99 0 54 9 0 54 0Z"
LAMP_COLOR = "#ffce64"

# 普通图标（any / apple）的标记占画布宽约六成；maskable / monochrome 在自适应图标
# 里只会露出居中的 72/108，0.70 让标记在可见区里也约占六成，四周留出呼吸。
MARK_SCALE = 1.0
MASKABLE_SCALE = 0.70
ADAPTIVE_VISIBLE = 72 / 108


def palette():
    # 图标是品牌的脸，用种子自己的彩度；标记取 97 调，几乎是白但不刺眼。
    seed = TonalPalette.from_hct(Hct.from_int(SEED))
    tone = lambda t: "#%06x" % (seed.tone(t) & 0xFFFFFF)
    return tone(44), tone(23), tone(97)


def inline_mark(version: str) -> None:
    glyph = (
        '<svg class="brand-glyph" viewBox="19 19 70 70" focusable="false">'
        f'<path class="brand-ring" d="{RING}"/><path class="brand-bead" d="{SPARK}"/></svg>'
    )
    # 桌面启动器和浏览器会单独缓存图标。图稿变化时同步刷新入口和安装清单。
    for file in ("index.html", "app.js", "manifest.webmanifest"):
        path = OUT / file
        text = re.sub(r'<svg class="brand-glyph".*?</svg>', glyph, path.read_text())
        path.write_text(re.sub(
            r'(/(?:icon[-\w]*|apple-touch-icon)\.(?:svg|png))(?:\?v=[0-9a-f]+)?(?=")',
            rf'\1?v={version}', text,
        ))


def svg(tile: str, light: str, dark: str, mark: str) -> str:
    base = ""
    lamp = LAMP_COLOR
    if tile == "mono":
        lamp = mark = "#fff"
        scale = MASKABLE_SCALE
    else:
        shape = f'<path d="{TILE}"' if tile == "any" else '<rect width="108" height="108"'
        base = (
            '<defs><linearGradient id="g" x2="0" y2="1">'
            f'<stop stop-color="{light}"/><stop offset="1" stop-color="{dark}"/>'
            f'</linearGradient></defs>{shape} fill="url(#g)"/>'
        )
        scale = MASKABLE_SCALE if tile == "maskable" else MARK_SCALE
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 108 108" role="img" aria-label="知微">'
        f'<title>知微</title>{base}<g transform="translate(54 54) scale({scale}) translate(-54 -54)">'
        f'<path d="{RING}" fill="{mark}"/><path d="{SPARK}" fill="{lamp}"/></g></svg>\n'
    )


def rgb(hex_color: str) -> tuple[int, int, int]:
    text = hex_color.lstrip("#")
    return tuple(int(text[i:i + 2], 16) for i in (0, 2, 4))


def measure(image: Image.Image, threshold: int):
    """按绿色通道把标记从蓝色底里分出来，返回占宽、占高与最大半径（都按画布宽归一）。"""
    width, height = image.size
    pixels = image.convert("RGB").load()
    left = top = min(width, height)
    right = bottom = -1
    radius = 0.0
    cx, cy = width / 2, height / 2
    for y in range(height):
        for x in range(width):
            r, g, b = pixels[x, y]
            if g <= threshold:
                continue
            left = min(left, x)
            right = max(right, x)
            top = min(top, y)
            bottom = max(bottom, y)
            radius = max(radius, math.hypot(x + 0.5 - cx, y + 0.5 - cy))
    if right < left:
        raise SystemExit("图标里没有量到标记：检查配色或渲染")
    return (right - left + 1) / width, (bottom - top + 1) / height, radius / width


def verify(target: Path, kind: str, threshold: int) -> tuple[float, float, float]:
    width_ratio, height_ratio, radius_ratio = measure(Image.open(target), threshold)
    if kind == "maskable":
        visible = width_ratio / ADAPTIVE_VISIBLE
        if not (0.38 <= width_ratio <= 0.48 and 0.56 <= visible <= 0.72 and radius_ratio <= 0.26):
            raise SystemExit(
                f"{target.name} 的标记超出 maskable 安全范围：占宽 {width_ratio:.1%}、"
                f"自适应可见区占宽 {visible:.1%}、最大半径 {radius_ratio:.1%}"
            )
        return width_ratio, height_ratio, radius_ratio
    if not (0.54 <= width_ratio <= 0.66 and radius_ratio <= 0.63):
        raise SystemExit(
            f"{target.name} 的标记比例失衡：占宽 {width_ratio:.1%}、最大半径 {radius_ratio:.1%}"
        )
    return width_ratio, height_ratio, radius_ratio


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

    any_icon = svg("any", light, dark, on)
    full = svg("maskable", light, dark, on)
    apple = svg("apple", light, dark, on)
    mono = svg("mono", light, dark, on)
    version = hashlib.sha256((any_icon + full + apple + mono).encode()).hexdigest()[:10]
    inline_mark(version)
    (OUT / "icon.svg").write_text(any_icon)
    (OUT / "icon-monochrome.svg").write_text(mono)

    threshold = (max(rgb(light)[1], rgb(dark)[1]) + min(rgb(on)[1], rgb(LAMP_COLOR)[1])) // 2
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        outputs = [
            ("icon-192.png", any_icon, 192, False, "any"),
            ("icon-512.png", any_icon, 512, False, "any"),
            ("icon-maskable-192.png", full, 192, True, "maskable"),
            ("icon-maskable-512.png", full, 512, True, "maskable"),
            ("apple-touch-icon.png", apple, 180, True, "any"),
        ]
        measured = {}
        for name, markup, size, opaque, kind in outputs:
            target = OUT / name
            rasterize(markup, size, target, browser, work, opaque=opaque)
            measured[name] = verify(target, kind, threshold)
    stale = OUT / "icon-monochrome-512.png"
    if stale.exists():
        stale.unlink()
    any_w = measured["icon-512.png"][0]
    mask_w = measured["icon-maskable-512.png"][0]
    print(f"已生成：icon.svg、icon-monochrome.svg 与五张 PNG（底色 {light}→{dark}，标记 {on}）")
    print(f"标记占宽：普通图标 {any_w:.1%}，maskable {mask_w:.1%}"
          f"（自适应可见区 {mask_w / ADAPTIVE_VISIBLE:.1%}）")


if __name__ == "__main__":
    main()
