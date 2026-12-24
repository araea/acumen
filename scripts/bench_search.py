#!/usr/bin/env python3
"""Benchmark the long-term memory search on a running instance (read-only).

Compares production FTS5 search latency (via local console API) with SQLite LIKE scans over
the same messages table. Does not print or persist the console token or message bodies.

Usage:
  python3 scripts/bench_search.py --root ~/dev/acumen3 --out docs/memory-bench.json
"""
import argparse, json, os, sqlite3, statistics, time, urllib.parse, urllib.request
from pathlib import Path

DEFAULT_QUERIES = ["今天", "群聊", "表情", "服务器", "猫猫", "Sisyphus", "服务器 迁移", "今天 天气"]
DEFAULT_LIKE = ["今天", "群聊", "服务器"]


def pct(values, p):
    if not values:
        return 0.0
    values = sorted(values)
    idx = min(len(values) - 1, max(0, int(round((len(values) - 1) * p))))
    return round(values[idx], 2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=str(Path.home() / "dev" / "acumen3"))
    ap.add_argument("--out", default="docs/memory-bench.json")
    ap.add_argument("--queries", default=",".join(DEFAULT_QUERIES))
    ap.add_argument("--like", default=",".join(DEFAULT_LIKE), help="与 LIKE 基线对比的词（空字符串跳过）")
    ap.add_argument("--rounds", type=int, default=5)
    ap.add_argument("--limit", type=int, default=20)
    args = ap.parse_args()
    root = Path(os.path.expanduser(args.root))
    raw_url = (root / "state/console-url.txt").read_text(encoding="utf-8").strip().splitlines()[0].strip()
    u = urllib.parse.urlsplit(raw_url)
    token = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    base = f"{u.scheme}://{u.netloc}"

    def api(path, query):
        q = urllib.parse.urlencode({**query, "t": token})
        req = urllib.request.Request(f"{base}{path}?{q}")
        t0 = time.perf_counter()
        with urllib.request.urlopen(req, timeout=30) as r:
            data = json.loads(r.read().decode("utf-8"))
        return (time.perf_counter() - t0) * 1000.0, data

    db_path = root / "data/acumen.db"
    con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    total = con.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    with_text = con.execute("SELECT COUNT(*) FROM messages WHERE COALESCE(text,'') <> ''").fetchone()[0]

    # warm-up (loads dictionary/caches page cache once)
    api("/api/search", {"q": "今天", "limit": args.limit})
    dt_status, status = api("/api/search/status", {})
    index = status.get("index", {})

    queries = [q.strip() for q in args.queries.split(",") if q.strip()]
    rows = []
    for q in queries:
        dts, ins, counts, has_more, relaxed = [], [], [], [], []
        for _ in range(max(1, args.rounds)):
            dt, d = api("/api/search", {"q": q, "limit": args.limit})
            dts.append(dt); ins.append(d.get("elapsed_ms", 0)); counts.append(d.get("count", 0)); has_more.append(bool(d.get("has_more"))); relaxed.append(bool(d.get("relaxed")))
        rows.append({
            "query": q, "count": counts[-1], "has_more": has_more[-1], "relaxed": relaxed[-1],
            "api_median_ms": round(statistics.median(dts), 2), "api_p95_ms": pct(dts, 0.95),
            "server_median_ms": round(statistics.median(ins), 2), "server_max_ms": max(ins),
        })

    like_rows = []
    for q in [x.strip() for x in args.like.split(",") if x.strip()]:
        term = f"%{q}%"
        t0 = time.perf_counter()
        c = con.execute("SELECT COUNT(*) FROM messages WHERE text LIKE ?", (term,)).fetchone()[0]
        count_ms = (time.perf_counter() - t0) * 1000.0
        t0 = time.perf_counter()
        sample = con.execute("SELECT id, user_id, substr(text,1,80) FROM messages WHERE text LIKE ? ORDER BY timestamp DESC LIMIT 20", (term,)).fetchall()
        top_ms = (time.perf_counter() - t0) * 1000.0
        like_rows.append({"query": q, "matches": c, "count_like_ms": round(count_ms, 1), "top20_like_ms": round(top_ms, 1), "returned": len(sample)})
    con.close()

    fts_medians = [r["api_median_ms"] for r in rows if r["count"] > 0]
    like_medians = [r["top20_like_ms"] for r in like_rows]
    doc = {
        "measured_at": int(time.time()),
        "root": str(root),
        "messages_total": total,
        "messages_with_text": with_text,
        "index": index,
        "status_http_ms": round(dt_status, 1),
        "queries": rows,
        "baseline_like": like_rows,
        "summary": {
            "fts_median_ms": round(statistics.median(fts_medians), 2) if fts_medians else None,
            "like_top20_median_ms": round(statistics.median(like_medians), 1) if like_medians else None,
            "speedup_top20_median_x": round(statistics.median(like_medians) / statistics.median(fts_medians), 1) if fts_medians and like_medians else None,
        },
    }
    out = Path(args.out)
    out.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"ok": True, "out": str(out), "total": total, "indexed": index.get("indexed_rows"), "summary": doc["summary"]}, ensure_ascii=False))


if __name__ == "__main__":
    main()
