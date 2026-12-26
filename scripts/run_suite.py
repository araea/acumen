#!/usr/bin/env python3
"""Run the Acumen regression suite in parallel and record per-test durations."""
import argparse, concurrent.futures, json, os, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HELPERS = {"route_helpers.py"}


def run_one(path: Path):
    start = time.time()
    p = subprocess.run([sys.executable, str(path)], cwd=ROOT, capture_output=True, text=True, timeout=900)
    elapsed = round(time.time() - start, 2)
    tail = ((p.stdout or "") + (p.stderr or "")).strip().splitlines()[-3:]
    return {"test": path.name, "rc": p.returncode, "seconds": elapsed, "tail": " | ".join(tail)[:400]}


def main():
    contract_check = subprocess.run([sys.executable, str(ROOT / "scripts/check_satori_contract.py")], cwd=ROOT)
    if contract_check.returncode:
        raise SystemExit(contract_check.returncode)

    ap = argparse.ArgumentParser()
    ap.add_argument("--jobs", type=int, default=3)
    ap.add_argument("--only", default="", help="comma separated test file names")
    ap.add_argument("--out", default=str(ROOT / "docs/test-suite-results.json"))
    ap.add_argument("--no-write", action="store_true")
    args = ap.parse_args()
    tests = sorted(p for p in (ROOT / "tests").glob("*.py") if p.name not in HELPERS and not p.name.endswith("_helpers.py"))
    if args.only:
        wanted = {x.strip() for x in args.only.split(",") if x.strip()}
        tests = [p for p in tests if p.name in wanted or p.stem in wanted]
    os.environ.setdefault("ACUMEN_SKIP_SHOTS", "1")
    started = time.time()
    results = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        futs = {pool.submit(run_one, p): p for p in tests}
        for fut in concurrent.futures.as_completed(futs):
            r = fut.result()
            results.append(r)
            print(("%s %s %ss" % ("PASS" if r["rc"] == 0 else "FAIL", r["test"], r["seconds"])), flush=True)
    results.sort(key=lambda r: r["test"])
    total = round(time.time() - started, 2)
    failed = [r["test"] for r in results if r["rc"] != 0]
    doc = {"jobs": args.jobs, "wall_seconds": total, "cpu_seconds": round(sum(r["seconds"] for r in results), 2), "failed": failed, "results": results}
    if not args.no_write:
        Path(args.out).write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print("TOTAL %ss (cpu %ss), %d/%d passed -> %s" % (total, doc["cpu_seconds"], len(results) - len(failed), len(results), args.out if not args.no_write else "-"))
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
