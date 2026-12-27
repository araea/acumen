#!/usr/bin/env python3
"""Benchmark host-agent database inspection path vs conventional sqlite3 CLI subprocess.

The new `db_query` host service runs read-only SQL through the in-process SQLite
prepared-statement pool. A conventional agent shell tool spawns `sqlite3` per query.
Both sides execute the same indexed query on the same database (read-only).

Usage:
  python3 scripts/bench_agent_db.py --root ~/dev/acumen3 --out docs/agent-db-bench.json
"""
import argparse, json, os, shutil, sqlite3, statistics, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def pct(xs, p):
    xs = sorted(xs)
    return xs[min(len(xs) - 1, max(0, int(round((len(xs) - 1) * p))))]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(Path.home() / "dev" / "acumen3"))
    ap.add_argument("--db", default="")
    ap.add_argument("--out", default="docs/agent-db-bench.json")
    ap.add_argument("--rounds", type=int, default=50)
    ap.add_argument("--sqlite-bin", default="")
    ap.add_argument("--bin", default="", help="prebuilt agent_db_bench executable")
    args = ap.parse_args()
    root = Path(os.path.expanduser(args.root))
    db = Path(args.db) if args.db else root / "data/acumen.db"
    if not db.exists():
        raise SystemExit(f"missing database: {db}")
    sqlite_bin = args.sqlite_bin or shutil.which("sqlite3") or "/data/data/com.termux/files/usr/bin/sqlite3"
    if not Path(sqlite_bin).exists():
        raise SystemExit(f"missing sqlite3 CLI: {sqlite_bin}")
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    row = con.execute(
        "SELECT login_id, group_id FROM messages WHERE group_id IS NOT NULL AND group_id != '' AND login_id IS NOT NULL AND login_id != '' ORDER BY id DESC LIMIT 1"
    ).fetchone()
    con.close()
    if not row:
        raise SystemExit("database has no messages to benchmark")
    login_id, group_id = row
    query = (
        "SELECT id, user_id, substr(text, 1, 120) AS text, timestamp FROM messages "
        f"WHERE login_id = '{login_id}' AND group_id = '{group_id}' "
        "ORDER BY timestamp DESC LIMIT 20"
    )
    # Conventional agent path: spawn sqlite3 CLI per query (warm-up + measured).
    for _ in range(3):
        subprocess.run([sqlite_bin, "-readonly", str(db), query], capture_output=True, check=True)
    cli_ms = []
    for _ in range(args.rounds):
        t0 = time.perf_counter()
        p = subprocess.run([sqlite_bin, "-readonly", str(db), query], capture_output=True)
        dt = (time.perf_counter() - t0) * 1000.0
        if p.returncode != 0:
            raise SystemExit(f"sqlite3 CLI failed: {p.stderr[:200]}")
        cli_ms.append(dt)
    # New path: storage read-only prepared statement pool (exact engine used by host db_query).
    env = os.environ.copy()
    cache_root = Path(env.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
    env.setdefault("CARGO_TARGET_DIR", str(cache_root / "acumen-target"))
    if args.bin and Path(args.bin).exists():
        cmd = [args.bin]
    else:
        cmd = ["cargo", "run", "--locked", "--offline", "--release", "-p", "acumen-storage", "--example", "agent_db_bench", "--"]
    cmd += ["--db", str(db), "--rounds", str(args.rounds), "--sql", query]
    run = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, timeout=600)
    if run.returncode != 0:
        sys.stderr.write(run.stderr[-2000:])
        raise SystemExit("agent_db_bench failed")
    lines = [l for l in run.stdout.strip().splitlines() if l.startswith("{")]
    if not lines:
        raise SystemExit(f"unexpected bench output: {run.stdout[-500:]} {run.stderr[-500:]}")
    inproc = json.loads(lines[-1])
    doc = {
        "measured_at": int(time.time()),
        "database": str(db),
        "query": query,
        "rounds": args.rounds,
        "sqlite_cli": {
            "command": [sqlite_bin, "-readonly", str(db), "<query>"],
            "median_ms": round(statistics.median(cli_ms), 3),
            "p95_ms": round(pct(cli_ms, 0.95), 3),
            "min_ms": round(min(cli_ms), 3),
        },
        "host_inprocess_query": inproc,
        "summary": {
            "speedup_median_x": round(statistics.median(cli_ms) / max(inproc["median_ms"], 1e-9), 1),
            "note": "same indexed query & same database; baseline spawns sqlite3 process per call (conventional shell agent), new path is the read-only prepared-statement pool used by host db_query",
        },
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"ok": True, "out": str(out), "cli_median_ms": doc["sqlite_cli"]["median_ms"], "inproc_median_ms": inproc["median_ms"], "speedup_x": doc["summary"]["speedup_median_x"]}, ensure_ascii=False))


if __name__ == "__main__":
    main()
