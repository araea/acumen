#!/usr/bin/env python3
"""12.0.0 Lumen 控制台静态契约：构建产物、令牌生成、图标哈希、主题对比度全量校验与性能预算。

浏览器级行为由 scripts/ui_v12_audit.mjs 与 scripts/ui_prod_check.mjs 负责（夹具/生产实测并落盘 JSON）；
本测试保证仓库在不启动浏览器时也能验证产物一致性与体积预算，避免构建漂移。
"""
import gzip
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "res/console-src"
OUT = ROOT / "res/console"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:300]})
    if not cond:
        raise AssertionError(f"{name} :: {detail}")


def run(cmd):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, timeout=180)


def main():
    version = re.search(r'^version = "([^"]+)"', (ROOT / "crates/host/Cargo.toml").read_text(encoding="utf-8"), re.M).group(1)
    ok("ui.version_12", version == "12.6.0", version)

    index = (OUT / "index.html").read_text(encoding="utf-8")
    ok("ui.index_shell_refs", all(f"{n}?v={version}" in index for n in ("console.css", "app.js"))
       and f"acumen-console-{version}" in (OUT / "sw.js").read_text(encoding="utf-8"), version)
    ok("ui.index_sprite_injected", "<!--SPRITE-->" not in index and 'id="i-logo"' in index and index.count('id="i-') >= 70)
    ok("ui.index_prepaint", "acumen.appearance.v1" in index and "dataset.cap" in index and index.index("dataset.cap") < index.index('rel="stylesheet"'))
    ok("ui.index_no_legacy_assets", "app.css" not in index and "workspace.js" not in index)
    ok("ui.legacy_files_removed", not (SRC / "app.js").exists() and not (SRC / "app.css").exists() and not (OUT / "app.css").exists() and not (OUT / "workspace.js").exists())
    ok("ui.style_layers", sorted(p.name for p in (SRC / "styles").glob("*.css")) == ["base.css", "compat.css", "components.css", "overlay.css", "pages.css", "shell.css", "tokens.css"])
    build = (ROOT / "scripts/build_console.mjs").read_text(encoding="utf-8")
    ok("ui.css_layer_order", re.search(r"CSS_ORDER\s*=\s*\[([^\]]+)\]", build).group(1).replace("'", "").replace(" ", "").replace("\n", "") == "tokens.css,base.css,components.css,shell.css,overlay.css,pages.css,compat.css")

    sizes = {}
    for name, raw_budget, gz_budget in (("console.css", 130_000, 25_000), ("app.js", 450_000, 135_000), ("theme.js", 12_000, 6_000), ("sw.js", 3_000, 1_500)):
        data = (OUT / name).read_bytes()
        sizes[name] = (len(data), len(gzip.compress(data, 9)))
        ok(f"ui.budget_{name}", len(data) <= raw_budget and len(gzip.compress(data, 9)) <= gz_budget, sizes[name])

    manifest = json.loads((OUT / "manifest.webmanifest").read_text(encoding="utf-8"))
    ok("ui.manifest_theme_colors", manifest["theme_color"] == "#f4f4f2" and manifest["color_scheme_dark"]["theme_color"] == "#0a0b0c"
       and manifest["background_color"] == "#f4f4f2", (manifest["theme_color"], manifest["color_scheme_dark"]))

    tokens = run([sys.executable, "scripts/make-console-tokens.py", "--check"])
    ok("ui.tokens_generated_in_sync", tokens.returncode == 0, tokens.stdout.strip()[-200:])
    icons = run([sys.executable, "scripts/make-icons.py", "--check"])
    ok("ui.icons_in_sync", icons.returncode == 0 and "'mismatch': []" in icons.stdout, icons.stdout.strip()[-200:])
    contrast = run(["node", "scripts/theme_contrast_v12.mjs"])
    ok("ui.theme_contrast_all_combos", contrast.returncode == 0, (contrast.stdout or contrast.stderr).strip()[-200:])
    cdoc = json.loads((ROOT / "docs/theme-contrast-12.0.0.json").read_text(encoding="utf-8"))
    ok("ui.theme_contrast_evidence", cdoc.get("ok") is True and cdoc.get("violations") == 0 and cdoc.get("pairs_checked", 0) >= 13000 and cdoc.get("min_ratio", 0) >= 4.5,
       {k: cdoc.get(k) for k in ("states", "pairs_checked", "violations", "min_ratio")})

    for doc, key in (("docs/design-12.0.0-compare.json", "schemes"), ("docs/ui-v12-results.json", "results")):
        path = ROOT / doc
        if path.exists():
            data = json.loads(path.read_text(encoding="utf-8"))
            ok(f"ui.evidence_{Path(doc).stem}", bool(data.get(key)), len(data.get(key) or []))

    out = ROOT / "docs/ui-v12-static.json"
    out.write_text(json.dumps({"ok": True, "count": len(RESULTS), "results": RESULTS, "sizes": sizes}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"OK: ui_v12 static contract {len(RESULTS)}/{len(RESULTS)}")


if __name__ == "__main__":
    main()
