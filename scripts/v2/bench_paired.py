#!/usr/bin/env python3
"""交替配对实测：同一时段内交替测「仅启用 2 个安装包」与「启用 500 个」的固定命中 2 个消息，
抵消共享设备负载漂移；每档 5 轮、每轮预热后 1000 条、同一 100 条/秒速率。"""
import json, os, statistics, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "scripts" / "v2"))
import bench_scale as bs  # noqa: E402

OUT = ROOT / "docs" / "v2" / "paired-results.json"
ROUNDS = 5
PER_ROUND = 1000
RATE = 100.0


def one_round(session, root, tag, per_round=PER_ROUND, rate=RATE):
    session.reset_mock()
    markers = [f"{tag}-{i:04d}" for i in range(per_round)]
    items = [("g1", f"!{bs.HIT_COMMAND} {bs.HIT_KEYWORD} {m}") for m in markers]
    before = session.state()
    mock_before = bs.get_mock(session.mock_port, "/mock/state").get("events", 0)
    sampler = bs.SystemSampler(session.host_pid, root)
    sampler.start()
    poller = bs.OutboxPoller(session.mock_port, ["g1"], markers)
    poller.start()
    boxes = bs.paced_send(session, items, rate=rate)
    poller.wait(per_round / rate + 12.0)
    peak = sampler.stop()
    poller.stop()
    bs.wait_until(lambda: (session.state().get("dispatch") or {}).get("events_total", 0) >= ((before.get("dispatch") or {}).get("events_total", 0)) + per_round, 3.0, 0.01)
    after = session.state()
    mock_delta = bs.get_mock(session.mock_port, "/mock/state").get("events", 0) - mock_before
    lat = [poller.seen_at[m] - boxes[i][0] for i, m in enumerate(markers) if m in poller.seen_at]
    delta = bs.state_delta(before, after)
    touched = sorted(delta["features_touched"].keys())
    return {
        "tag": tag, "sent": per_round, "received": len(poller.seen_at),
        "missing": per_round - len(poller.seen_at),
        "duplicates": sum(1 for m in markers if poller.counts.get(m, 0) > 1),
        "mock_events_delta": mock_delta,
        "e2e_ms": bs.summary_ms(lat),
        "latencies_s": [round(v, 6) for v in lat],
        "calls": delta["sync_calls_total"], "candidates": delta["candidates_total"],
        "features_touched": touched,
        "alive_plugins": sorted({w["feature"] for w in after.get("workers", []) if w.get("alive")}),
        "host_route_ms": (after.get("dispatch") or {}).get("route_ms"),
        "host_handler_ms": (after.get("dispatch") or {}).get("handler_ms"),
        "host_queue_ms": (after.get("dispatch") or {}).get("queue_ms"),
        "peak": peak,
    }


def main():
    control_root = bs.WORK / "root_control"
    scale_root = bs.WORK / "root_scale"
    env = {"ACUMEN2_MAX_WORKERS": "512", "ACUMEN2_IDLE_TTL_MS": "600000"}
    control = bs.HostSession(bs.BIN, control_root, 2, env_extra=env, label="paired-control")
    scale = bs.HostSession(bs.BIN, scale_root, 500, env_extra=env, label="paired-scale")
    try:
        for sess, root, name in [(control, control_root, "control"), (scale, scale_root, "scale")]:
            for i in range(20):
                m = f"PAIRWARM-{name}-{i}"
                bm = bs.OutboxPoller(sess.mock_port, ["g1"], [m]); bm.start()
                sess.send("g1", f"!{bs.HIT_COMMAND} {bs.HIT_KEYWORD} {m}")
                bm.wait(10); bm.stop()
        results = {"control": [], "scale": []}
        control_p95 = []; scale_p95 = []
        for rnd in range(ROUNDS):
            order = [("control", control, control_root), ("scale", scale, scale_root)]
            if rnd % 2 == 1:
                order.reverse()
            for name, sess, root in order:
                rec = one_round(sess, root, f"pair-{name}-r{rnd}")
                rec["round"] = rnd
                results[name].append(rec)
                (control_p95 if name == "control" else scale_p95).append(rec["e2e_ms"]["p95"])
                print(f"  {name:7s} r{rnd}: p50={rec['e2e_ms']['p50']} p95={rec['e2e_ms']['p95']} p99={rec['e2e_ms']['p99']} "
                      f"miss={rec['missing']} dup={rec['duplicates']} calls={rec['calls']} cand={rec['candidates']} "
                      f"route={rec['host_route_ms']['p50']}/{rec['host_route_ms']['p95']}ms queue_p95={rec['host_queue_ms']['p95']}ms touched={rec['features_touched']}", flush=True)
        cp95 = statistics.median(control_p95)
        sp95 = statistics.median(scale_p95)
        delta = sp95 - cp95
        limit = max(cp95 * 0.10, 2.0)
        touched_bad = [r["tag"] for r in results["scale"] if any(f not in ("probe_000", "probe_001") for f in r["features_touched"])]
        alive_bad = [r["tag"] for r in results["scale"] if sorted(r["alive_plugins"]) != ["probe_000", "probe_001"]]
        calls_ok = all(r["calls"] == 2000 and r["candidates"] == 2000 and r["received"] == PER_ROUND and r["missing"] == 0 and r["duplicates"] == 0 for r in results["scale"])
        out = {
            "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "rounds": ROUNDS, "per_round": PER_ROUND, "rate_per_s": RATE,
            "control_enabled": 2, "control_installed": 2, "scale_enabled": 500, "scale_installed": 500,
            "control_p95_ms": round(cp95, 3), "scale_p95_ms": round(sp95, 3),
            "delta_p95_ms": round(delta, 3), "limit_ms": round(limit, 3),
            "p95_within_limit": delta <= limit,
            "scale_unrelated_zero": not touched_bad and not alive_bad,
            "scale_stable_no_loss_no_dup": calls_ok,
            "control_rounds": results["control"], "scale_rounds": results["scale"],
        }
        OUT.write_text(json.dumps(out, ensure_ascii=False, indent=2) + "\n")
        print("SUMMARY", json.dumps({k: out[k] for k in ["control_p95_ms", "scale_p95_ms", "delta_p95_ms", "limit_ms", "p95_within_limit", "scale_unrelated_zero", "scale_stable_no_loss_no_dup"]}, ensure_ascii=False))
        return 0 if out["p95_within_limit"] and out["scale_unrelated_zero"] and out["scale_stable_no_loss_no_dup"] else 1
    finally:
        control.close(); scale.close()
        bs.cleanup_all()


if __name__ == "__main__":
    sys.exit(main())
