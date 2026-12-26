#!/usr/bin/env python3
import json, os, shutil, subprocess, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac2-pagesize"
def ac2(*args, env=None, expect=0):
    e = os.environ.copy()
    if env: e.update(env)
    p = subprocess.run([str(BIN / "acumen"), *map(str, args)], cwd=ROOT, env=e, capture_output=True, text=True, timeout=60)
    if expect is not None and p.returncode != expect:
        raise AssertionError(p.stderr + p.stdout)
    return p
def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    d = WORK / "pkg"; d.mkdir()
    m = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())
    pkg = d / "echo.apkg"
    ac2("pack", "--manifest", ROOT / "crates/plugins/echo/manifest.json", "--binary", BIN / "acumen-echo", "--out", pkg)
    root = d / "root"
    out = json.loads(ac2("install", pkg, "--root", root, env={"ACUMEN_PAGE_SIZE": "16384"}).stdout)
    assert out["changed"]
    doc = json.loads(ac2("doctor", "--root", root, env={"ACUMEN_PAGE_SIZE": "16384"}).stdout)
    assert doc["platform"]["page_size"] == 16384
    assert doc["ok"]
    m["platform"]["page_sizes"] = [4096]
    m2 = d / "m4096.json"
    m2.write_text(json.dumps(m, ensure_ascii=False))
    pkg2 = d / "echo4096.apkg"
    ac2("pack", "--manifest", m2, "--binary", BIN / "acumen-echo", "--out", pkg2)
    root2 = d / "root2"
    p = ac2("install", pkg2, "--root", root2, env={"ACUMEN_PAGE_SIZE": "16384"}, expect=None)
    assert p.returncode != 0 and "page size 16384" in p.stderr, p.stderr
    print("PASS page_size.16k_supported_and_4k_only_rejected")
    return 0
if __name__ == "__main__":
    sys.exit(main())
