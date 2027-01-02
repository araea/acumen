#!/usr/bin/env python3
"""离屏验证：AI 资讯插件 v2 · AIHOT API v2.0.0 适配 + Lumen Folio 2030「资讯刊本」原生直绘。

1. `cargo test -p acumen-ai-news`：解析器 / 去重 / 额度重置状态机 / 卡片排版审计与镜像全量单测。
2. 离屏导出全场景夹具（速报/搜索/日报/周报/月报/热点/事件详情/模型榜/价格榜/性价比/开源/
   国产/厂商榜/厂商详情/型号详情/额度重置/额度重置提醒/Token 羊毛/行业月报）× 明暗两套，
   以及展示字族三方案对比；不启动宿主、不打开浏览器。
3. 解码 PNG 逐项校验：尺寸、晨纸/夜墨调色板、发丝与翡翠/朱砂印章像素、右下微切角、
   HTML 镜像品牌唯一且无外链脚本、排版审计 0 违规。
4. release 基准（AI_NEWS_CARD_BENCH=1）：暖态单卡 < 30ms、小卡 < 15ms、冷首卡 < 600ms、
   4 线程吞吐 > 50 张/秒；并对照旧链路实测基线打印加速比（旧 CDP 暖态 415.5ms/卡；
   12.18.0 实测卡片任务：速报 4358ms、日报 9138ms）。
5. 清单契约：插件清单与 Cargo 包版本一致，新增指令/配置/面板动作、已撤销 screenshot 权限与浏览器截图依赖。

运行：python3 scripts/verify_ai_news.py [--out DIR] [--skip-bench] [--live-smoke]
"""
import gzip
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import tomllib
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ARGS = sys.argv[1:]
OUT = Path(ARGS[ARGS.index("--out") + 1]).resolve() if "--out" in ARGS else Path(
    os.environ.get("TMPDIR") or (Path.home() / "tmp")
) / f"acumen-ai-news-verify-{os.getpid()}"
SKIP_BENCH = "--skip-bench" in ARGS
LIVE_SMOKE = "--live-smoke" in ARGS

# 同机实测旧链路基线（ms）
CDP_BASELINE_MS = 415.5
OLD_JOB_BRIEF_MS = 4358.0
OLD_JOB_DAILY_MS = 9138.0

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

FIXTURES = [
    "brief", "search", "daily", "weekly", "monthly", "hot", "story", "story_digest",

    "board_models", "board_prices", "board_value", "board_open", "board_domestic",
    "board_providers", "provider_detail", "model_detail", "resets", "reset_alert",
    "free_tokens", "research",
]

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


def run_cargo(args, env=None, timeout=1800):
    r = subprocess.run(["cargo", *args], cwd=ROOT, env=env or cargo_env(), capture_output=True, text=True, timeout=timeout)
    if r.returncode != 0:
        sys.stderr.write((r.stdout or "")[-2500:] + "\n" + (r.stderr or "")[-3500:] + "\n")
        raise SystemExit(f"cargo {' '.join(args)} failed")
    return (r.stdout or "") + (r.stderr or "")


def run_unit_tests():
    text = run_cargo(["test", "--locked", "--offline", "-q", "-p", "acumen-ai-news"])
    m = re.search(r"test result: ok\. (\d+) passed; (\d+) failed", text)
    check("unit:cargo_test_pass", m is not None and m.group(1) and int(m.group(1)) >= 34, m.group(0) if m else text[-200:])
    if m:
        checks.append({"name": "unit:count", "ok": True, "detail": f"{m.group(1)} passed"})


def dump_fixtures():
    if OUT.exists():
        shutil.rmtree(OUT)
    OUT.mkdir(parents=True)
    env = cargo_env()
    env["AI_NEWS_CARD_PREVIEW_DIR"] = str(OUT)
    env["AI_NEWS_CARD_VARIANTS"] = "1"
    run_cargo(
        ["test", "--release", "--locked", "--offline", "-q", "-p", "acumen-ai-news",
         "card::tests::write_preview_fixtures_when_requested", "--", "--exact"],
        env=env,
    )
    return json.loads((OUT / "manifest.json").read_text())


def decode_png(path):
    from PIL import Image  # type: ignore

    data = path.read_bytes()
    assert data.startswith(b"\x89PNG\r\n\x1a\n"), f"{path}: bad signature"
    pos = 8
    w = h = depth = ctype = interlace = 0
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos:pos + 4])
        tag = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if tag == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif tag == b"IEND":
            break
    im = Image.open(path).convert("RGB")
    return {"w": w, "h": h, "depth": depth, "ctype": ctype, "interlace": interlace}, im


def near(c, target, tol=3):
    return all(abs(int(a) - int(b)) <= tol for a, b in zip(c, target))


def pixel(im, x, y):
    return im.getpixel((x, y))


def color_stats(im, w, h, colors, step=2):
    counts = {k: 0 for k in colors}
    total = 0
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
    return counts, total


def verify_fixtures(manifest):
    got = {}
    for m in manifest:
        got.setdefault((m["name"], m["theme"]), []).append(m)
    for fx in FIXTURES:
        for t in ("light", "dark"):
            entries = sorted(got.get((fx, t), []), key=lambda m: m["page"])
            check(f"{fx}:{t}:present", len(entries) >= 1, len(entries))
            for m in entries[:6]:
                key = f"{fx}:{t}:p{m['page']}"
                png = OUT / m["png"]
                check(f"{key}:png_exists", png.is_file() and png.stat().st_size > 15_000, png)
                check(f"{key}:audit_zero", m["audit_violations"] == 0, m["audit_violations"])
                check(f"{key}:size_budget", 15_000 < m["png_bytes"] < 2_400_000, m["png_bytes"])
                html_path = OUT / m["html"]
                check(f"{key}:html_exists", html_path.is_file(), html_path)
                if html_path.is_file():
                    h = html_path.read_text(encoding="utf-8")
                    check(f"{key}:brand_once", h.count("brand-name") == 1, h.count("brand-name"))
                    check(f"{key}:brand_tile_webui", WEBUI_BRAND_TILE in h, "brand-tile != WebUI #i-logo")
                    check(f"{key}:brand_no_legacy_gradient", "url(#zw" not in h and "Gradient" not in h, "legacy gradient residue")
                    for needle in ('src="http', 'href="http', "<link", "url(http", "@import", "<script"):
                        check(f"{key}:mirror_clean:{needle}", needle not in h, needle)
                    check(f"{key}:mirror_text", 'class="op t' in h, len(h))
                    check(f"{key}:html_size", len(h) < 600_000, len(h))
                if not png.is_file():
                    continue
                meta, im = decode_png(png)
                tw = THEME[t]
                exp_w = int(round(480 * m["scale"]))
                check(f"{key}:png_format", meta["w"] == exp_w and meta["depth"] == 8 and meta["ctype"] == 2 and meta["interlace"] == 0, f"{meta} exp_w={exp_w}")
                check(f"{key}:png_height", abs(meta["h"] - int(m["height"])) <= 1, f"{meta['h']} vs {m['height']}")
                check(f"{key}:logical_height", abs(m["logical_height"] * m["scale"] - m["height"]) <= 1.5, m["logical_height"])
                w, hh = meta["w"], meta["h"]
                check(f"{key}:corner_paper", near(im.getpixel((0, 0)), tw["paper"]), im.getpixel((0, 0)))
                check(f"{key}:corner_sheet", near(im.getpixel((w // 2, 120)), tw["sheet"], 4), im.getpixel((w // 2, 120)))
                # 右下微切角（切角三角内应回到纸面，邻近卡内为卡面）
                card_bottom = hh - int(24 * m["scale"] / 2.0)
                cut_out = im.getpixel((w - int(26 * m["scale"] / 2.0), card_bottom - 4))
                check(f"{key}:cut_corner_is_paper", near(cut_out, tw["paper"], 24) and not near(cut_out, tw["sheet"], 10), cut_out)
                in_card = im.getpixel((w - int(80 * m["scale"] / 2.0), card_bottom - 16))
                check(f"{key}:inside_card_sheet", near(in_card, tw["sheet"], 4), in_card)
                stats, total = color_stats(
                    im, w, hh,
                    {"sheet": tw["sheet"], "ink": tw["ink"], "accent": tw["accent"],
                     "accent2": tw["accent2"], "seal": tw["seal"], "paper": tw["paper"]},
                )
                check(f"{key}:sheet_dominant", stats["sheet"] / total > 0.18, f"{stats['sheet']}/{total}")
                check(f"{key}:ink_present", stats["ink"] / total > 0.0015, f"{stats['ink']}/{total}")
                check(f"{key}:accent_present", stats["accent"] + stats["accent2"] > 10, stats["accent"] + stats["accent2"])
                check(f"{key}:seal_present", stats["seal"] >= 12, stats["seal"])
                other = "dark" if t == "light" else "light"
                check(f"{key}:theme_isolation", not near(im.getpixel((0, 0)), THEME[other]["paper"]), im.getpixel((0, 0)))
                verify_brand_tile(im, meta["w"], key)


def verify_variants():
    vj = OUT / "variants.json"
    check("variants:json_exists", vj.is_file(), vj)
    if not vj.is_file():
        return
    rows = json.loads(vj.read_text())
    check("variants:count", len(rows) == 3, len(rows))
    for r in rows:
        f = OUT / r["png"]
        check(f"variants:{r['variant']}:audit", r["audit_violations"] == 0, r["audit_violations"])
        check(f"variants:{r['variant']}:png", f.is_file() and f.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"), f)
    print("[variants]", ", ".join(f"{r['variant']}:h={r['height']:.1f},bytes={r['png_bytes']}" for r in rows))


def run_bench():
    env = cargo_env()
    env["AI_NEWS_CARD_BENCH"] = "1"
    text = run_cargo(
        ["test", "--release", "--locked", "--offline", "-q", "-p", "acumen-ai-news",
         "card::tests::bench_render_speed_when_requested", "--", "--exact", "--nocapture"],
        env=env,
    )
    m = re.search(r"AI_NEWS_CARD_BENCH (\{.*\})", text)
    if not m:
        return None
    return json.loads(m.group(1))


def verify_bench(bench):
    check("bench:parsed", bench is not None, "ok" if bench else "AI_NEWS_CARD_BENCH line missing")
    if not bench:
        return {}
    by = {f["name"]: f for f in bench["fixtures"]}
    mean_ms = bench["mean_ms"]
    brief = by.get("brief", {}).get("mean_ms", 999.0)
    daily = by.get("daily", {}).get("mean_ms", 999.0)
    small = by.get("reset_alert", {}).get("mean_ms", 999.0)
    check("bench:warm_mean_lt_30ms", mean_ms < 30.0, mean_ms)
    check("bench:brief_lt_35ms", brief < 35.0, brief)
    check("bench:small_lt_15ms", small < 15.0, small)
    check("bench:cold_first_lt_600ms", bench["cold_first_ms"] < 600.0, bench["cold_first_ms"])
    check("bench:parallel_gt_50cps", bench["cards_per_sec"] > 50.0, bench["cards_per_sec"])
    cdp_speedup = CDP_BASELINE_MS / mean_ms if mean_ms else 0
    old_brief_speedup = OLD_JOB_BRIEF_MS / brief if brief else 0
    old_daily_speedup = OLD_JOB_DAILY_MS / daily if daily else 0
    check("bench:speedup_vs_cdp_warm_gt_10x", cdp_speedup > 10.0, round(cdp_speedup, 1))
    check("bench:speedup_vs_old_brief_job_gt_100x", old_brief_speedup > 100.0, round(old_brief_speedup, 1))
    check("bench:speedup_vs_old_daily_job_100x", old_daily_speedup > 100.0, round(old_daily_speedup, 1))
    print(
        f"[bench] mean={mean_ms:.2f}ms brief={brief:.2f}ms daily={daily:.2f}ms small={small:.2f}ms "
        f"cold={bench['cold_first_ms']:.1f}ms par={bench['cards_per_sec']:.1f}/s | "
        f"vs CDP warm ×{cdp_speedup:.1f} · vs 旧速报任务 ×{old_brief_speedup:.0f} · vs 旧日报任务 ×{old_daily_speedup:.0f}"
    )
    return {
        "mean_ms": mean_ms, "brief_ms": brief, "daily_ms": daily, "small_ms": small,
        "cold_first_ms": bench["cold_first_ms"], "cards_per_sec": bench["cards_per_sec"],
        "speedup_vs_cdp_warm": round(cdp_speedup, 1),
        "speedup_vs_old_brief_job": round(old_brief_speedup, 1),
        "speedup_vs_old_daily_job": round(old_daily_speedup, 1),
        "brief_png_bytes": bench.get("cold_png_bytes"),
    }


def verify_manifest():
    mf = json.loads((ROOT / "crates/plugins/ai-news/manifest.json").read_text(encoding="utf-8"))
    cargo_path = ROOT / "crates/plugins/ai-news/Cargo.toml"
    cargo = tomllib.loads(cargo_path.read_text(encoding="utf-8"))
    manifest_version = mf.get("version")
    cargo_version = cargo.get("package", {}).get("version")
    check("manifest:version", bool(re.fullmatch(r"\d+\.\d+\.\d+", str(manifest_version or ""))), manifest_version)
    check("manifest:cargo_version", cargo_version == manifest_version, f"{cargo_version!r} != {manifest_version!r}")
    check("manifest:no_screenshot_perm", "screenshot" not in mf["permissions"], mf["permissions"])
    names = [c["name"] for c in mf["commands"]]
    for need in ["ai资讯", "ai搜索", "ai热点", "ai日报", "ai周报", "ai月报", "ai模型榜", "ai价格榜",
                 "ai重置", "ai模型", "ai厂商", "ai羊毛", "ai研究", "ai推送", "ai实时", "ai分类", "ai静默"]:
        check(f"manifest:cmd:{need}", need in names, names)
    cfg = {c["key"]: c for c in mf["config"]}
    for key, default in [("hourly_request_budget", 120), ("free_tokens_max_items", 18), ("card_scale", 2),
                         ("poll_seconds", 60), ("reset_check_minutes", 10), ("limit", 10)]:
        check(f"manifest:cfg:{key}", key in cfg and cfg[key].get("default") == default, cfg.get(key, {}).get("default"))
    check("manifest:cfg:poll_min_60", cfg["poll_seconds"].get("min") == 60, cfg["poll_seconds"].get("min"))
    check("manifest:cfg:reset_min_10", cfg["reset_check_minutes"].get("min") == 10, cfg["reset_check_minutes"].get("min"))
    check("manifest:cfg:limit_max_100", cfg["limit"].get("max") == 100, cfg["limit"].get("max"))
    acts = [a["id"] for p in mf["panels"] if p["id"] == "news_console" for a in p["actions"]]
    for need in ["poll_now", "digest_now", "run_slot_now", "resets_now", "reset_seen"]:
        check(f"manifest:panel_action:{need}", need in acts, acts)
    blob = json.dumps(mf, ensure_ascii=False)
    check("manifest:no_m3e_mentions", "M3E" not in blob, "M3E")
    src = (ROOT / "crates/plugins/ai-news/src").is_dir()
    check("src:exists", src)
    for p in (ROOT / "crates/plugins/ai-news/src").glob("*.rs"):
        txt = p.read_text(encoding="utf-8")
        check(f"src:{p.name}:no_screenshot_service", "screenshot_html" not in txt, p.name)
        check(f"src:{p.name}:no_cdp", "cdp" not in txt.lower() or "no cdp" in txt.lower(), p.name)
    check("res:old_css_removed", not (ROOT / "crates/plugins/ai-news/res/cards").exists(), "res/cards")
    return mf


def live_smoke():
    url = "https://aihot.news/api/v1/items?mode=selected&window=24h&by=timeline&limit=2"
    req = urllib.request.Request(url, headers={"User-Agent": "aihot-api/2.0.0", "Accept-Encoding": "gzip", "Accept": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            raw = r.read()
            if r.headers.get("Content-Encoding") == "gzip":
                raw = gzip.decompress(raw)
            v = json.loads(raw)
        items = v.get("items", [])
        ok = len(items) >= 1 and all("id" in it and "links" in it for it in items)
        check("live:items_v2", ok, f"{len(items)} items")
    except Exception as e:  # noqa: BLE001
        check("live:items_v2", False, str(e))


def main():
    t0 = time.time()
    run_unit_tests()
    manifest = dump_fixtures()
    names = sorted({m["name"] for m in manifest})
    check("fixtures:families", len(names) >= len(FIXTURES), f"{len(names)} families / {len(manifest)} pages")
    verify_fixtures(manifest)
    verify_variants()
    verify_manifest()
    summary = {}
    if not SKIP_BENCH:
        summary = verify_bench(run_bench())
    if LIVE_SMOKE:
        live_smoke()
    passed = sum(1 for c in checks if c["ok"])
    failed = [c for c in checks if not c["ok"]]
    report = {
        "ok": not failed,
        "passed": passed,
        "total": len(checks),
        "failed": failed[:20],
        "fixtures": len(manifest),
        "families": names,
        "bench": summary,
        "elapsed_secs": round(time.time() - t0, 2),
    }
    (OUT / "verify-report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n")
    print(f"verify_ai_news: {passed}/{len(checks)} checks passed in {report['elapsed_secs']}s (out={OUT})")
    if failed:
        for c in failed[:10]:
            print("  FAIL", c["name"], c["detail"], file=sys.stderr)
        sys.exit(1)


if __name__ == "__main__":
    main()
