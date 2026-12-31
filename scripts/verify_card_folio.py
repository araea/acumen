#!/usr/bin/env python3
"""离屏验证：OAI 回复卡片 · Lumen Folio 2030 原生直绘设计系统。

1. 离屏导出 8 类夹具 × 明暗两套 PNG/HTML/舞台镜像（`cargo test` 直写文件，不启动宿主、
   不打开浏览器），另导出 3 套展示字族方案对比（variants/）。
2. 解码 PNG 逐项校验：
   - 8-bit RGB、960 宽（480 版心 × 2 倍）、高度与排版一致；
   - 纸面 / 卡面 / 墨色 / 翡翠信号 / 朱砂印像素存在，明暗主题各自正确；
   - 右下微切角为纸面（签名几何真实生效）、圆角外为纸面、卡内为卡面；
   - 排版审计 0 违规（越界 / 文本重叠 / 字号下限 / 行宽超栏）。
3. 校验 HTML 镜像 / 舞台片段（同几何投影、无外链、品牌仅一次、隐藏诊断分类）。
4. release 基准（`CARD_BENCH=1`）：
   - 暖态单卡渲染均值断言 < 9ms、小卡（错误 / 提示词）< 5ms、并行吞吐 > 200 张/秒；
   - 与同机测得的 Lumen Ink 2027（Chromium CDP 暖态）基线对照，打印单卡 / 小卡 / 吞吐加速比。

运行：python3 scripts/verify_card_folio.py [--out DIR] [--skip-bench]
"""
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ARGS = sys.argv[1:]
OUT = Path(ARGS[ARGS.index("--out") + 1]).resolve() if "--out" in ARGS else Path(
    os.environ.get("TMPDIR") or (Path.home() / "tmp")
) / f"acumen-folio-verify-{os.getpid()}"
SKIP_BENCH = "--skip-bench" in ARGS

# 同机同夹具实测的旧链路（Lumen Ink 2027 · Chromium CDP 暖态）单卡截图耗时（ms）
CDP_BASELINE_MS = {
    "help": 482.1,
    "rooms": 392.5,
    "models": 410.3,
    "history": 420.6,
    "chat": 410.7,
    "error": 392.3,
    "prompt": 400.0,
}
CDP_MEAN_MS = sum(CDP_BASELINE_MS.values()) / len(CDP_BASELINE_MS)
CDP_CARDS_PER_S = 1000.0 / CDP_MEAN_MS

THEME = {
    "light": {
        "paper": (0xEB, 0xE7, 0xDD),
        "sheet": (0xFF, 0xFD, 0xF8),
        "ink": (0x14, 0x16, 0x1A),
        "accent": (0x0A, 0x7A, 0x5A),
        "accent2": (0x07, 0x5C, 0x45),
        "seal": (0xA8, 0x33, 0x24),
    },
    "dark": {
        "paper": (0x0C, 0x0F, 0x13),
        "sheet": (0x14, 0x19, 0x20),
        "ink": (0xF2, 0xF4, 0xF7),
        "accent": (0x46, 0xD9, 0xA0),
        "accent2": (0x86, 0xED, 0xC2),
        "seal": (0xE8, 0x83, 0x6C),
    },
}
FIXTURES = ["help", "rooms", "models", "history", "chat", "error", "prompt", "default_model"]

# WebUI 站点图标权威标记（res/console/index.html 内联 #i-logo，由 make-icons.py 生成）
def webui_logo_inner():
    html = (ROOT / "res/console/index.html").read_text(encoding="utf-8")
    m = re.search(r'<symbol id="i-logo" viewBox="0 0 64 64">(.*?)</symbol>', html, re.S)
    if not m:
        raise SystemExit("missing #i-logo symbol in res/console/index.html")
    return m.group(1)

WEBUI_LOGO = webui_logo_inner()
WEBUI_BRAND_TILE = f'<svg class="brand-tile" viewBox="0 0 64 64" aria-hidden="true">{WEBUI_LOGO}</svg>'


def verify_brand_tile(im, width, prefix):
    """左上角品牌磁贴与 WebUI 站点图标同源：几何 28px@(32,28)、翡翠 #007650 牌面、
    纸白明眸 #F7FEFA、薄荷瞳叶 #A7F3D0，无旧版深色渐变残留。"""
    scale = width / 480.0
    k = 28.0 * scale / 64.0
    x0, y0, side = 32.0 * scale, 28.0 * scale, 28.0 * scale

    def at(gx, gy):
        return pixel(im, int(round(x0 + gx * k)), int(round(y0 + gy * k)))

    tile_bg = at(8, 32)
    check(f"{prefix}:brand_tile_bg", near(tile_bg, (0, 118, 80), 8), tile_bg)
    check(f"{prefix}:brand_tile_corner_round", not near(at(1, 1), (0, 118, 80), 28), at(1, 1))
    check(f"{prefix}:brand_tile_corner_inside", near(at(10, 10), (0, 118, 80), 8), at(10, 10))
    pupil = at(32, 33.4)
    check(f"{prefix}:brand_tile_pupil", near(pupil, (167, 243, 208), 10), pupil)
    eye = at(32, 21.2)
    check(f"{prefix}:brand_tile_eye", near(eye, (247, 254, 250), 14), eye)
    green = mint = ink = total = 0
    for y in range(int(round(y0)), int(round(y0 + side))):
        for x in range(int(round(x0)), int(round(x0 + side))):
            c = pixel(im, x, y)
            total += 1
            if near(c, (0, 118, 80), 10):
                green += 1
            elif near(c, (167, 243, 208), 12):
                mint += 1
            elif near(c, (247, 254, 250), 12):
                ink += 1
    check(f"{prefix}:brand_tile_green_dominant", green / total > 0.45, f"{green}/{total}")
    check(f"{prefix}:brand_tile_mint_present", mint / total > 0.02, f"{mint}/{total}")
    check(f"{prefix}:brand_tile_ink_present", ink / total > 0.03, f"{ink}/{total}")


checks = []


def check(name, ok, detail=""):
    ok = bool(ok)
    checks.append({"name": name, "ok": ok, "detail": str(detail)[:240]})
    if not ok:
        print("FAIL", name, str(detail)[:240], file=sys.stderr)


def cargo_env():
    env = os.environ.copy()
    cache = Path(env.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
    env.setdefault("CARGO_TARGET_DIR", str(cache / "acumen-target"))
    env.setdefault("CARGO_NET_OFFLINE", "true")
    env.setdefault("SOURCE_DATE_EPOCH", "1767225600")
    return env


def run_cargo(args, env=None, timeout=1200):
    r = subprocess.run(["cargo", *args], cwd=ROOT, env=env or cargo_env(), capture_output=True, text=True, timeout=timeout)
    if r.returncode != 0:
        sys.stderr.write((r.stdout or "")[-2000:] + "\n" + (r.stderr or "")[-3000:] + "\n")
        raise SystemExit(f"cargo {' '.join(args)} failed")
    return (r.stdout or "") + (r.stderr or "")


def dump_fixtures(out: Path):
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    env = cargo_env()
    env["OAI_CARD_PREVIEW_DIR"] = str(out)
    env["OAI_CARD_VARIANTS"] = "1"
    run_cargo(
        ["test", "--locked", "--offline", "-q", "-p", "acumen-oai", "card::tests::write_preview_fixtures_when_requested", "--", "--exact"],
        env=env,
    )
    manifest = json.loads((out / "manifest.json").read_text())
    return manifest


def decode_png(path: Path):
    """解码 8-bit RGB/非隔行 PNG → (w, h, rows)。优先 Pillow（C 速度），否则纯标准库回退。"""
    data = path.read_bytes()
    assert data.startswith(b"\x89PNG\r\n\x1a\n"), f"{path}: bad signature"
    pos = 8
    w = h = depth = ctype = interlace = 0
    idat = bytearray()
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos:pos + 4])
        tag = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if tag == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif tag == b"IDAT":
            idat.extend(body)
        elif tag == b"IEND":
            break
    meta = {"w": w, "h": h, "depth": depth, "ctype": ctype, "interlace": interlace}
    try:
        from PIL import Image  # type: ignore

        im = Image.open(path).convert("RGB")
        return meta, im
    except Exception:
        pass
    assert depth == 8 and ctype == 2 and interlace == 0, f"{path}: unsupported PNG format {meta}"
    raw = zlib.decompress(bytes(idat))
    stride = w * 3
    rows = []
    prev = bytearray(stride)
    p = 0
    for _ in range(h):
        ft = raw[p]
        p += 1
        row = bytearray(raw[p:p + stride])
        p += stride
        if ft == 1:
            for i in range(3, stride):
                row[i] = (row[i] + row[i - 3]) & 0xFF
        elif ft == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif ft == 3:
            for i in range(stride):
                left = row[i - 3] if i >= 3 else 0
                row[i] = (row[i] + ((left + prev[i]) >> 1)) & 0xFF
        elif ft == 4:
            for i in range(stride):
                a = row[i - 3] if i >= 3 else 0
                b = prev[i]
                c = prev[i - 3] if i >= 3 else 0
                pa = abs(b - c)
                pb = abs(a - c)
                pc = abs(a + b - 2 * c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                row[i] = (row[i] + pr) & 0xFF
        rows.append(bytes(row))
        prev = row
    return meta, rows


def pixel(im, x, y):
    if isinstance(im, list):
        row = im[y]
        return (row[x * 3], row[x * 3 + 1], row[x * 3 + 2])
    return im.getpixel((x, y))


def near(c, target, tol=3):
    return all(abs(int(a) - int(b)) <= tol for a, b in zip(c, target))


def color_stats(im, w, h, colors, step=2):
    """一次遍历统计若干目标色的像素占比（Pillow 用 bytes 直读，纯 Python 回退逐点）。"""
    counts = {k: 0 for k in colors}
    total = 0
    if not isinstance(im, list):
        raw = im.tobytes()
        for y in range(0, h, step):
            base = y * w * 3
            for x in range(0, w, step):
                o = base + x * 3
                r, g, b = raw[o], raw[o + 1], raw[o + 2]
                total += 1
                for k, (tr, tg, tb) in colors.items():
                    if abs(r - tr) <= 3 and abs(g - tg) <= 3 and abs(b - tb) <= 3:
                        counts[k] += 1
    else:
        for y in range(0, h, step):
            row = im[y]
            for x in range(0, w, step):
                r, g, b = row[x * 3], row[x * 3 + 1], row[x * 3 + 2]
                total += 1
                for k, (tr, tg, tb) in colors.items():
                    if abs(r - tr) <= 3 and abs(g - tg) <= 3 and abs(b - tb) <= 3:
                        counts[k] += 1
    return counts, total


def verify_fixture_entries(out: Path, manifest):
    names = [f"{n}-{t}" for n in FIXTURES for t in ("light", "dark")]
    got = {(m["name"], m["theme"]): m for m in manifest}
    check("manifest:count", len(manifest) == len(names), f"{len(manifest)}/{len(names)}")
    for key in names:
        n, t = key.split("-")
        m = got.get((n, t))
        if not m:
            check(f"{key}:present", False, "missing manifest entry")
            continue
        png = out / m["png"]
        check(f"{key}:png_exists", png.is_file() and png.stat().st_size > 20_000, png)
        check(f"{key}:audit_zero", m["violations"] == 0, m["violations"])
        check(f"{key}:size_budget", 20_000 < m["bytes"] < 1_600_000, m["bytes"])
        html = out / m["html"]
        stage = out / m["stage_html"]
        check(f"{key}:html_exists", html.is_file(), html)
        check(f"{key}:stage_exists", stage.is_file(), stage)
        if html.is_file():
            h = html.read_text(encoding="utf-8")
            check(f"{key}:brand_once", h.count("brand-name") == 1 and ">知微</div>" in h, h.count("brand-name"))
            check(f"{key}:brand_tile_webui", WEBUI_BRAND_TILE in h, "brand-tile != WebUI #i-logo")
            check(f"{key}:brand_no_legacy_gradient", "url(#zw" not in h and "Gradient" not in h, "legacy gradient residue")
            check(f"{key}:no_external", "http://" not in h and "https://" not in h)
            check(f"{key}:taxonomy_hidden", '<span class="kicker-en">' in h)
            check(f"{key}:mirror_text", 'class="op t' in h, "")
            check(f"{key}:html_size", len(h) < 500_000, len(h))
        if stage.is_file():
            st = stage.read_text(encoding="utf-8")
            check(f"{key}:stage_motion", "data-band=" in st and "folio-rise" in st)
        # PNG 解码
        meta, im = decode_png(png)
        tw = THEME[t]
        check(f"{key}:png_format", meta["w"] == 960 and meta["depth"] == 8 and meta["ctype"] == 2 and meta["interlace"] == 0, meta)
        exp_h = int(m["height"])
        check(f"{key}:png_height", abs(meta["h"] - exp_h) <= 1, f"{meta['h']} vs {exp_h}")
        check(f"{key}:logical_height", abs(m["logical_height"] * 2 - m["height"]) <= 1.5, m["logical_height"])
        h = meta["h"]
        # 角点：纸面 / 圆角外纸面 / 圆角内卡面
        check(f"{key}:corner_paper", near(pixel(im, 0, 0), tw["paper"]), pixel(im, 0, 0))
        check(f"{key}:round_corner_outside_paper", near(pixel(im, 26, 26), tw["paper"], 6), pixel(im, 26, 26))
        check(f"{key}:round_corner_inside_sheet", near(pixel(im, 40, 56), tw["sheet"], 4), pixel(im, 40, 56))
        # 右下微切角：切角三角内应为纸面，邻近卡内为卡面
        card_bottom2 = h - 24  # 设备 px：页脚留白 12 逻辑 px
        cut_out = pixel(im, 934, card_bottom2 - 6)
        # 切角三角位于卡外纸面（叠有柔影，因此比纯纸面略深，但绝不是卡面）
        check(f"{key}:cut_corner_is_paper", near(cut_out, tw["paper"], 20) and not near(cut_out, tw["sheet"], 12), cut_out)
        in_card = pixel(im, 880, card_bottom2 - 16)
        check(f"{key}:inside_card_sheet", near(in_card, tw["sheet"], 4), in_card)
        # 调色板像素占比
        stats, total = color_stats(im, meta["w"], h, {"sheet": tw["sheet"], "ink": tw["ink"], "accent": tw["accent"], "accent2": tw["accent2"], "seal": tw["seal"], "paper": tw["paper"]})
        check(f"{key}:sheet_dominant", stats["sheet"] / total > 0.22, f"{stats['sheet']}/{total}")
        check(f"{key}:ink_present", stats["ink"] / total > 0.002, f"{stats['ink']}/{total}")
        accent_total = stats["accent"] + stats["accent2"]
        check(f"{key}:accent_present", accent_total > 10, accent_total)
        check(f"{key}:seal_present", stats["seal"] >= 12, stats["seal"])
        other = "dark" if t == "light" else "light"
        check(f"{key}:theme_isolation", not near(pixel(im, 0, 0), THEME[other]["paper"]), pixel(im, 0, 0))
        verify_brand_tile(im, meta["w"], key)


def verify_variants(out: Path):
    vj = out / "variants" / "variants.json"
    check("variants:json_exists", vj.is_file(), vj)
    if not vj.is_file():
        return
    rows = json.loads(vj.read_text())
    check("variants:count", len(rows) == 6, len(rows))
    for r in rows:
        check(f"variants:{r['fixture']}:{r['variant']}:audit", r["violations"] == 0, r["violations"])
        f = out / "variants" / r["file"]
        check(f"variants:{r['file']}:png", f.is_file() and f.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"), f)
    by = {}
    for r in rows:
        by.setdefault(r["fixture"], {})[r["variant"]] = r
    for fx, vs in by.items():
        hs = [v["height"] for v in vs.values()]
        check(f"variants:{fx}:same_height", max(hs) - min(hs) < 0.5, hs)


def parse_bench(out_text):
    m = re.search(r"CARD_BENCH\s+(.*)", out_text)
    if not m:
        return None
    line = m.group(1)
    nums = dict(re.findall(r"(\w+)=([0-9.]+)", line))
    per = []
    for pm in re.finditer(r'\("([a-z_]+)", ([0-9.]+), (\d+)\)', line):
        per.append({"name": pm.group(1), "ms": float(pm.group(2)), "bytes": int(pm.group(3))})
    return {
        "avg_ms": float(nums.get("avg_ms", "0")),
        "cold_first_ms": float(nums.get("cold_first_ms", "0")),
        "layout_avg_ms": float(nums.get("layout_avg_ms", "0")),
        "par_cards_per_s": float(nums.get("par_cards_per_s", "0")),
        "per": per,
    }


def run_bench():
    env = cargo_env()
    env["CARD_BENCH"] = "1"
    text = run_cargo(
        ["test", "--release", "--locked", "--offline", "-q", "-p", "acumen-oai", "card::tests::bench_render_speed_when_requested", "--", "--exact", "--nocapture"],
        env=env,
    )
    return parse_bench(text)


def main():
    t0 = time.time()
    manifest = dump_fixtures(OUT)
    verify_fixture_entries(OUT, manifest)
    verify_variants(OUT)

    speed = {}
    if not SKIP_BENCH:
        bench = run_bench()
        check("bench:parsed", bench is not None, "ok" if bench else "CARD_BENCH line missing")
        if bench:
            avg = bench["avg_ms"]
            layout = bench["layout_avg_ms"]
            per = {p["name"]: p["ms"] for p in bench["per"]}
            small = max(per.get("error", 99.0), per.get("prompt", 99.0))
            par = bench["par_cards_per_s"]
            e2e = avg + layout
            speed = {
                "baseline_cdp_mean_ms": round(CDP_MEAN_MS, 1),
                "render_avg_ms": round(avg, 2),
                "render_cold_first_ms": round(bench["cold_first_ms"], 2),
                "layout_avg_ms": round(layout, 2),
                "e2e_avg_ms": round(e2e, 2),
                "small_card_max_ms": round(small, 2),
                "par_cards_per_s": round(par, 1),
                "speedup_render_avg": round(CDP_MEAN_MS / avg, 1),
                "speedup_e2e_avg": round(CDP_MEAN_MS / e2e, 1),
                "speedup_small_card": round(CDP_BASELINE_MS["error"] / small, 1),
                "speedup_throughput": round(par / CDP_CARDS_PER_S, 1),
                "avg_png_bytes": round(sum(p["bytes"] for p in bench["per"]) / max(1, len(bench["per"]))),
                "per": bench["per"],
            }
            check("bench:render_avg", avg < 9.0, avg)
            check("bench:small_cards", small < 5.0, small)
            check("bench:cold_first", bench["cold_first_ms"] < 150.0, bench["cold_first_ms"])
            check("bench:throughput", par > 200.0, par)
            check("bench:speedup_small_ge_80x", CDP_BASELINE_MS["error"] / small >= 80.0, CDP_BASELINE_MS["error"] / small)
            check("bench:speedup_throughput_ge_100x", par / CDP_CARDS_PER_S >= 100.0, par / CDP_CARDS_PER_S)

    passed = sum(1 for c in checks if c["ok"])
    summary = {"passed": passed, "total": len(checks), "out": str(OUT), "secs": round(time.time() - t0, 1), "speed": speed, "checks": checks}
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    if passed != len(checks):
        sys.exit(1)


if __name__ == "__main__":
    main()
