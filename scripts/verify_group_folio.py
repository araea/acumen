#!/usr/bin/env python3
"""离屏验证：群务刊本（潜水清理 + 入群欢迎）Lumen Folio 2030 原生回复卡片。

1. 运行两插件全部单测（含排版审计 0 违规、分页不丢条目、长昵称/长头衔夹具）。
2. 离屏导出明暗两套 PNG + HTML 镜像夹具。
3. 逐张解码 PNG：毛边纸面、卡面、品牌磁贴翡翠、朱砂印、960 宽（2×）；镜像无脚本/外链且品牌只出现一次。
4. 静态断言：lurker 已脱离浏览器截图（manifest 无 screenshot 权限、源码无 screenshot_html/CDP 调用）。
5. 设计三方案对比（展示字族）：三方案高度/体积/0 违规。
6. release 基准：单页出图均值、布局耗时、并行吞吐，与 CDP 暖态基线对比。

运行：python3 scripts/verify_group_folio.py [--out DIR] [--skip-bench]
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
from verify_card_folio import decode_png, near, pixel  # noqa: E402

ARGS = sys.argv[1:]
OUT = (
    Path(ARGS[ARGS.index("--out") + 1]).resolve()
    if "--out" in ARGS
    else Path(os.environ.get("TMPDIR") or (Path.home() / "tmp"))
    / f"acumen-group-folio-verify-{os.getpid()}"
)
SKIP_BENCH = "--skip-bench" in ARGS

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


def run_cargo(args, env=None, timeout=900):
    r = subprocess.run(
        ["cargo", *args], cwd=ROOT, env=env or cargo_env(), capture_output=True, text=True, timeout=timeout
    )
    if r.returncode != 0:
        sys.stderr.write((r.stdout or "")[-2000:] + "\n" + (r.stderr or "")[-3000:] + "\n")
        raise SystemExit(f"cargo {' '.join(args)} failed")
    return (r.stdout or "") + (r.stderr or "")


THEMES = {
    "light": {
        "paper": (0xEB, 0xE7, 0xDD),
        "sheet": (0xFF, 0xFD, 0xF8),
        "seal": (0xA8, 0x33, 0x24),
        "brand": (0x00, 0x76, 0x50),
        "accent": (0x0A, 0x7A, 0x5A),
    },
    "dark": {
        "paper": (0x0C, 0x0F, 0x13),
        "sheet": (0x14, 0x19, 0x20),
        "seal": (0xE8, 0x83, 0x6C),
        "brand": (0x00, 0x76, 0x50),
        "accent": (0x46, 0xD9, 0xA0),
    },
}


def count_near(im, w, h, target, tol=4, step=3):
    raw = im.tobytes()
    tr, tg, tb = target
    n = 0
    for y in range(0, h, step):
        base = y * w * 3
        for x in range(0, w, step):
            o = base + x * 3
            if abs(raw[o] - tr) <= tol and abs(raw[o + 1] - tg) <= tol and abs(raw[o + 2] - tb) <= tol:
                n += 1
    total = ((h + step - 1) // step) * ((w + step - 1) // step)
    return n, total


def verify_png(path: Path, label: str, theme: str):
    meta, im = decode_png(path)
    w, h = meta["w"], meta["h"]
    check(f"{label}:size", w == 960 and h > 600, f"{w}x{h}")
    c = THEMES[theme]
    check(f"{label}:paper_corner", near(pixel(im, 3, 3), c["paper"], 6), pixel(im, 3, 3))
    # 卡片圆角 24 逻辑 px（2×=48px），取右上圆角内、顶栏留白处的卡面像素
    inside = pixel(im, w - 60, 60)
    check(f"{label}:sheet_inside", near(inside, c["sheet"], 8), inside)
    # 右下 45° 微切角（14 逻辑 px）三角内为纸面
    cut = pixel(im, w - 30, h - 30)
    check(f"{label}:cut_corner_paper", near(cut, c["paper"], 6), cut)
    seal_n, total = count_near(im, w, h, c["seal"], 10)
    check(f"{label}:seal_present", seal_n > 4, f"{seal_n}/{total}")
    brand_n, _ = count_near(im, w, h, c["brand"], 6)
    check(f"{label}:brand_tile_present", brand_n > 10, brand_n)
    acc_n, _ = count_near(im, w, h, c["accent"], 8)
    check(f"{label}:accent_signal_present", acc_n > 8, acc_n)


def verify_html(path: Path, label: str, needles):
    html = path.read_text(encoding="utf-8")
    check(f"{label}:html_brand_once", html.count("brand-name") == 1, html.count("brand-name"))
    check(f"{label}:html_no_script", "<script" not in html and "src=\"http" not in html, "")
    check(f"{label}:html_needles", all(n in html for n in needles), needles)


def dump_fixtures(out: Path):
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    env = cargo_env()
    env["LURKER_CARD_PREVIEW_DIR"] = str(out / "lurker")
    env["WELCOME_CARD_PREVIEW_DIR"] = str(out / "welcome")
    run_cargo(
        [
            "test",
            "-q",
            "--offline",
            "-p",
            "acumen-lurker",
            "-p",
            "acumen-welcome",
            "card::tests::write_preview_fixtures_when_requested",
        ],
        env=env,
    )
    manifest = json.loads((out / "lurker" / "manifest.json").read_text())
    return manifest


def main():
    t0 = time.time()
    OUT.mkdir(parents=True, exist_ok=True)
    # 1) 全量单测
    log = run_cargo(["test", "--offline", "-p", "acumen-lurker", "-p", "acumen-welcome"])
    passed = sum(int(m.group(1)) for m in re.finditer(r"(\d+) passed", log))
    failed = sum(int(m.group(1)) for m in re.finditer(r"(\d+) failed", log))
    check("unit_tests_all_pass", passed >= 18 and failed == 0, f"{passed} passed / {failed} failed")

    # 2) 夹具导出
    manifest = dump_fixtures(OUT)
    for entry in manifest:
        png = OUT / "lurker" / entry["png"]
        html = OUT / "lurker" / entry["html"]
        check(f"lurker:{entry['png']}:audit", entry["audit_violations"] == 0, entry["audit_violations"])
        verify_png(png, f"lurker-{entry['name']}-{entry['theme']}-p{entry['page']}", entry["theme"])
        verify_html(html, f"lurker-{entry['name']}-{entry['theme']}-p{entry['page']}", ["潜水清理"])
    welcome_pngs = sorted((OUT / "welcome").glob("*.png"))
    check("welcome:fixture_count", len(welcome_pngs) >= 6, len(welcome_pngs))
    for png in welcome_pngs:
        theme = "dark" if png.stem.endswith("-dark") else "light"
        name = png.stem.split("-")[0]
        verify_png(png, f"welcome-{png.stem}", theme)
        needles = ["入群欢迎"]
        if name == "records":
            needles.append("验证未通过留档")
        if name == "plan":
            needles.append("待确认")
        verify_html(png.with_suffix(".html"), f"welcome-{png.stem}", needles)

    # 3) 静态断言：脱离浏览器截图
    mf = json.loads((ROOT / "crates/plugins/lurker/manifest.json").read_text(encoding="utf-8"))
    check("lurker:no_screenshot_permission", "screenshot" not in mf.get("permissions", []), mf.get("permissions"))
    lurker_src = "\n".join(p.read_text(encoding="utf-8") for p in (ROOT / "crates/plugins/lurker/src").glob("*.rs"))
    check("lurker:no_screenshot_html", "screenshot_html" not in lurker_src and "screenshot_html_full" not in lurker_src, "")
    welcome_src = "\n".join(p.read_text(encoding="utf-8") for p in (ROOT / "crates/plugins/welcome/src").glob("*.rs"))
    check("welcome:no_screenshot_html", "screenshot_html" not in welcome_src, "")
    check("lurker:manifest_version", mf.get("version") == "2.2.0", mf.get("version"))
    wmf = json.loads((ROOT / "crates/plugins/welcome/manifest.json").read_text(encoding="utf-8"))
    check("welcome:manifest_version", wmf.get("version") == "2.2.0", wmf.get("version"))

    # 4) 字族三方案对比
    env = cargo_env()
    env["LURKER_CARD_VARIANTS"] = str(OUT / "variants")
    run_cargo(
        [
            "test",
            "--release",
            "--offline",
            "-q",
            "-p",
            "acumen-lurker",
            "card::tests::write_variants_when_requested",
            "--",
            "--exact",
        ],
        env=env,
    )
    variants = json.loads((OUT / "variants" / "variants.json").read_text())
    check("variants:three", len(variants) == 3, len(variants))
    check("variants:audit_zero", all(v["audit_violations"] == 0 for v in variants), variants)
    check("variants:same_height", len({v["logical_height"] for v in variants}) == 1, variants)

    # 5) 基准
    speed = {}
    if not SKIP_BENCH:
        env2 = cargo_env()
        env2["LURKER_CARD_BENCH"] = "1"
        out = run_cargo(
            [
                "test",
                "--release",
                "--offline",
                "-p",
                "acumen-lurker",
                "card::tests::bench_render_speed_when_requested",
                "--",
                "--exact",
                "--nocapture",
            ],
            env=env2,
        )
        m = re.search(r"LURKER_CARD_BENCH (\{.*?\})", out)
        check("bench:line_found", bool(m), out[-200:])
        if m:
            speed = json.loads(m.group(1))
            cdp = 415.5
            speed["cdp_single_speedup"] = round(cdp / max(speed["mean_ms"], 0.01), 1)
            check("bench:mean_ms<20", speed["mean_ms"] < 20.0, speed)
            check("bench:layout_ms<10", speed["layout_ms"] < 10.0, speed)
            check("bench:throughput>30", speed["throughput_per_s"] > 30.0, speed)
            check("bench:speedup>20x", speed["cdp_single_speedup"] > 20.0, speed)

    passed_n = sum(1 for c in checks if c["ok"])
    summary = {
        "passed": passed_n,
        "total": len(checks),
        "out": str(OUT),
        "secs": round(time.time() - t0, 1),
        "variants": variants,
        "bench": speed,
        "checks": checks,
    }
    if os.environ.get("GROUP_FOLIO_REPORT"):
        Path(os.environ["GROUP_FOLIO_REPORT"]).write_text(
            json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    sys.exit(0 if passed_n == len(checks) else 1)


if __name__ == "__main__":
    main()
