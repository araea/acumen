#!/usr/bin/env python3
"""离屏验证：统计横条排行榜 V1 v1.167.0 原生直绘 PNG 与性能。

1. 通过 `STATS_DUMP_DESIGN=1 cargo test ... dump_design_compare_fixtures` 在临时目录
   离屏导出 v167 横条榜 PNG（不启动宿主、不联网、不打开浏览器）。
2. 纯标准库解码 PNG，逐项校验：
   - PNG 签名 / 8-bit RGB / 非隔行；
   - 行高严格等于 V1 公式：`220 + rows×120 - 20 + 48`；
   - 背景是 v1.167 暖白纸墨 #FCF9F5；
   - 存在 v1.167 tone 归一的条 / 轨道 / 把手 / 墨色像素；
   - 头像关闭版比默认版窄 100+12=112px；
   - 文件大小 < 9MiB 宿主图片预算。
3. 运行 release 性能基准（20 行默认榜），打印平均耗时并断言 < 100ms。
运行：python3 scripts/verify_stats_v167.py
"""
import os
import struct
import subprocess
import sys
import tempfile
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PNG_SIG = b"\x89PNG\r\n\x1a\n"
PAPER = (0xFC, 0xF9, 0xF5)
# v1.167 tone 锁值（夹具首行：头像 #5346C7 经 avatar_theme_color → harmonize_theme 的
# T84 条 / T94 轨道 / T40 把手 / T30 墨，取自 Rust 单测同源算法）。
PALETTE = {
    "bar": (210, 206, 240),
    "track": (239, 236, 250),
    "handle": (89, 75, 200),
    "ink": (65, 51, 166),
}


def read_png_rgb(path: Path):
    data = path.read_bytes()
    assert data.startswith(PNG_SIG), f"{path}: bad PNG signature"
    pos = 8
    width = height = bit_depth = color_type = interlace = 0
    idat = bytearray()
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos:pos + 4])
        ctype = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif ctype == b"IDAT":
            idat.extend(body)
        elif ctype == b"IEND":
            break
    assert bit_depth == 8 and color_type == 2 and interlace == 0, (
        f"{path}: expected 8-bit RGB non-interlaced, got depth={bit_depth} type={color_type} interlace={interlace}"
    )
    raw = zlib.decompress(bytes(idat))
    bpp = 3
    stride = width * bpp
    out = bytearray(height * stride)
    prev = bytearray(stride)
    p = 0
    for y in range(height):
        ft = raw[p]
        p += 1
        row = bytearray(raw[p:p + stride])
        p += stride
        if ft == 1:  # Sub
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif ft == 2:  # Up
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif ft == 3:  # Average
            for i in range(stride):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif ft == 4:  # Paeth
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                row[i] = (row[i] + pr) & 0xFF
        elif ft != 0:
            raise AssertionError(f"{path}: unsupported PNG filter {ft}")
        out[y * stride:(y + 1) * stride] = row
        prev = row
    return width, height, bytes(out)


def count_colors(width, height, rgb, wanted, stride_y=3):
    counts = {k: 0 for k in wanted}
    stride = width * 3
    for y in range(0, height, stride_y):
        base = y * stride
        row = rgb[base:base + stride]
        for x in range(0, width, 2):
            px = (row[x * 3], row[x * 3 + 1], row[x * 3 + 2])
            for name, color in wanted.items():
                if px == color:
                    counts[name] += 1
    return counts


def run(cmd, env=None):
    full_env = os.environ.copy()
    if env:
        full_env.update(env)
    print("+", " ".join(cmd), flush=True)
    r = subprocess.run(cmd, cwd=ROOT, env=full_env, text=True, capture_output=True)
    if r.returncode != 0:
        sys.stderr.write(r.stdout[-4000:] + "\n" + r.stderr[-4000:] + "\n")
        raise SystemExit(f"command failed: {' '.join(cmd)}")
    return r.stdout


def main():
    out = Path(tempfile.mkdtemp(prefix="acumen-v167-verify-"))
    print("fixtures ->", out)
    # 先编译测试，再离屏导出（release 档，与线上一致）
    run([
        "cargo", "test", "--release", "--offline", "-p", "acumen-stats",
        "chart::design_dump::dump_design_compare_fixtures", "--", "--exact", "--nocapture",
    ], env={"STATS_DUMP_DESIGN": "1", "STATS_DUMP_DIR": str(out)})

    checks = []

    def check(name, ok, detail=""):
        checks.append((name, bool(ok), str(detail)))
        print(("PASS" if ok else "FAIL"), name, detail)

    bar = out / "v167-bar.png"
    noav = out / "v167-bar-noav.png"
    cols = out / "v167-bar-cols.png"
    chars = out / "v167-bar-chars.png"
    ban = out / "v167-bar-ban.png"
    for f in [bar, noav, cols, chars, ban]:
        check(f"exists:{f.name}", f.is_file() and f.stat().st_size > 20_000,
              f"{(f.stat().st_size if f.is_file() else 0)}B")
        check(f"budget:{f.name}", f.is_file() and f.stat().st_size < 9 * 1024 * 1024)

    bw, bh, brgb = read_png_rgb(bar)
    nw, nh, _ = read_png_rgb(noav)
    cw, ch, _ = read_png_rgb(cols)
    xw, xh, _ = read_png_rgb(chars)
    banw, banh, _ = read_png_rgb(ban)

    # V1 画布高度公式：top_area 220 + rows×row_pitch 120 - row_gap 20 + padding 48
    check("height:bar_8_rows", bh == 220 + 8 * 120 - 20 + 48, bh)
    check("height:chars_5_rows", xh == 220 + 5 * 120 - 20 + 48, xh)
    check("height:ban_5_rows", banh == 220 + 5 * 120 - 20 + 48, banh)
    check("height:cols_8_rows", ch == bh, ch)
    check("height:noav_8_rows", nh == bh, nh)
    check("avatar_column_removed", bw - nw == 112, f"{bw}-{nw}")
    check("width_is_v167_native_canvas", bw > 1900 and cw > 1900, f"{bw}/{cw}")
    check("paper_corner", tuple(brgb[0:3]) == PAPER, tuple(brgb[0:3]))

    counts = count_colors(bw, bh, brgb, {"paper": PAPER, **PALETTE})
    check("paper_dominant", counts["paper"] > 100_000, counts["paper"])
    for name in ("bar", "track", "handle", "ink"):
        check(f"palette:{name}", counts[name] > 80, counts[name])

    # 性能基准（20 行默认榜）
    bench_out = run([
        "cargo", "test", "--release", "--offline", "-p", "acumen-stats",
        "v167_bar::tests::bench_render_speed_when_requested", "--", "--exact", "--nocapture",
    ], env={"STATS_BENCH": "1"})
    avg_ms = None
    for line in bench_out.splitlines():
        if "STATS_BENCH avg_ms=" in line:
            avg_ms = float(line.split("avg_ms=")[1].split()[0])
            print(line)
    check("bench_reported", avg_ms is not None, avg_ms)
    if avg_ms is not None:
        check("bench_under_100ms", avg_ms < 100.0, f"{avg_ms:.2}ms")

    failed = [c for c in checks if not c[1]]
    print(f"\n{'FAILED' if failed else 'OK'}: {len(checks) - len(failed)}/{len(checks)} checks passed; png dir {out}")
    if failed:
        for name, _, detail in failed:
            print("  FAIL", name, detail)
        sys.exit(1)


if __name__ == "__main__":
    main()
