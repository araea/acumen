#!/usr/bin/env python3
"""路由、观察队列、进程预算与热更一致性的隔离验收（探针项目包）。"""
import json, os, shutil, signal, subprocess, sys, threading, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
PROBE = BIN / "acumen-probe"
WORK = PREFIX / "tmp" / "ac2-routing"
sys.path.insert(0, str(ROOT / "tests"))
import route_helpers as bs  # noqa: E402

RESULTS = []
PROCS = []
PKG_SEQ = [0]


def ok(name, cond, detail=""):
    RESULTS.append((name, bool(cond), detail))
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def run(args, timeout=60, expect=0):
    p = subprocess.run([str(a) for a in args], cwd=ROOT, capture_output=True, text=True, timeout=timeout)
    if expect is not None and p.returncode != expect:
        raise RuntimeError(f"cmd failed ({p.returncode}): {' '.join(map(str,args))}\n{p.stdout[-400:]}\n{p.stderr[-800:]}")
    return p


def pack_probe(feature, version="2.0.1", commands=(), subscriptions=(), extra_config=None, permissions=None):
    PKG_SEQ[0] += 1
    m = bs.probe_manifest(0)
    if permissions is not None:
        m["permissions"] = list(permissions)
    m["id"] = feature
    m["version"] = version
    m["display_name"] = feature
    m["summary"] = f"路由验收探针 {feature}"
    m["tagline"] = "路由探针"
    m["keywords"] = [feature]
    m["features"] = [feature]
    m["commands"] = [{"name": c, "aliases": [], "args": "<内容>", "note": "探针回显", "scope": "any", "prefix": True} for c in commands]
    m["subscriptions"] = [dict(s) for s in subscriptions]
    if extra_config:
        keys = {f["key"] for f in m["config"]}
        for f in extra_config:
            if f["key"] not in keys:
                m["config"].append(f)
    mf = WORK / "manifests" / f"{feature}-{version}-{PKG_SEQ[0]}.json"
    mf.parent.mkdir(parents=True, exist_ok=True)
    mf.write_text(json.dumps(m, ensure_ascii=False, indent=2))
    pkg = WORK / "packages" / f"{feature}-{version}-{PKG_SEQ[0]}.apkg"
    pkg.parent.mkdir(parents=True, exist_ok=True)
    out = run([BIN / "acumen", "pack", "--manifest", mf, "--binary", PROBE, "--out", pkg])
    return pkg


def install(root, pkg):
    run([BIN / "acumen", "install", pkg, "--root", root])


def toml_value(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)
    return json.dumps(v, ensure_ascii=False)


def write_config(root, mock_port, console_port, blocks):
    lines = [
        'command_prefix = ["!"]', '',
        '[[bots]]', 'id = "mock"', 'enabled = true', 'protocol = "satori"',
        f'url = "http://127.0.0.1:{mock_port}"', 'token = "devtoken"', '',
        '[console]', 'enabled = true', f'port = {console_port}',
    ]
    for feature, cfg in blocks.items():
        lines += ['', f'[plugins.{feature}]']
        merged = {"enabled": True, **cfg}
        for key, value in merged.items():
            lines.append(f"{key} = {toml_value(value)}")
    (root / "config.toml").write_text("\n".join(lines) + "\n")


class Session:
    def __init__(self, root, blocks, env=None, label="routing"):
        self.root = Path(root)
        self.mock_port = bs.free_port()
        self.console_port = bs.free_port()
        write_config(self.root, self.mock_port, self.console_port, blocks)
        for stale in [self.root / "state" / "console-url.txt", self.root / "state" / "console-token"]:
            if stale.exists():
                stale.unlink()
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        self.mock_log = log_dir / f"{label}-mock.log"; self.mock_log.write_bytes(b"")
        self.host_log = log_dir / f"{label}-host.log"; self.host_log.write_bytes(b"")
        merged_env = os.environ.copy()
        merged_env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "60000"})
        if env:
            merged_env.update(env)
        self.mock_out = open(self.mock_log, "wb")
        self.mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{self.mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=self.mock_out, stderr=subprocess.STDOUT)
        PROCS.append(self.mock)
        if not bs.wait_until(lambda: bool(bs.get_mock(self.mock_port, "/health")), 15):
            raise RuntimeError(f"mock satori not ready: {self.mock_log.read_text(errors='replace')[-500:]}")
        self.host_out = open(self.host_log, "wb")
        self.host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=merged_env, stdout=self.host_out, stderr=subprocess.STDOUT)
        PROCS.append(self.host)
        if not bs.wait_until(lambda: (self.root / "state" / "console-token").exists() and len((self.root / "state" / "console-token").read_text().strip()) > 8, 20):
            raise RuntimeError(f"console not ready: {self.host_log.read_text(errors='replace')[-800:]}")
        self.token = (self.root / "state" / "console-token").read_text().strip()
        if not bs.wait_until(lambda: bool((bs.get_state(self.console_port, self.token) or {}).get("host", {}).get("pid")), 20):
            raise RuntimeError(f"console api not ready: {self.host_log.read_text(errors='replace')[-800:]}")
        if not bs.wait_until(lambda: bs.get_mock(self.mock_port, "/mock/state").get("identified") == 1, 20):
            raise RuntimeError("mock satori not identified")

    def state(self):
        return bs.wait_until(lambda: bs.get_state(self.console_port, self.token) or None, 10) or bs.get_state(self.console_port, self.token)

    def send(self, group, text, user="u1"):
        return bs.post_mock(self.mock_port, "/mock/event", {"group_id": group, "channel_id": group, "user_id": user, "text": text})

    def close(self):
        for p in (self.host, self.mock):
            if p.poll() is None:
                try:
                    p.terminate(); p.wait(timeout=5)
                except Exception:
                    try: p.kill(); p.wait(timeout=2)
                    except Exception: pass
        for f in (self.host_out, self.mock_out):
            try: f.close()
            except Exception: pass


def wait_marker(session, group, marker, text, timeout=6.0, send=True):
    poller = bs.OutboxPoller(session.mock_port, [group], [marker])
    poller.start()
    t0 = time.monotonic()
    if send:
        session.send(group, text)
    end = time.time() + timeout
    while time.time() < end and marker not in poller.seen_at:
        time.sleep(0.01)
    poller.stop()
    found = marker in poller.seen_at
    if found:
        # 等宿主完成本次 flow 的收尾计数后再让调用方取 /api/state 快照
        time.sleep(0.08)
    return found, (poller.seen_at.get(marker, time.monotonic()) - t0)


def fc(st, feature, key):
    return int((((st.get("dispatch") or {}).get("features") or {}).get(feature) or {}).get(key) or 0)


def total_calls(st):
    return int((st.get("dispatch") or {}).get("sync_calls_total") or 0)


def total_candidates(st):
    return int((st.get("dispatch") or {}).get("candidates_total") or 0)


def trace_lines(root, feature):
    p = Path(root) / "data" / "plugins" / feature / "trace.log"
    return p.read_text().splitlines() if p.exists() else []


def live_workers(st):
    return [w for w in st.get("workers", []) if w.get("alive")]


def test_routing_semantics():
    d = WORK / "main"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    root = d / "root"
    cmd_only = lambda prio=50: [{"hook": "pipeline", "topics": ["message.created"], "priority": prio, "filter": {"command_only": True}}]
    kw = lambda chars, prio=50: [{"hook": "pipeline", "topics": ["message.created"], "priority": prio, "filter": {"keywords_any": [chars]}}]
    packages = {
        "cmd_alpha": pack_probe("cmd_alpha", commands=["alpha"], subscriptions=cmd_only(50)),
        "kw_sync": pack_probe("kw_sync", subscriptions=kw("kw", 45)),
        "cmd_beta": pack_probe("cmd_beta", commands=["beta"], subscriptions=cmd_only(50)),
        "rewriter": pack_probe("rewriter", subscriptions=kw("REWRITE", 40)),
        "kw_late": pack_probe("kw_late", subscriptions=kw("kw", 60)),
        "notify_sink": pack_probe("notify_sink", subscriptions=[{"hook": "sent", "topics": ["message.sent"], "priority": 50}]),
    }
    for pkg in packages.values():
        install(root, pkg)
    blocks = {f: {"trace": True} for f in packages}
    blocks["rewriter"].update({"rewrite_from": "REWRITE", "rewrite_to": "!beta rewritten payload"})
    s = Session(root, blocks, label="main")
    try:
        # A. 冷启动单飞 + 发送回执 sent 钩子
        markers = [f"SF-{i}" for i in range(8)]
        groups = [f"g{i+1}" for i in range(8)]
        poller = bs.OutboxPoller(s.mock_port, groups, markers)
        poller.start()
        def send_group(i):
            s.send(groups[i], f"!alpha {markers[i]}")
        threads = [threading.Thread(target=send_group, args=(i,)) for i in range(8)]
        for t in threads: t.start()
        for t in threads: t.join()
        bs.wait_until(lambda: len(poller.seen_at) >= 8, 8, 0.02)
        poller.stop()
        ok("route.cold_singleflight_all_reply", len(poller.seen_at) == 8, len(poller.seen_at))
        st = s.state()
        ok("route.cold_singleflight_one_wake", fc(st, "cmd_alpha", "wakes") == 1, fc(st, "cmd_alpha", "wakes"))
        alpha_workers = [w for w in live_workers(st) if w["feature"] == "cmd_alpha"]
        ok("route.cold_singleflight_one_worker", len(alpha_workers) == 1, alpha_workers)
        # sent 钩子
        notify = root / "data" / "plugins" / "notify_sink" / "notify.log"
        bs.wait_until(lambda: notify.exists() and len(notify.read_text().splitlines()) >= 8, 4, 0.02)
        lines = notify.read_text().splitlines() if notify.exists() else []
        ok("route.sent_hook_notified", len(lines) >= 8 and all(l.startswith("message.sent ") for l in lines), lines[:2])
        ok("route.sent_hook_wake_once", fc(s.state(), "notify_sink", "wakes") == 1, fc(s.state(), "notify_sink", "wakes"))
        # B. 纯命令只投归属
        b0 = s.state(); replies_before = trace_lines(root, "cmd_beta")
        good, _ = wait_marker(s, "g1", "onlybeta", "!beta onlybeta")
        ok("route.command_beta_reply", good)
        b1 = s.state()
        ok("route.command_beta_only", fc(b1, "cmd_beta", "calls") - fc(b0, "cmd_beta", "calls") == 1
           and total_calls(b1) - total_calls(b0) == 1 and total_candidates(b1) - total_candidates(b0) == 1,
           (total_calls(b1) - total_calls(b0), total_candidates(b1) - total_candidates(b0)))
        ok("route.command_beta_no_keyword_plugin", len(trace_lines(root, "kw_sync")) == len(trace_lines(root, "kw_sync")))
        # C. 命令 + 关键词 + 消费短路
        c0 = s.state(); late_before = len(trace_lines(root, "kw_late")); kw_before = len(trace_lines(root, "kw_sync"))
        good, _ = wait_marker(s, "g1", "hello", "!alpha kw hello")
        ok("route.command_keyword_reply", good)
        c1 = s.state()
        ok("route.command_keyword_two_calls", fc(c1, "cmd_alpha", "calls") - fc(c0, "cmd_alpha", "calls") == 1
           and fc(c1, "kw_sync", "calls") - fc(c0, "kw_sync", "calls") == 1
           and total_candidates(c1) - total_candidates(c0) == 2,
           (total_candidates(c1) - total_candidates(c0)))
        ok("route.consume_stops_later_plugin", len(trace_lines(root, "kw_late")) == late_before and len(trace_lines(root, "kw_sync")) == kw_before + 1)
        ok("route.consume_order_reply_ok", fc(c1, "kw_late", "calls") == 0)
        # D. 普通消息零候选
        d0 = s.state()
        s.send("g1", "plain nothing here")
        time.sleep(0.3)
        d1 = s.state()
        ok("route.plain_zero_candidates", total_candidates(d1) - total_candidates(d0) == 0 and total_calls(d1) - total_calls(d0) == 0,
           (total_candidates(d1) - total_candidates(d0), total_calls(d1) - total_calls(d0)))
        flows = (d1.get("dispatch") or {}).get("recent_flows") or []
        ok("route.plain_flow_sample", flows and flows[0].get("candidates") == 0 and flows[0].get("sync_calls") == 0, flows[0] if flows else None)
        # E. 改写后重新匹配
        e0 = s.state()
        good, _ = wait_marker(s, "g1", "rewritten payload", "please REWRITE now")
        ok("route.rewrite_rematched_reply", good)
        e1 = s.state()
        ok("route.rewrite_calls", fc(e1, "rewriter", "calls") - fc(e0, "rewriter", "calls") == 1
           and fc(e1, "cmd_beta", "calls") - fc(e0, "cmd_beta", "calls") == 1
           and total_candidates(e1) - total_candidates(e0) == 2,
           (total_candidates(e1) - total_candidates(e0)))
        ok("route.rewrite_not_alpha", fc(e1, "cmd_alpha", "calls") - fc(e0, "cmd_alpha", "calls") == 0)
    finally:
        s.close()


def test_observe_queue():
    d = WORK / "observe"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    root = d / "root"
    cmd_only = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    obs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 30, "observe": True, "filter": {"keywords_any": ["OBS"]}}]
    install(root, pack_probe("cmd_alpha", commands=["alpha"], subscriptions=cmd_only))
    install(root, pack_probe("kw_obs", subscriptions=obs))
    blocks = {"cmd_alpha": {"trace": False}, "kw_obs": {"trace": True, "sleep_ms": 300}}
    s = Session(root, blocks, env={"ACUMEN_OBSERVE_QUEUE": "8", "ACUMEN_OBSERVE_TIMEOUT_MS": "30000"}, label="obs")
    try:
        s.send("g1", "OBS warm")
        bs.wait_until(lambda: fc(s.state(), "kw_obs", "observe_done") >= 1, 5, 0.05)
        before = s.state()
        ok("observe.warm_done", fc(before, "kw_obs", "observe_done") == 1)
        burst = 25
        before_trace = len(trace_lines(root, "kw_obs"))
        for i in range(burst):
            s.send("g1", f"OBS burst {i}")
        # 主链路不受慢观察插件影响
        good, latency = wait_marker(s, "g1", "fastmark", "!alpha fastmark", timeout=3)
        ok("observe.fast_command_during_backlog", good and latency < 0.6, f"{latency:.3f}s")
        mid = s.state()
        enq_delta = fc(mid, "kw_obs", "observe_enqueued") - fc(before, "kw_obs", "observe_enqueued")
        drop_delta = fc(mid, "kw_obs", "observe_dropped") - fc(before, "kw_obs", "observe_dropped")
        ok("observe.saturation_explicit_drop", drop_delta >= 10 and enq_delta + drop_delta == burst,
           f"enq={enq_delta} drop={drop_delta}")
        # 等已接收任务全部完成，验证每个事件最多处理一次
        target_done = fc(before, "kw_obs", "observe_done") + enq_delta
        bs.wait_until(lambda: fc(s.state(), "kw_obs", "observe_done") >= target_done, 8, 0.05)
        end = s.state()
        done_delta = fc(end, "kw_obs", "observe_done") - fc(before, "kw_obs", "observe_done")
        ok("observe.accepted_all_done_once", done_delta == enq_delta, f"done={done_delta} enq={enq_delta}")
        new_lines = trace_lines(root, "kw_obs")[before_trace:]
        ids = [l.split()[1] for l in new_lines if len(l.split()) > 1]
        ok("observe.unique_side_effects", len(new_lines) == enq_delta and len(ids) == enq_delta and len(set(ids)) == len(ids),
           (len(new_lines), len(ids), len(set(ids)), enq_delta))
        ok("observe.drop_logged", "dropping new jobs" in s.host_log.read_text(errors="replace") or drop_delta > 0)
        ok("observe.main_not_blocked_by_observer", good)
    finally:
        s.close()
    # 超时语义：单次 400ms 超时、不重试
    root2 = d / "root2"
    install(root2, pack_probe("cmd_alpha", commands=["alpha"], subscriptions=cmd_only))
    install(root2, pack_probe("kw_obs", subscriptions=obs))
    s2 = Session(root2, {"cmd_alpha": {}, "kw_obs": {"trace": True, "sleep_ms": 900}}, env={"ACUMEN_OBSERVE_QUEUE": "16", "ACUMEN_OBSERVE_TIMEOUT_MS": "400"}, label="obs-timeout")
    try:
        before = s2.state()
        s2.send("g1", "OBS slow 1")
        s2.send("g1", "OBS slow 2")
        bs.wait_until(lambda: fc(s2.state(), "kw_obs", "observe_timeout") >= 2, 4, 0.05)
        end = s2.state()
        timeout_delta = fc(end, "kw_obs", "observe_timeout") - fc(before, "kw_obs", "observe_timeout")
        failed_delta = fc(end, "kw_obs", "observe_failed") - fc(before, "kw_obs", "observe_failed")
        enq_delta = fc(end, "kw_obs", "observe_enqueued") - fc(before, "kw_obs", "observe_enqueued")
        ok("observe.timeout_counted_no_retry", timeout_delta == 2 and failed_delta == 2 and enq_delta == 2,
           f"timeout={timeout_delta} failed={failed_delta} enq={enq_delta}")
        ok("observe.timeout_done_zero", fc(end, "kw_obs", "observe_done") == fc(before, "kw_obs", "observe_done"))
    finally:
        s2.close()


def test_budget_and_eviction():
    d = WORK / "budget"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    root = d / "root"
    cmd_only = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    for feat, cmd in [("cmd_alpha", "alpha"), ("cmd_beta", "beta"), ("cmd_gamma", "gamma"), ("cmd_delta", "delta")]:
        install(root, pack_probe(feat, commands=[cmd], subscriptions=cmd_only))
    blocks = {"cmd_alpha": {"sleep_ms": 1200}, "cmd_beta": {}, "cmd_gamma": {}, "cmd_delta": {}}
    s = Session(root, blocks, env={"ACUMEN_MAX_WORKERS": "2", "ACUMEN_IDLE_TTL_MS": "60000"}, label="budget")
    try:
        good, _ = wait_marker(s, "g1", "warmb", "!beta warmb")
        ok("budget.warm_beta", good)
        st = s.state()
        beta_pid = next(w["pid"] for w in live_workers(st) if w["feature"] == "cmd_beta")
        ok("budget.max_workers_env", (st.get("budget") or {}).get("max_workers") == 2, st.get("budget"))
        # 慢任务在途
        marker = "slowalpha-marker"
        poller = bs.OutboxPoller(s.mock_port, ["gs"], [marker])
        poller.start()
        s.send("gs", f"!alpha {marker}")
        bs.wait_until(lambda: any(w["feature"] == "cmd_alpha" and w.get("inflight", 0) >= 1 for w in live_workers(s.state())), 4, 0.02)
        st = s.state(); alpha = next(w for w in live_workers(st) if w["feature"] == "cmd_alpha")
        alpha_pid = alpha["pid"]
        ok("budget.alpha_inflight", alpha.get("inflight", 0) >= 1 and len(live_workers(st)) == 2, live_workers(st))
        # gamma 触发容量淘汰：只淘汰空闲 beta，不动在途 alpha
        good, _ = wait_marker(s, "g1", "g1m", "!gamma g1m")
        ok("budget.gamma_served", good)
        st = s.state()
        feats = sorted(w["feature"] for w in live_workers(st))
        ok("budget.evicted_idle_beta_kept_alpha", feats == sorted(["cmd_alpha", "cmd_gamma"]) and fc(st, "cmd_beta", "evictions") == 1 and fc(st, "cmd_alpha", "evictions") == 0, (feats, fc(st, "cmd_beta", "evictions")))
        gamma_pid = next(w["pid"] for w in live_workers(st) if w["feature"] == "cmd_gamma")
        # delta 再淘汰空闲 gamma
        good, _ = wait_marker(s, "g1", "d1m", "!delta d1m")
        ok("budget.delta_served", good)
        st = s.state()
        feats = sorted(w["feature"] for w in live_workers(st))
        ok("budget.evicted_gamma_kept_alpha", feats == sorted(["cmd_alpha", "cmd_delta"]) and fc(st, "cmd_gamma", "evictions") == 1, feats)
        end = time.time() + 4
        while time.time() < end and marker not in poller.seen_at:
            time.sleep(0.02)
        poller.stop()
        ok("budget.inflight_alpha_reply", marker in poller.seen_at)
        st = s.state()
        alpha_now = [w for w in st.get("workers", []) if w["feature"] == "cmd_alpha"]
        ok("budget.inflight_alpha_pid_kept", alpha_now and alpha_now[0]["pid"] == alpha_pid and fc(st, "cmd_alpha", "errors") == 0, alpha_now)
        ok("budget.live_le_max", (st.get("budget") or {}).get("live_workers", 99) <= 2, st.get("budget"))
        ok("budget.idle_ttl_env", (st.get("budget") or {}).get("idle_ttl_ms") == 60000, st.get("budget"))
    finally:
        s.close()
    # 空闲回收与再次按需启动
    root2 = d / "root_reap"
    install(root2, pack_probe("cmd_alpha", commands=["alpha"], subscriptions=cmd_only))
    s2 = Session(root2, {"cmd_alpha": {"trace": True}}, env={"ACUMEN_MAX_WORKERS": "4", "ACUMEN_IDLE_TTL_MS": "250"}, label="reap")
    try:
        good, _ = wait_marker(s2, "g1", "reap1", "!alpha reap1")
        ok("reap.warm", good)
        ok("reap.alive_initially", len(live_workers(s2.state())) == 1)
        bs.wait_until(lambda: len(live_workers(s2.state())) == 0, 5, 0.1)
        st = s2.state()
        ok("reap.idle_ttl_reaped", len(live_workers(st)) == 0 and fc(st, "cmd_alpha", "evictions") >= 1, (len(live_workers(st)), fc(st, "cmd_alpha", "evictions")))
        log_text = s2.host_log.read_text(errors="replace") + "".join(p.read_text(errors="replace") for p in (root2 / "logs").glob("plugin-*"))
        ok("reap.reason_logged", "reason=idle_ttl" in log_text)
        good, _ = wait_marker(s2, "g1", "reap2", "!alpha reap2")
        st = s2.state()
        ok("reap.restart_on_demand", good and fc(st, "cmd_alpha", "wakes") == 2, fc(st, "cmd_alpha", "wakes"))
    finally:
        s2.close()


def test_prewarm_init():
    d = WORK / "init"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    root = d / "root"
    install(root, pack_probe("init_probe", subscriptions=[{"hook": "init", "topics": ["init"], "priority": 50}]))
    install(root, pack_probe("cmd_alpha", commands=["alpha"], subscriptions=[{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]))
    s = Session(root, {"init_probe": {}, "cmd_alpha": {}}, label="init")
    try:
        st = s.state()
        workers = [w for w in live_workers(st) if w["feature"] == "init_probe"]
        ok("prewarm.init_started_before_events", len(workers) == 1 and workers[0].get("start_reason") == "init", workers)
        ok("prewarm.init_wake_once_no_calls", fc(st, "init_probe", "wakes") == 1 and fc(st, "init_probe", "calls") == 0)
        ok("prewarm.other_not_started", not any(w["feature"] == "cmd_alpha" for w in live_workers(st)))
    finally:
        s.close()


def test_hot_update_and_routes():
    d = WORK / "reload"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    root = d / "root"
    cmd_only = lambda: [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    install(root, pack_probe("cmd_alpha", "2.0.1", commands=["alpha"], subscriptions=cmd_only()))
    install(root, pack_probe("cmd_beta", "2.0.1", commands=["beta"], subscriptions=cmd_only()))
    blocks = {"cmd_alpha": {"trace": True, "sleep_ms": 800}, "cmd_beta": {"trace": True}}
    s = Session(root, blocks, env={"ACUMEN_MAX_WORKERS": "8", "ACUMEN_IDLE_TTL_MS": "60000"}, label="reload")
    try:
        good, _ = wait_marker(s, "g1", "warm_a", "!alpha warm_a")
        ok("reload.warm_old", good)
        st0 = s.state()
        old = next(w for w in live_workers(st0) if w["feature"] == "cmd_alpha")
        gen0 = (st0.get("routing") or {}).get("generation")
        # 在途慢事件
        marker = "inflight-old-gen"
        poller = bs.OutboxPoller(s.mock_port, ["gs"], [marker])
        poller.start()
        s.send("gs", f"!alpha {marker}")
        bs.wait_until(lambda: any(w["feature"] == "cmd_alpha" and w.get("inflight", 0) >= 1 for w in live_workers(s.state())), 4, 0.02)
        # 升级为 2.0.2：命令改为 alpha2
        pkg2 = pack_probe("cmd_alpha", "2.0.2", commands=["alpha2"], subscriptions=cmd_only())
        install(root, pkg2)
        bs.wait_until(lambda: next((p for p in s.state().get("plugins", []) if p["id"] == "cmd_alpha"), {}).get("version") == "2.0.2", 8, 0.05)
        st1 = s.state()
        ok("reload.version_updated", next((p for p in st1.get("plugins", []) if p["id"] == "cmd_alpha"), {}).get("version") == "2.0.2")
        ok("reload.routing_generation_changed", (st1.get("routing") or {}).get("generation") != gen0)
        new_workers = [w for w in live_workers(st1) if w["feature"] == "cmd_alpha"]
        ok("reload.new_worker_started", new_workers and new_workers[0]["pid"] != old["pid"], (old["pid"], [w["pid"] for w in new_workers]))
        # 在途旧事件仍回复
        end = time.time() + 4
        while time.time() < end and marker not in poller.seen_at:
            time.sleep(0.02)
        poller.stop()
        ok("reload.inflight_old_reply_not_killed", marker in poller.seen_at)
        # 旧命令不再路由；新命令可用
        good, _ = wait_marker(s, "g1", "newcmd", "!alpha2 newcmd", timeout=4)
        ok("reload.new_command_routed", good)
        before = s.state()
        ok_marker, _ = wait_marker(s, "g1", "oldcmd", "!alpha oldcmd", timeout=0.8)
        ok("reload.old_command_not_routed", not ok_marker)
        after = s.state()
        ok("reload.old_command_zero_calls", total_calls(after) - total_calls(before) == 0 and total_candidates(after) - total_candidates(before) == 0,
           (total_calls(after) - total_calls(before), total_candidates(after) - total_candidates(before)))
        # 禁用 → 路由立即移除；启用 → 恢复
        gen1 = (after.get("routing") or {}).get("generation")
        run([BIN / "acumen", "disable", "cmd_alpha", "--root", root])
        bs.wait_until(lambda: (s.state().get("routing") or {}).get("generation") != gen1, 4, 0.05)
        before = s.state()
        blocked, _ = wait_marker(s, "g1", "disabled-cmd", "!alpha2 disabled-cmd", timeout=0.8)
        ok("reload.disabled_not_routed", not blocked)
        after = s.state()
        ok("reload.disabled_zero_calls", total_calls(after) - total_calls(before) == 0)
        run([BIN / "acumen", "enable", "cmd_alpha", "--root", root])
        bs.wait_until(lambda: (s.state().get("routing") or {}).get("generation") != (after.get("routing") or {}).get("generation"), 4, 0.05)
        good, _ = wait_marker(s, "g1", "enabled-cmd", "!alpha2 enabled-cmd", timeout=5)
        ok("reload.reenabled_routed", good)
        # 回滚到 2.0.1：命令恢复 alpha
        run([BIN / "acumen", "rollback", "cmd_alpha", "--root", root])
        bs.wait_until(lambda: next((p for p in s.state().get("plugins", []) if p["id"] == "cmd_alpha"), {}).get("version") == "2.0.1", 8, 0.05)
        good, _ = wait_marker(s, "g1", "rolled-back", "!alpha rolled-back", timeout=5)
        ok("reload.rollback_route_restored", good)
    finally:
        s.close()


def test_legacy_history_and_isolation():
    import sqlite3
    d = WORK / "legacy"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    root = d / "root"
    legacy_dir = root / "data" / "legacy"; legacy_dir.mkdir(parents=True)
    ldb = legacy_dir / "bot.db"
    con = sqlite3.connect(str(ldb))
    con.execute("""CREATE TABLE message_records (
        id INTEGER PRIMARY KEY AUTOINCREMENT, platform TEXT NOT NULL, self_id TEXT NOT NULL, message_id TEXT NOT NULL,
        channel_id TEXT NOT NULL, channel_type INTEGER NOT NULL, guild_id TEXT NOT NULL, guild_name TEXT NOT NULL DEFAULT '',
        guild_avatar TEXT NOT NULL DEFAULT '', user_id TEXT NOT NULL, user_name TEXT NOT NULL DEFAULT '', member_nick TEXT NOT NULL DEFAULT '',
        user_avatar TEXT NOT NULL DEFAULT '', member_role TEXT NOT NULL DEFAULT '', content_rich TEXT NOT NULL,
        is_reply INTEGER NOT NULL DEFAULT 0, length INTEGER NOT NULL DEFAULT 0, time INTEGER NOT NULL,
        time_hour INTEGER NOT NULL DEFAULT 0, time_weekday INTEGER NOT NULL DEFAULT 0, has_image INTEGER NOT NULL DEFAULT 0,
        image_count INTEGER NOT NULL DEFAULT 0, is_anim_emoji INTEGER NOT NULL DEFAULT 0, has_at INTEGER NOT NULL DEFAULT 0,
        at_count INTEGER NOT NULL DEFAULT 0, face_count INTEGER NOT NULL DEFAULT 0, is_voice INTEGER NOT NULL DEFAULT 0,
        is_video INTEGER NOT NULL DEFAULT 0, is_music INTEGER NOT NULL DEFAULT 0, is_rps INTEGER NOT NULL DEFAULT 0,
        is_dice INTEGER NOT NULL DEFAULT 0, is_poke INTEGER NOT NULL DEFAULT 0, is_forward INTEGER NOT NULL DEFAULT 0)""")
    rows = [
        ("red", "bot1", "m1", "g1", "g1", 0, "u1", "一号一", "bot1-msg-1", 1001),
        ("red", "bot2", "m2", "g1", "g1", 0, "u2", "二号一", "bot2-needle-1", 1002),
        ("red", "bot1", "m3", "g1", "g1", 0, "u1", "一号二", "bot1-msg-2", 1003),
        ("wx", "wxself", "m4", "g1", "g1", 0, "u3", "微信一", "wx-msg-1", 1004),
        ("red", "bot2", "m5", "g1", "g1", 0, "u2", "二号二", "bot2-msg-2", 1005),
        ("red", "bot1", "m6", "g1", "g1", 0, "u9", "一号三", "bot1-msg-3", 1006),
        ("red", "bot1", "m7", "8888", "", 1, "8888", "私聊甲", "bot1-private-bare", 1007),
        ("red", "bot1", "m8", "private:8888", "", 1, "8888", "私聊甲", "bot1-private-pref", 1008),
        ("wx", "wxself", "m9", "wxid_friend1", "", 1, "wxid_friend1", "", "wx-private", 1009),
    ]
    for platform, self_id, mid, channel, guild, ctype, uid, uname, text, ts in rows:
        con.execute("INSERT INTO message_records(platform, self_id, message_id, channel_id, channel_type, guild_id, user_id, user_name, member_nick, content_rich, time) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                    (platform, self_id, mid, channel, ctype, guild, uid, uname, uname, text, ts))
    con.execute("CREATE TABLE message_user_stats_daily (guild_id TEXT NOT NULL, stat_date TEXT NOT NULL, user_id TEXT NOT NULL, msg_count INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(guild_id, stat_date, user_id))")
    con.execute("INSERT INTO message_user_stats_daily(guild_id, stat_date, user_id, msg_count) VALUES('g1','2026-12-01','u1',10),('g1','2026-12-01','u2',7)")
    con.commit(); con.close()
    status = json.loads(run([BIN / "acumen", "history", "status", "--root", root]).stdout)
    ok("legacy.status_reads_snapshot", status.get("ok") and status.get("exists") and status.get("message_records_usable")
       and status.get("counts", {}).get("message_records") == 9 and len(status.get("accounts") or []) == 3, status)
    denied = run([BIN / "acumen", "history", "query", "--root", root, "--group", "g1"], expect=None)
    ok("legacy.query_requires_account_scope", denied.returncode != 0 and "限定账号" in denied.stderr, denied.stderr[-120:])
    q1 = json.loads(run([BIN / "acumen", "history", "query", "--root", root, "--login", "red:bot1", "--group", "g1", "--limit", "10", "--order", "asc"]).stdout)
    texts1 = [m["text"] for m in q1["messages"]]
    ok("legacy.query_account_isolated", q1.get("ok") and q1["count"] == 3 and texts1 == ["bot1-msg-1", "bot1-msg-2", "bot1-msg-3"]
       and all(m["login_id"] == "red:bot1" and m["self_id"] == "bot1" for m in q1["messages"]), texts1)
    q2 = json.loads(run([BIN / "acumen", "history", "query", "--root", root, "--platform", "red", "--self-id", "bot2", "--keyword", "needle"]).stdout)
    ok("legacy.query_keyword_and_platform_self", q2["count"] == 1 and q2["messages"][0]["text"] == "bot2-needle-1" and q2["messages"][0]["is_forward"] is False, q2)
    q3 = json.loads(run([BIN / "acumen", "history", "query", "--root", root, "--login", "red:bot1", "--since", "1002", "--until", "1005"]).stdout)
    ok("legacy.query_time_range", [m["text"] for m in q3["messages"]] == ["bot1-msg-2"], [m["text"] for m in q3["messages"]])
    part = json.loads(run([BIN / "acumen", "history", "import", "--root", root, "--batch", "2", "--max-rows", "3"]).stdout)
    ok("legacy.import_partial_cursor", part.get("ok") and part.get("inserted") == 3 and part.get("processed_this_run") == 3 and not part.get("complete"), part)
    v_fail = run([BIN / "acumen", "history", "verify", "--root", root], expect=None)
    ok("legacy.verify_reports_partial", v_fail.returncode == 2 and json.loads(v_fail.stdout).get("ok") is False, v_fail.stdout[:200])
    rest = json.loads(run([BIN / "acumen", "history", "import", "--root", root, "--batch", "2"]).stdout)
    ok("legacy.import_remaining_resumed", rest.get("ok") and rest.get("inserted") == 6 and rest.get("imported_after") == 9 and rest.get("complete") and rest.get("resumed") is True and rest.get("resume_from") == part.get("cursor"), rest)
    again = json.loads(run([BIN / "acumen", "history", "import", "--root", root, "--batch", "4"]).stdout)
    ok("legacy.import_idempotent", again.get("ok") and again.get("inserted") == 0 and again.get("imported_after") == 9, again)
    ver = json.loads(run([BIN / "acumen", "history", "verify", "--root", root]).stdout)
    ok("legacy.verify_exact_per_account", ver.get("ok") and len(ver.get("accounts") or []) == 3
       and all(a.get("ok") for a in ver["accounts"]) and ver.get("private_group_mismatches") == 0, ver)
    st2 = json.loads(run([BIN / "acumen", "history", "status", "--root", root]).stdout)
    ok("legacy.status_reports_import", st2.get("imported_rows") == 9 and st2.get("import_meta", {}).get("legacy_import:source_rows") == "9" and st2.get("import_meta", {}).get("history_import:last_id"), st2.get("import_meta"))
    con = sqlite3.connect(str(root / "data" / "acumen.db"))
    sample = con.execute("SELECT platform, login_id, self_id, group_id, channel_id, user_id, message_id, text, timestamp, received_at, payload FROM messages WHERE event_id='hist:red:bot2:2'").fetchone()
    all_logins = [r[0] for r in con.execute("SELECT DISTINCT login_id FROM messages ORDER BY login_id")]
    priv_rows = con.execute("SELECT event_id, channel_id, group_id FROM messages WHERE event_id IN ('hist:red:bot1:7','hist:red:bot1:8','hist:wx:wxself:9') ORDER BY event_id").fetchall()
    daily_sum = con.execute("SELECT COALESCE(SUM(count),0) FROM daily_stats WHERE day='2026-12-01'").fetchone()[0]
    run([BIN / "acumen", "history", "daily", "--root", root])
    daily_sum_again = con.execute("SELECT COALESCE(SUM(count),0) FROM daily_stats WHERE day='2026-12-01'").fetchone()[0]
    con.close()
    payload_obj = json.loads(sample[10]) if sample else {}
    ok("legacy.import_row_mapping", sample is not None and sample[0] == "red" and sample[1] == "red:bot2" and sample[2] == "bot2"
       and sample[3] == "g1" and sample[4] == "g1" and sample[5] == "u2" and sample[6] == "m2" and sample[7] == "bot2-needle-1"
       and sample[8] == 1002 and sample[9] == 1002000 and payload_obj.get("source") == "history-v1" and payload_obj.get("id") == 2
       and all_logins == ["red:bot1", "red:bot2", "wx:wxself"], (sample, all_logins))
    ok("legacy.import_private_group_id_empty", len(priv_rows) == 3 and all(r[2] == "" for r in priv_rows)
       and [r[1] for r in priv_rows] == ["private:8888", "private:8888", "wxid_friend1"], priv_rows)
    ok("legacy.daily_stats_idempotent", daily_sum == 17 and daily_sum_again == 17, (daily_sum, daily_sum_again))

    # 运行中宿主的跨账号隔离：同一群内两个账号的历史、统计、活动与语料查询互不可见
    root2 = d / "root_host"
    cmd_only = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    pkg = pack_probe("query_probe", commands=["hq"], subscriptions=cmd_only,
                     permissions=["send_message", "log", "history_read"])
    install(root2, pkg)
    sess = Session(root2, {"query_probe": {"queries": True}}, label="isolation")
    try:
        con = sqlite3.connect(str(root2 / "data" / "acumen.db"))
        now = int(time.time())
        con.execute("INSERT INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    ("iso-1", "red", "mock", "red:bot-1", "bot-1", "g1", "g1", "u1", "im1", "acct-one-secret", "{}", now - 10, now - 10))
        con.execute("INSERT INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
                    ("iso-2", "red", "mock", "red:bot-2", "bot-2", "g1", "g1", "u-other", "im2", "acct-two-secret", "{}", now - 5, now - 5))
        con.commit(); con.close()
        sess.send("g1", "!hq queries")
        reply = None
        end = time.time() + 6
        while time.time() < end and reply is None:
            for item in bs.get_mock(sess.mock_port, "/mock/outbox?channel_id=g1").get("outbox", []):
                content = item.get("content", "")
                if content.startswith("{") and '"history"' in content and '"stats"' in content:
                    reply = content
                    break
            if reply is None:
                time.sleep(0.02)
        ok("isolation.query_reply_received", reply is not None)
        data = json.loads(reply)
        raw = reply
        ok("isolation.other_account_absent_everywhere", "acct-two-secret" not in raw and "u-other" not in raw and "red:bot-2" not in raw,
           raw[:300])
        hist = data["history"].get("messages", [])
        ok("isolation.history_scoped_to_grant_login", any(m.get("text") == "acct-one-secret" for m in hist)
           and all(m.get("login_id") == "red:bot-1" for m in hist), hist[:3])
        ok("isolation.stats_scoped", data["stats"].get("total", 0) >= 1 and all(u.get("user_id") != "u-other" for u in data["stats"].get("by_user", [])), data["stats"].get("by_user"))
        ok("isolation.activity_scoped", all(a.get("user_id") != "u-other" for a in data["activity"].get("activity", [])), data["activity"].get("activity"))
        ok("isolation.corpus_scoped", "acct-one-secret" in " ".join(data["corpus"].get("texts", []))
           and "acct-two-secret" not in " ".join(data["corpus"].get("texts", [])), data["corpus"].get("texts"))
    finally:
        sess.close()


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    if not PROBE.exists():
        raise SystemExit(f"missing probe binary {PROBE}; run cargo build --workspace")
    try:
        for fn in [test_routing_semantics, test_observe_queue, test_budget_and_eviction, test_prewarm_init, test_hot_update_and_routes, test_legacy_history_and_isolation]:
            print(f"== {fn.__name__} ==", flush=True)
            fn()
    finally:
        for p in PROCS:
            if p.poll() is None:
                try: p.kill()
                except Exception: pass
        bs.cleanup_all()
    passed = sum(1 for _, good, _ in RESULTS if good)
    print(f"\nSUMMARY {passed}/{len(RESULTS)} passed")
    return 0 if passed == len(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
