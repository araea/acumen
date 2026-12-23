#!/usr/bin/env python3
"""高扇出实测：单条消息同时命中大量订阅者时的饱和点与过载行为。

- 同步扇出：1 个回显命令插件 + N 个同步关键词订阅插件，全部要串行等待返回；
- 观察扇出：1 个回显命令插件 + N 个 observe 订阅插件，观察队列异步执行，不阻塞回复；
- 进程预算 128（500 包自适应默认）下 N=200 的过载表现单独记录。
"""
import json, os, shutil, sys, threading, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "scripts" / "v2"))
sys.path.insert(0, str(ROOT / "tests"))
import bench_scale as bs  # noqa: E402
import v2_routing as rt  # noqa: E402

WORK = bs.PREFIX / "tmp" / "ac2-fanout"
OUT = ROOT / "docs" / "v2" / "fanout-results.json"
PROBE = ROOT / "target" / "release" / "acumen-probe"
MAX_SYNC = 200
MAX_OBS = 200


def pack_fan(kind, feature):
    m = bs.probe_manifest(0)
    m.update({
        "id": feature, "display_name": feature, "summary": "扇出验收探针", "tagline": "扇出探针",
        "keywords": [feature], "features": [feature], "commands": [], "subscriptions": [],
        "permissions": ["send_message", "log"], "rewrite_from": "", "rewrite_to": "",
    })
    if kind == "echo":
        m["commands"] = [{"name": "fansend", "aliases": [], "args": "<内容>", "note": "回显", "scope": "any", "prefix": True}]
        m["subscriptions"] = [{"hook": "pipeline", "topics": ["message.created"], "priority": 60, "filter": {"command_only": True}}]
    elif kind == "sync":
        m["subscriptions"] = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"keywords_any": ["FANMARK"]}}]
    else:
        m["subscriptions"] = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "observe": True, "filter": {"keywords_any": ["FANMARK"]}}]
    mf = WORK / "manifests" / f"{feature}.json"; mf.parent.mkdir(parents=True, exist_ok=True)
    mf.write_text(json.dumps(m, ensure_ascii=False, indent=2))
    pkg = WORK / "packages" / f"{feature}.apkg"; pkg.parent.mkdir(parents=True, exist_ok=True)
    if not pkg.exists():
        tmp = pkg.with_suffix(".tmp")
        rt.run([rt.BIN / "acumen2", "pack", "--manifest", mf, "--binary", PROBE, "--out", tmp], timeout=120)
        tmp.replace(pkg)
    return pkg


def ensure_root(name, features):
    root = WORK / name
    state_file = root / "state" / "packages.json"
    installed = 0
    if state_file.exists():
        try:
            installed = len(json.loads(state_file.read_text()).get("packages", {}))
        except Exception:
            installed = 0
    if installed >= len(features):
        return root
    pkgs = {f: pack_fan(("echo" if f == "fan_echo" else "sync" if f.startswith("fan_s_") else "obs"), f) for f in features}
    for f in [x for x in features if x != "fan_echo"]:
        rt.install(root, pkgs[f])
    rt.install(root, pkgs["fan_echo"])
    return root


def state_delta(before, after):
    def num(st, k): return int((st.get("dispatch") or {}).get(k, 0) or 0)
    return {k: num(after, k) - num(before, k) for k in [
        "events_total", "candidates_total", "sync_calls_total", "observe_enqueued_total",
        "observe_done_total", "observe_failed_total", "observe_timeout_total", "observe_dropped_total"]}


def run_tier(root, kind, n, count, rate, env_extra=None, timeout_extra=30.0):
    tag = f"fan-{kind}-{n}"
    blocks = {"fan_echo": {"enabled": True}}
    for i in range(MAX_SYNC if kind == "sync" else MAX_OBS):
        f = f"fan_{'s' if kind == 'sync' else 'o'}_{i:03d}"
        blocks[f] = {"enabled": i < n}
    env = {"ACUMEN2_IDLE_TTL_MS": "60000", "ACUMEN2_OBSERVE_QUEUE": "256"}
    if env_extra:
        env.update(env_extra)
    sess = rt.Session(root, blocks, env=env, label=tag)
    try:
        # 暖机：确保 2 个基础插件已常驻，同时不预热 N 个扇出插件以外的东西
        for i in range(3):
            m = f"WARM-{tag}-{i}"
            poller = bs.OutboxPoller(sess.mock_port, ["g1"], [m]); poller.start()
            sess.send("g1", f"!fansend FANMARK {m}")
            poller.wait(10); poller.stop()
        before = sess.state()
        before_sys = bs.sample_system(sess.host.pid, root)
        markers = [f"{tag}-{i:04d}" for i in range(count)]
        poller = bs.OutboxPoller(sess.mock_port, ["g1"], markers)
        poller.start()
        items = [("g1", f"!fansend FANMARK {m}") for m in markers]
        t0 = time.monotonic()
        boxes = bs.paced_send(sess, items, rate=rate)
        send_done = time.monotonic()
        poller.wait(timeout=count / rate + timeout_extra)
        wait_end = time.monotonic()
        poller.stop()
        get_ms = 0.0
        deadline = time.time() + 5
        while time.time() < deadline:
            st = sess.state()
            if state_delta(before, st)["events_total"] >= count:
                break
            time.sleep(0.05)
        if kind == "observe":
            wait_obs = time.time() + 15.0
            while time.time() < wait_obs:
                pending = ((sess.state().get("budget") or {}).get("observe_pending", 0) or 0)
                if pending == 0:
                    break
                time.sleep(0.1)
        after = sess.state()
        after_sys = bs.sample_system(sess.host.pid, root)
        lat = [poller.seen_at[m] - boxes[i][0] for i, m in enumerate(markers) if m in poller.seen_at]
        delta = state_delta(before, after)
        features = (after.get("dispatch") or {}).get("features") or {}
        evictions = sum(int(v.get("evictions", 0) or 0) for v in features.values())
        wakes = sum(int(v.get("wakes", 0) or 0) for v in features.values())
        result = {
            "kind": kind, "fanout_n": n, "messages": count, "rate_per_s": rate,
            "expected_calls": (1 + n) * count,
            "received": len(poller.seen_at), "missing": count - len(poller.seen_at),
            "e2e_ms": bs.summary_ms(lat),
            "send_window_s": round(send_done - t0, 3),
            "wait_after_send_s": round(wait_end - send_done, 3),
            "dispatch_delta": delta,
            "host_route_ms": (after.get("dispatch") or {}).get("route_ms"),
            "host_handler_ms": (after.get("dispatch") or {}).get("handler_ms"),
            "alive_plugins": sorted({w["feature"] for w in after.get("workers", []) if w.get("alive")}),
            "live_plugin_count": len({w["feature"] for w in after.get("workers", []) if w.get("alive")}),
            "evictions": evictions, "wakes": wakes,
            "pss_before_kb": before_sys["pss_kb"], "pss_after_kb": after_sys["pss_kb"],
            "cpu_ms": round((after_sys["cpu_ticks"] - before_sys["cpu_ticks"]) * 1000.0 / bs.CLK_TCK, 1),
            "budget": after.get("budget"),
            "observe_pending": (after.get("budget") or {}).get("observe_pending"),
        }
        print(f"[{tag}] n={n} msgs={count} rate={rate}/s recv={result['received']}/{count} "
              f"p50={result['e2e_ms'].get('p50')} p95={result['e2e_ms'].get('p95')} p99={result['e2e_ms'].get('p99')} "
              f"cand={delta['candidates_total']} calls={delta['sync_calls_total']} "
              f"obs_enq={delta['observe_enqueued_total']} obs_done={delta['observe_done_total']} dropped={delta['observe_dropped_total']} "
              f"evict={evictions} wakes={wakes} live={result['live_plugin_count']} pss={result['pss_after_kb']}kB", flush=True)
        return result
    finally:
        sess.close()


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    (WORK / "logs").mkdir(parents=True, exist_ok=True)
    if not PROBE.exists():
        raise SystemExit(f"missing {PROBE}; run cargo build --release -p acumen-probe")
    sync_features = ["fan_echo"] + [f"fan_s_{i:03d}" for i in range(MAX_SYNC)]
    obs_features = ["fan_echo"] + [f"fan_o_{i:03d}" for i in range(MAX_OBS)]
    t_all = time.time()
    try:
        root_sync = ensure_root("root_sync", sync_features)
        root_obs = ensure_root("root_obs", obs_features)
        results = {"sync": [], "observe": [], "sync_overload": None, "observe_overload": None}
        for n in [0, 16, 64, 128]:
            results["sync"].append(run_tier(root_sync, "sync", n, 50, 20.0, timeout_extra=40.0))
        # 进程预算 128 下 200 同步扇出：必然超过预算，记录饱和/降级行为（小样本）
        results["sync_overload"] = run_tier(root_sync, "sync", 200, 3, 10.0, env_extra={"ACUMEN2_MAX_WORKERS": "128"}, timeout_extra=45.0)
        for n in [0, 50, 200]:
            results["observe"].append(run_tier(root_obs, "observe", n, 50, 20.0, env_extra={"ACUMEN2_MAX_WORKERS": "256"}, timeout_extra=40.0))
        results["observe_overload"] = run_tier(root_obs, "observe", 200, 50, 50.0, env_extra={"ACUMEN2_MAX_WORKERS": "32"}, timeout_extra=40.0)
        results["elapsed_s"] = round(time.time() - t_all, 1)
        OUT.write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n")
        print(f"wrote {OUT} elapsed={results['elapsed_s']}s")
        return 0
    finally:
        bs.cleanup_all()


if __name__ == "__main__":
    sys.exit(main())
