#!/usr/bin/env python3
"""GLES 卡片图真实 Chromium 视觉回归：先生成样张，再验证边界/对比度/短码/行对齐并输出 JSON。"""
import json, os, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "crates/plugins/gles/.work"
OUT = ROOT / "docs/gles-card-results.json"
SHOTS = ROOT / "docs/screenshots"


def run(cmd, **kw):
    env = os.environ.copy()
    env.setdefault("PYTHONDONTWRITEBYTECODE", "1")
    p = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, **kw)
    if p.returncode != 0:
        sys.stderr.write((p.stdout or "")[-2000:] + "\n" + (p.stderr or "")[-4000:] + "\n")
    return p


def main():
    gen = run(["cargo", "test", "-p", "acumen-gles", "--locked", "render_gles_card_samples", "--", "--ignored", "--nocapture"], timeout=600)
    if gen.returncode != 0:
        print("FAIL fixture generation", flush=True)
        return 1
    cmd = ["node", "scripts/ui_gles_cards.mjs", str(WORK), "--out", str(OUT)]
    if os.environ.get("ACUMEN_SKIP_SHOTS") != "1":
        cmd += ["--shots", str(SHOTS)]
    node = run(cmd, timeout=300)
    sys.stdout.write(node.stdout or "")
    if node.stderr:
        sys.stderr.write(node.stderr[-4000:])
    if OUT.exists():
        doc = json.loads(OUT.read_text())
        shots = [r.get("shot") for r in doc.get("results", []) if r.get("shot")]
        print("gles cards %d/%d passed, screenshots=%d" % (doc.get("pages", 0) - doc.get("failed", 0), doc.get("pages", 0), len(shots)), flush=True)
    return node.returncode


if __name__ == "__main__":
    sys.exit(main())

