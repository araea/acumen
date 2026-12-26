#!/usr/bin/env python3
"""1000 个探针包的批量安装实测（复现 docs/install-results.json）。

用法：python3 scripts/bench_install.py [--count 1000] [--work DIR]
依赖：target/release/acumen 与 target/release/acumen-probe 已构建。
"""
import argparse, json, os, platform, shutil, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
CACHE_ROOT = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
HOST = Path(os.environ.get("ACUMEN_HOST_BIN", CACHE_ROOT / "acumen-target/release/acumen"))
PROBE = Path(os.environ.get("ACUMEN_PROBE_BIN", CACHE_ROOT / "acumen-target/release/acumen-probe"))
BASELINE_SECONDS = 325.9  # docs/PERFORMANCE.md：3.0.0 逐包 CLI 安装 1000 包实测


def host_platform():
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def build_packages(work: Path, count: int) -> Path:
    pkgs = work / "pkgs"
    done_marker = work / f"built-{count}.json"
    if done_marker.exists() and len(list(pkgs.glob("*.apkg"))) >= count:
        return pkgs
    shutil.rmtree(work, ignore_errors=True)
    pkgs.mkdir(parents=True)
    (work / "manifests").mkdir()
    base = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text(encoding="utf-8"))
    plat = host_platform()
    exe = "acumen-probe.exe" if plat["os"] == "windows" else "acumen-probe"
    probe = PROBE.with_name(exe)
    if not probe.exists():
        raise SystemExit(f"missing {probe}; cargo build --release --workspace first")
    def one(i: int):
        pid = f"probe_{i:03d}"
        m = dict(base)
        m.update({
            "id": pid, "version": "3.0.0", "display_name": pid, "summary": "批量安装基准探针", "tagline": "安装基准",
            "section": "system", "rank": 80, "keywords": [pid], "features": [pid], "provides": [], "uses": [],
            "commands": [], "subscriptions": [], "permissions": ["send_message", "log"], "requires": [],
            "panels": [], "resources": [], "platform": plat,
            "config": [{"key": "enabled", "label": "启用", "kind": "bool", "default": True, "description": "启用"}],
        })
        mp = work / "manifests" / f"{pid}.json"
        mp.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = pkgs / f"{pid}.apkg"
        tmp = pkg.with_suffix(".tmp")
        p = subprocess.run([str(HOST), "pack", "--manifest", str(mp), "--binary", str(probe), "--out", str(tmp)], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
        if p.returncode != 0:
            raise RuntimeError(p.stderr[-400:])
        tmp.replace(pkg)
    t0 = time.time()
    with ThreadPoolExecutor(max_workers=8) as ex:
        list(ex.map(one, range(count)))
    done_marker.write_text(json.dumps({"count": count, "seconds": round(time.time() - t0, 3)}), encoding="utf-8")
    return pkgs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--count", type=int, default=1000)
    ap.add_argument("--work", default=str(PREFIX / "tmp" / "ac3-install-bench"))
    ap.add_argument("--out", default=str(ROOT / "docs/install-results.json"))
    args = ap.parse_args()
    if not HOST.exists():
        raise SystemExit(f"missing {HOST}; cargo build --release --workspace first")
    work = Path(args.work)
    pkgs = build_packages(work, args.count)
    root = work / "root"
    shutil.rmtree(root, ignore_errors=True)
    subprocess.run([str(HOST), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    sizes = [p.stat().st_size for p in sorted(pkgs.glob("*.apkg"))[: args.count]]
    t0 = time.time()
    proc = subprocess.run([str(HOST), "install", "--batch", str(pkgs), "--root", str(root)], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    elapsed = time.time() - t0
    if proc.returncode != 0:
        raise SystemExit(f"batch install failed: {proc.stderr[-600:]}")
    summary = json.loads(proc.stdout)
    state = json.loads((root / "state/packages.json").read_text(encoding="utf-8"))
    result = {
        "count": args.count,
        "package_total_bytes": sum(sizes),
        "package_max_bytes": max(sizes) if sizes else 0,
        "batch_seconds": round(elapsed, 3),
        "per_package_ms": round(elapsed * 1000.0 / max(1, args.count), 2),
        "installed": len(state.get("packages", {})),
        "changed": summary.get("changed"),
        "generation": state.get("generation"),
        "state_bytes": (root / "state/packages.json").stat().st_size,
        "config_bytes": (root / "config.toml").stat().st_size,
        "baseline_single_1000_seconds": BASELINE_SECONDS,
        "speedup_vs_recorded_baseline": round(BASELINE_SECONDS / elapsed, 1),
        "host": str(HOST.relative_to(ROOT)),
        "platform": host_platform(),
        "host_version": subprocess.run([str(HOST), "version"], capture_output=True, text=True).stdout.strip(),
    }
    out = Path(args.out)
    out.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
