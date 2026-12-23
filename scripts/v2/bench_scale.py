#!/usr/bin/env python3
"""规模实测：500 个可复现探针包与对照组（只启用同 2 个插件）。

用法：
  cargo build --workspace && cargo build --release -p acumen-probe
  python3 scripts/v2/bench_scale.py                 # 全量（缓存包与安装结果）
  python3 scripts/v2/bench_scale.py --baseline      # 额外跑 2.0.1 基线二进制
  python3 scripts/v2/bench_scale.py --audit-only    # 只做零唤醒审计
环境变量：
  AC2_SCALE_WORK   工作目录（默认 $PREFIX/tmp/ac2-scale）
  AC2_BASELINE_BIN 基线 acumen2 所在目录（默认 $PREFIX/tmp/ac2-baseline-2.0.1）
"""
import argparse, hashlib, http.client, json, os, shutil, signal, socket, statistics, subprocess, sys, threading, time, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = ROOT / "target/debug"
PROBE_BIN = ROOT / "target/release/acumen-probe"
BASELINE_DIR = Path(os.environ.get("AC2_BASELINE_BIN", str(PREFIX / "tmp" / "ac2-baseline-2.0.1")))
WORK = Path(os.environ.get("AC2_SCALE_WORK", str(PREFIX / "tmp" / "ac2-scale")))
OUT = ROOT / "docs" / "v2" / "scale-results.json"
SAMPLES_OUT = ROOT / "docs" / "v2" / "scale-samples.json"
TOTAL_PROBES = 500
HIT_COMMAND = "pk000"
HIT_KEYWORD = "HITMARK"
RATE_PER_SEC = 100.0
ROUNDS = 5
PER_ROUND = 1000
WARMUP = 20
GROUPS8 = ["g1", "g2", "g3", "g4", "g5", "g6", "g7", "g8"]
PROCS = []
CLK_TCK = os.sysconf("SC_CLK_TCK")


def log(msg):
    print(msg, flush=True)


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def percentile(values, p):
    if not values:
        return None
    xs = sorted(values)
    return xs[min(len(xs) - 1, max(0, int(round((p / 100.0) * (len(xs) - 1)))))]


def summary_ms(values):
    if not values:
        return {"n": 0}
    ms = [v * 1000.0 for v in values]
    return {
        "n": len(ms),
        "p50": round(percentile(ms, 50), 3),
        "p95": round(percentile(ms, 95), 3),
        "p99": round(percentile(ms, 99), 3),
        "min": round(min(ms), 3),
        "max": round(max(ms), 3),
        "mean": round(statistics.fmean(ms), 3),
    }


def http_json(conn_factory, method, path, body=None, timeout=10):
    conn = conn_factory()
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    conn.request(method, path, body=data, headers=headers)
    r = conn.getresponse()
    raw = r.read()
    conn.close()
    text = raw.decode(errors="replace")
    try:
        return r.status, json.loads(text)
    except Exception:
        return r.status, text


def get_mock(port, path, timeout=5):
    return http_json(lambda: http.client.HTTPConnection("127.0.0.1", port, timeout=timeout), "GET", path)[1]


def post_mock(port, path, body=None, timeout=10):
    return http_json(lambda: http.client.HTTPConnection("127.0.0.1", port, timeout=timeout), "POST", path, body or {})[1]


def get_state(port, token):
    return http_json(lambda: http.client.HTTPConnection("127.0.0.1", port, timeout=10), "GET", f"/api/state?t={token}")[1]


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def run(args, env=None, timeout=300):
    merged = os.environ.copy()
    if env:
        merged.update(env)
    p = subprocess.run(args, cwd=ROOT, env=merged, capture_output=True, text=True, timeout=timeout)
    if p.returncode != 0:
        raise RuntimeError(f"cmd failed ({p.returncode}): {' '.join(map(str, args))}\nSTDOUT {p.stdout[-500:]}\nSTDERR {p.stderr[-1200:]}")
    return p


# ---------------------------------------------------------------------------
# 包与实例构建
# ---------------------------------------------------------------------------
def probe_manifest(idx):
    feature = f"probe_{idx:03d}"
    command = f"pk{idx:03d}"
    if idx == 0:
        # 命中回显放在低优先级，旧宿主无路由时会被迫先跑完其余无关插件，对比更接近真实影响
        subs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 90, "filter": {"command_only": True}}]
    elif idx == 1:
        subs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 49, "filter": {"keywords_any": [HIT_KEYWORD]}}]
    else:
        subs = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    return {
        "manifest_version": 1, "id": feature, "version": "2.0.1",
        "display_name": feature, "summary": "规模验收探针", "tagline": "规模探针",
        "section": "system", "rank": 50, "keywords": [feature],
        "commands": [{"name": command, "aliases": [], "args": "<内容>", "note": "原样回显参数", "scope": "any", "prefix": True}],
        "help_text": "规模与路由验收探针：收到本包命令后回显参数。",
        "protocol": {"min": 1, "max": 1},
        "platform": {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]},
        "permissions": ["send_message", "log"], "features": [feature], "requires": [],
        "config": [
            {"key": "enabled", "label": "启用", "kind": "bool", "default": True, "description": "启用探针"},
            {"key": "trace", "label": "调用留痕", "kind": "bool", "default": False, "description": "每次事件写 trace.log"},
            {"key": "sleep_ms", "label": "处理延迟", "kind": "int", "default": 0, "min": 0, "max": 5000, "description": "每次事件前延迟毫秒"},
            {"key": "reply", "label": "回显", "kind": "bool", "default": True, "description": "收到本包命令时回复参数"},
            {"key": "rewrite_from", "label": "改写触发", "kind": "string", "default": "", "description": "文本包含时改写"},
            {"key": "rewrite_to", "label": "改写结果", "kind": "string", "default": "", "description": "改写后的文本"},
            {"key": "queries", "label": "历史查询探针", "kind": "bool", "default": False, "description": "命令参数为 queries 时返回历史查询结果"},
        ],
        "subscriptions": subs, "panels": [], "resources": [],
        "entry": "bin/acumen-probe", "config_version": 1, "state_schema": 1,
        "release_notes": "规模验收探针包",
    }


def build_packages():
    pkg_dir = WORK / "packages"
    manifest_dir = WORK / "manifests"
    pkg_dir.mkdir(parents=True, exist_ok=True)
    manifest_dir.mkdir(parents=True, exist_ok=True)
    missing = []
    for idx in range(TOTAL_PROBES):
        mf = manifest_dir / f"probe_{idx:03d}.json"
        pkg = pkg_dir / f"probe_{idx:03d}.apkg"
        if not pkg.exists() or not mf.exists():
            mf.write_text(json.dumps(probe_manifest(idx), ensure_ascii=False, indent=2))
            missing.append((mf, pkg))
    if missing:
        log(f"[build] packing {len(missing)} probe packages ...")
        t0 = time.time()
        def pack_one(item):
            mf, pkg = item
            tmp = pkg.with_suffix(".tmp")
            run([str(BIN / "acumen2"), "pack", "--manifest", str(mf), "--binary", str(PROBE_BIN), "--out", str(tmp)], timeout=120)
            tmp.replace(pkg)
        with ThreadPoolExecutor(max_workers=8) as ex:
            for fut in ex.map(pack_one, missing):
                pass
        log(f"[build] packed {len(missing)} in {time.time()-t0:.1f}s")
    return pkg_dir


def install_root(root, pkg_dir, indexes):
    state_file = root / "state" / "packages.json"
    installed = set()
    if state_file.exists():
        try:
            state = json.loads(state_file.read_text())
            installed = {p.get("id") for p in state.get("packages", {}).values()} if isinstance(state.get("packages"), dict) else set()
        except Exception:
            installed = set()
    todo = [i for i in indexes if f"probe_{i:03d}" not in installed]
    if todo:
        log(f"[install] {root.name}: installing {len(todo)} packages ...")
        t0 = time.time()
        for n, idx in enumerate(todo):
            run([str(BIN / "acumen2"), "install", str(pkg_dir / f"probe_{idx:03d}.apkg"), "--root", str(root)], timeout=120)
            if (n + 1) % 100 == 0:
                log(f"[install] {root.name}: {n+1}/{len(todo)} ({time.time()-t0:.1f}s)")
        log(f"[install] {root.name}: done {len(todo)} in {time.time()-t0:.1f}s")


def write_config(root, mock_port, console_port, enabled_count, audit=False, sleep_map=None):
    lines = [
        'command_prefix = ["!"]',
        '',
        '[[bots]]',
        'id = "mock"',
        'enabled = true',
        'protocol = "satori"',
        f'url = "http://127.0.0.1:{mock_port}"',
        'token = "devtoken"',
        '',
        '[console]',
        'enabled = true',
        f'port = {console_port}',
    ]
    for idx in range(TOTAL_PROBES):
        feature = f"probe_{idx:03d}"
        if idx >= enabled_count:
            lines += ['', f'[plugins.{feature}]', 'enabled = false']
        elif audit:
            lines += ['', f'[plugins.{feature}]', 'enabled = true', 'trace = true', 'reply = true']
    if sleep_map:
        for feature, ms in sleep_map.items():
            if f"[plugins.{feature}]" not in "\n".join(lines):
                lines += ['', f'[plugins.{feature}]']
            else:
                lines += ['']
            lines += [f'sleep_ms = {ms}']
    (root / "config.toml").write_text("\n".join(lines) + "\n")


# ---------------------------------------------------------------------------
# 进程与采样
# ---------------------------------------------------------------------------
def start(args, env=None, log_path=None):
    merged = os.environ.copy()
    if env:
        merged.update(env)
    out = open(log_path, "wb") if log_path else subprocess.DEVNULL
    p = subprocess.Popen(args, cwd=ROOT, env=merged, stdout=out, stderr=subprocess.STDOUT)
    PROCS.append((p, out))
    return p


def stop(p, sig=signal.SIGTERM):
    if p is None:
        return
    if p.poll() is None:
        try:
            p.send_signal(sig)
        except Exception:
            pass
        try:
            p.wait(timeout=6)
        except Exception:
            try:
                p.kill(); p.wait(timeout=3)
            except Exception:
                pass


def cleanup_all():
    for p, out in PROCS:
        if p.poll() is None:
            try:
                p.kill()
            except Exception:
                pass
        if out and out is not subprocess.DEVNULL:
            try:
                out.close()
            except Exception:
                pass
    PROCS.clear()
    time.sleep(0.2)
    # 清理本次工作目录下确认的孤儿探针进程
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            stat = open(f"/proc/{pid}/stat").read()
            ppid = int(stat.rpartition(")")[2].split()[1])
            cmd = open(f"/proc/{pid}/cmdline", "rb").read().replace(b"\0", b" ").decode(errors="replace")
        except Exception:
            continue
        if ppid == 1 and str(WORK) in cmd and "acumen-" in cmd:
            try:
                os.kill(int(pid), signal.SIGKILL)
            except Exception:
                pass


class HostSession:
    def __init__(self, binary_dir, root, enabled_count, env_extra=None, audit=False, sleep_map=None, label=""):
        self.binary_dir = Path(binary_dir)
        self.root = Path(root)
        self.enabled_count = enabled_count
        self.label = label
        self.mock_port = free_port()
        self.console_port = free_port()
        write_config(self.root, self.mock_port, self.console_port, enabled_count, audit=audit, sleep_map=sleep_map)
        for stale in [self.root / "state" / "console-url.txt", self.root / "state" / "console-token"]:
            if stale.exists():
                stale.unlink()
        self.mock_log = WORK / "logs" / f"{label}-mock.log"
        self.host_log = WORK / "logs" / f"{label}-host.log"
        self.mock_log.parent.mkdir(parents=True, exist_ok=True)
        self.mock_log.write_bytes(b"")
        self.host_log.write_bytes(b"")
        self.mock = start([str(self.binary_dir / "acumen-mock-satori"), "--listen", f"127.0.0.1:{self.mock_port}", "--token", "devtoken", "--self-id", "bot-1"], log_path=self.mock_log)
        env = {"ACUMEN2_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_IDLE_TTL_MS": "60000"}
        if env_extra:
            env.update(env_extra)
        t_start = time.monotonic()
        self.host = start([str(self.binary_dir / "acumen2"), "serve", "--root", str(self.root)], env=env, log_path=self.host_log)
        if not wait_until(lambda: (self.root / "state" / "console-token").exists() and len((self.root / "state" / "console-token").read_text().strip()) > 8, 20):
            raise RuntimeError(f"console not ready: {self.host_log.read_text(errors='replace')[-800:]}")
        self.startup_ms = round((time.monotonic() - t_start) * 1000, 1)
        self.token = (self.root / "state" / "console-token").read_text().strip()
        if not wait_until(lambda: get_mock(self.mock_port, "/mock/state").get("identified") == 1, 20):
            raise RuntimeError("satori mock not identified")
        self.host_pid = self.host.pid

    def close(self):
        stop(self.host)
        stop(self.mock)
        time.sleep(0.15)

    def state(self):
        return get_state(self.console_port, self.token)

    def reset_mock(self):
        post_mock(self.mock_port, "/mock/reset", {})

    def send(self, group, text, user="u1"):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        return post_mock(self.mock_port, "/mock/event", body)


def proc_pids(host_pid, root):
    pids = [host_pid]
    for pid in os.listdir("/proc"):
        if not pid.isdigit():
            continue
        try:
            stat = open(f"/proc/{pid}/stat").read()
            ppid = int(stat.rpartition(")")[2].split()[1])
            if ppid != host_pid:
                continue
            cmd = open(f"/proc/{pid}/cmdline", "rb").read().decode(errors="replace")
            if str(root) in cmd or "acumen-probe" in cmd:
                pids.append(int(pid))
        except Exception:
            pass
    return pids


def pss_kb(pid):
    try:
        for line in open(f"/proc/{pid}/smaps_rollup"):
            if line.startswith("Pss:"):
                return int(line.split()[1])
    except Exception:
        return 0


def cpu_ticks(pid):
    try:
        stat = open(f"/proc/{pid}/stat").read()
        rest = stat.rpartition(")")[2].split()
        return int(rest[11]) + int(rest[12])
    except Exception:
        return 0


def sample_system(host_pid, root):
    pids = proc_pids(host_pid, root)
    total_pss = sum(pss_kb(p) for p in pids)
    total_cpu = sum(cpu_ticks(p) for p in pids)
    return {"pids": len(pids), "plugin_pids": max(0, len(pids) - 1), "pss_kb": total_pss, "cpu_ticks": total_cpu}


class SystemSampler:
    def __init__(self, host_pid, root, interval=0.02):
        self.host_pid = host_pid; self.root = root; self.interval = interval
        self.stop_ev = threading.Event(); self.max_pss = 0; self.max_pids = 0; self.thread = None

    def _run(self):
        while not self.stop_ev.is_set():
            s = sample_system(self.host_pid, self.root)
            self.max_pss = max(self.max_pss, s["pss_kb"])
            self.max_pids = max(self.max_pids, s["plugin_pids"])
            self.stop_ev.wait(self.interval)

    def start(self):
        self.thread = threading.Thread(target=self._run, daemon=True); self.thread.start()

    def stop(self):
        self.stop_ev.set()
        if self.thread:
            self.thread.join(timeout=2)
        return {"peak_total_pss_kb": self.max_pss, "peak_plugin_pids": self.max_pids}


class OutboxPoller:
    """按 offset 增量轮询 mock outbox，记录每个 marker 首次出现时间与重复次数。"""
    def __init__(self, port, groups, expected_markers):
        self.port = port; self.groups = list(groups); self.expected = set(expected_markers)
        self.seen_at = {}; self.counts = {}
        self.stop_ev = threading.Event(); self.threads = []
        self.conns = {}

    def _poll(self, group):
        offset = 0
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        while not self.stop_ev.is_set():
            try:
                conn.request("GET", f"/mock/outbox?channel_id={group}&offset={offset}")
                r = conn.getresponse(); raw = r.read()
                if r.status != 200:
                    time.sleep(0.002); continue
                data = json.loads(raw)
                items = data.get("outbox", [])
                if items:
                    now = time.monotonic()
                    for item in items:
                        content = item.get("content", "")
                        for marker in self.expected:
                            if marker in content:
                                self.counts[marker] = self.counts.get(marker, 0) + 1
                                if marker not in self.seen_at:
                                    self.seen_at[marker] = now
                    offset += len(items)
                if len(self.seen_at) >= len(self.expected):
                    break
            except Exception:
                try:
                    conn.close()
                except Exception:
                    pass
                conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
            time.sleep(0.001)
        try:
            conn.close()
        except Exception:
            pass

    def start(self):
        for g in self.groups:
            t = threading.Thread(target=self._poll, args=(g,), daemon=True)
            self.threads.append(t); t.start()

    def wait(self, timeout):
        end = time.time() + timeout
        for t in self.threads:
            t.join(timeout=max(0.1, end - time.time()))
        self.stop_ev.set()

    def stop(self):
        self.stop_ev.set()
        for t in self.threads:
            t.join(timeout=1)


def paced_send(session, items, rate=RATE_PER_SEC, workers=1):
    """平滑定速发送（单连接顺序，落后时不追帧爆发）。items: list of (group, text)。"""
    interval = 1.0 / rate
    boxes = [None] * len(items)
    conn = http.client.HTTPConnection("127.0.0.1", session.mock_port, timeout=10)

    def post(idx, group, text):
        nonlocal conn
        t0 = time.monotonic()
        status = 0; err = ""
        try:
            body = json.dumps({"group_id": group, "channel_id": group, "user_id": "u1", "text": text}).encode()
            conn.request("POST", "/mock/event", body=body, headers={"content-type": "application/json"})
            r = conn.getresponse(); r.read()
            status = r.status
            if status != 200:
                err = f"http {status}"
            t1 = time.monotonic()
        except Exception as e:
            err = repr(e)
            t1 = time.monotonic()
            try:
                conn.close()
            except Exception:
                pass
            conn = http.client.HTTPConnection("127.0.0.1", session.mock_port, timeout=10)
        boxes[idx] = (t0, t1, status, err)

    next_t = time.monotonic()
    for idx, (group, text) in enumerate(items):
        now = time.monotonic()
        if next_t > now:
            time.sleep(next_t - now)
        post(idx, group, text)
        # 落后时不追帧：下一帧从当前时刻重新起算，保持平滑且不超过目标速率
        next_t = max(next_t + interval, time.monotonic())
    try:
        conn.close()
    except Exception:
        pass
    return boxes


def state_delta(before, after):
    def num(state, key):
        return (state.get("dispatch") or {}).get(key, 0) or 0
    delta = {k: num(after, k) - num(before, k) for k in [
        "events_total", "candidates_total", "sync_calls_total", "observe_enqueued_total",
        "observe_done_total", "observe_failed_total", "observe_timeout_total", "observe_dropped_total"]}
    fb = (before.get("dispatch") or {}).get("features", {}) or {}
    fa = (after.get("dispatch") or {}).get("features", {}) or {}
    touched = {}
    for feature, counters in fa.items():
        prev = fb.get(feature, {})
        diff = {k: counters.get(k, 0) - (prev.get(k, 0) if prev else 0) for k in counters}
        if any(v != 0 for v in diff.values()):
            touched[feature] = diff
    delta["features_touched"] = touched
    return delta


def warmup_fixed(session, root, count=WARMUP, wait_s=15.0):
    markers = [f"WARM-{time.time_ns()}-{i}" for i in range(count)]
    poller = OutboxPoller(session.mock_port, ["g1"], markers)
    poller.start()
    t0 = time.monotonic()
    items = [("g1", f"!{HIT_COMMAND} {HIT_KEYWORD} {m}") for m in markers]
    boxes = paced_send(session, items, rate=200.0)
    poller.wait(wait_s)
    poller.stop()
    ok = all(m in poller.seen_at for m in markers)
    if not ok:
        raise RuntimeError(f"warmup incomplete: {len(poller.seen_at)}/{len(markers)} host_log={session.host_log.read_text(errors='replace')[-600:]}")
    # 等待 2 个命中插件常驻
    deadline = time.time() + 5
    while time.time() < deadline:
        st = session.state()
        alive = {w["feature"] for w in st.get("workers", []) if w.get("alive")}
        if {"probe_000", "probe_001"} <= alive:
            return st
        time.sleep(0.05)
    return session.state()


def summarize_values_ms(values):
    if not values:
        return {"n": 0}
    xs = sorted(values)
    return {
        "n": len(xs),
        "p50": round(percentile(xs, 50), 3),
        "p95": round(percentile(xs, 95), 3),
        "p99": round(percentile(xs, 99), 3),
        "max": round(xs[-1], 3),
        "mean": round(statistics.fmean(xs), 3),
    }


def run_fixed(session, root, scenario, rounds=ROUNDS, per_round=PER_ROUND, rate=RATE_PER_SEC, base_label="", timeout_extra=12.0):
    groups = ["g1"] if scenario == "single" else GROUPS8
    all_rounds = []
    raw_rounds = []
    for rnd in range(rounds):
        session.reset_mock()
        run_tag = f"{base_label}r{rnd}"
        markers = [f"{run_tag}-{i:04d}" for i in range(per_round)]
        items = []
        for i, marker in enumerate(markers):
            group = groups[i % len(groups)]
            items.append((group, f"!{HIT_COMMAND} {HIT_KEYWORD} {marker}"))
        before_state = session.state()
        before_events = (before_state.get("dispatch") or {}).get("events_total", 0)
        mock_before = get_mock(session.mock_port, "/mock/state").get("events", 0)
        before_sys = sample_system(session.host_pid, root)
        sampler = SystemSampler(session.host_pid, root)
        sampler.start()
        poller = OutboxPoller(session.mock_port, groups, markers)
        poller.start()
        t_phase = time.monotonic()
        boxes = paced_send(session, items, rate=rate)
        send_done = time.monotonic()
        poller.wait(timeout=per_round / rate + timeout_extra)
        peak = sampler.stop()
        poller.stop()
        mock_events_delta = get_mock(session.mock_port, "/mock/state").get("events", 0) - mock_before
        # 等宿主事件计数落齐（回执已见后处理收尾），避免计数器跨轮竞态
        wait_until(lambda: (session.state().get("dispatch") or {}).get("events_total", 0) >= before_events + per_round, 3.0, 0.01)
        after_state = session.state()
        after_sys = sample_system(session.host_pid, root)
        send_errors = [(b[2], b[3]) for b in boxes if b[3]]
        missing = [m for m in markers if m not in poller.seen_at]
        dup = [m for m in markers if poller.counts.get(m, 0) > 1]
        lat = []
        for i, marker in enumerate(markers):
            if marker in poller.seen_at and boxes[i] is not None:
                lat.append(poller.seen_at[marker] - boxes[i][0])
        delta = state_delta(before_state, after_state)
        cpu_ms = (after_sys["cpu_ticks"] - before_sys["cpu_ticks"]) * 1000.0 / CLK_TCK
        elapsed = (max(poller.seen_at.values()) if poller.seen_at else send_done) - t_phase
        r = {
            "round": rnd,
            "sent": per_round,
            "received": len(poller.seen_at),
            "missing": len(missing),
            "missing_sample": missing[:3],
            "duplicates": len(dup),
            "send_errors": len(send_errors),
            "send_error_sample": send_errors[:2],
            "mock_events_delta": mock_events_delta,
            "e2e_ms": summary_ms(lat),
            "throughput_events_per_s": round(per_round / elapsed, 2) if elapsed > 0 else None,
            "send_window_s": round(send_done - t_phase, 3),
            "phase_elapsed_s": round(elapsed, 3),
            "cpu_ms_total": round(cpu_ms, 1),
            "pss_before_kb": before_sys["pss_kb"],
            "pss_after_kb": after_sys["pss_kb"],
            "peak": peak,
            "dispatch_delta": delta,
            "host_route_ms": (after_state.get("dispatch") or {}).get("route_ms"),
            "host_handler_ms": (after_state.get("dispatch") or {}).get("handler_ms"),
            "host_queue_ms": (after_state.get("dispatch") or {}).get("queue_ms"),
            "alive_plugins": sorted({w["feature"] for w in after_state.get("workers", []) if w.get("alive")}),
            "worker_wakes_total": sum((f.get("wakes", 0) or 0) for f in ((after_state.get("dispatch") or {}).get("features", {}) or {}).values()),
            "worker_evictions_total": sum((f.get("evictions", 0) or 0) for f in ((after_state.get("dispatch") or {}).get("features", {}) or {}).values()),
        }
        all_rounds.append(r)
        raw_rounds.append({"round": rnd, "latencies_s": [round(v, 6) for v in lat]})
        log(f"  [{base_label}{scenario}] round {rnd+1}/{rounds}: recv={r['received']} miss={r['missing']} dup={r['duplicates']} "
            f"p50={r['e2e_ms'].get('p50')} p95={r['e2e_ms'].get('p95')} p99={r['e2e_ms'].get('p99')} "
            f"calls={delta['sync_calls_total']} cand={delta['candidates_total']} mock_ev={mock_events_delta} send_err={len(send_errors)} "
            f"cpu={r['cpu_ms_total']}ms pss={r['pss_after_kb']}kB")
    # aggregate percentiles across all samples
    all_lat = sorted([x for rr in raw_rounds for x in rr["latencies_s"]])
    agg = summary_ms(all_lat)
    p95s = [r["e2e_ms"]["p95"] for r in all_rounds if r["e2e_ms"].get("n")]
    return {
        "scenario": scenario,
        "groups": groups,
        "rate_per_s": rate,
        "rounds": rounds,
        "per_round": per_round,
        "latency_ms_all_samples": agg,
        "round_p95_ms": p95s,
        "round_p95_median_ms": round(statistics.median(p95s), 3) if p95s else None,
        "rounds_detail": all_rounds,
        "raw_samples": raw_rounds,
    }


def run_zero(session, root, rounds=3, per_round=PER_ROUND, rate=RATE_PER_SEC):
    """零命中：普通消息不命中任何插件；批次后发一条命中命令作栅栏，验证零丢失与宿主路由开销。"""
    out = []
    for rnd in range(rounds):
        session.reset_mock()
        tag = f"ZEROr{rnd}"
        marker = f"{tag}-FENCE"
        before_state = session.state()
        before_sys = sample_system(session.host_pid, root)
        before_events = (before_state.get("dispatch") or {}).get("events_total", 0)
        items = [("g1", f"plain message {tag}-{i:04d}") for i in range(per_round)]
        t_phase = time.monotonic()
        boxes = paced_send(session, items, rate=rate)
        last_send = boxes[-1][0]
        # 等 1000 条普通消息处理完（事件计数到位），取该批的宿主路由指标
        wait_until(lambda: (session.state().get("dispatch") or {}).get("events_total", 0) >= before_events + per_round, 8, 0.02)
        plain_state = session.state()
        plain_route = (plain_state.get("dispatch") or {}).get("route_ms")
        recent_routes = [f.get("route_ms", 0.0) for f in ((plain_state.get("dispatch") or {}).get("recent_flows") or []) if f.get("topic") == "message.created" and f.get("candidates") == 0]
        recent_route_summary = summarize_values_ms(recent_routes)
        poller = OutboxPoller(session.mock_port, ["g1"], [marker])
        poller.start()
        session.send("g1", f"!{HIT_COMMAND} {HIT_KEYWORD} {marker}")
        poller.wait(timeout=10)
        fence_t1 = poller.seen_at.get(marker)
        poller.stop()
        after_state = session.state()
        after_sys = sample_system(session.host_pid, root)
        delta = state_delta(before_state, after_state)
        drain_s = (fence_t1 - last_send) if fence_t1 else None
        total_s = (fence_t1 - t_phase) if fence_t1 else None
        rec = {
            "round": rnd, "plain_messages": per_round, "fence_received": marker in poller.seen_at,
            "zero_batch_elapsed_s": round(total_s, 3) if total_s else None,
            "drain_after_last_send_ms": round(drain_s * 1000, 2) if drain_s is not None else None,
            "dispatch_delta": delta,
            "plain_host_route_ms": plain_route,
            "plain_recent_route_ms": recent_route_summary,
            "host_route_ms": (after_state.get("dispatch") or {}).get("route_ms"),
            "cpu_ms_total": round((after_sys["cpu_ticks"] - before_sys["cpu_ticks"]) * 1000.0 / CLK_TCK, 1),
            "events_expected": per_round + 1,
            "candidates_in_plain": None,
        }
        # plain 消息期待候选 0：总候选增量 = 栅栏消息的 1（probe_000 命令）+ 1（probe_001 关键词）=2
        rec["candidates_in_plain"] = delta["candidates_total"] - 2
        out.append(rec)
        log(f"  [{tag}] plain_candidates={rec['candidates_in_plain']} fence_ok={rec['fence_received']} drain={rec['drain_after_last_send_ms']}ms route={rec['host_route_ms']}")
    return out


def audit_zero_wake(root, enabled_count):
    """全量 500 启用 + 每个探针 trace=true：验证无关插件零候选/零调用/零唤醒，且不落任何 trace.log。"""
    for p in (root / "data" / "plugins").glob("probe_*/trace.log"):
        try:
            p.unlink()
        except Exception:
            pass
    session = HostSession(BIN, root, enabled_count, audit=True, label="audit")
    try:
        hit_markers = [f"AUDIT-HIT-{i}" for i in range(5)]
        poller = OutboxPoller(session.mock_port, ["g1"], hit_markers)
        poller.start()
        for m in hit_markers:
            session.send("g1", f"!{HIT_COMMAND} {HIT_KEYWORD} {m}")
        poller.wait(10); poller.stop()
        for i in range(10):
            session.send("g1", f"plain audit note {i}")
        time.sleep(0.8)
        st = session.state()
        session.close()
        traced = {}
        for f in (root / "data" / "plugins").glob("probe_*/trace.log"):
            lines = [l for l in f.read_text().splitlines() if l.strip()]
            if lines:
                traced[f.parent.name] = len(lines)
        dispatch = st.get("dispatch") or {}
        feature_counters = dispatch.get("features") or {}
        nonzero = {k: v for k, v in feature_counters.items() if any(v.get(x, 0) for x in ("candidates", "calls", "wakes"))}
        result = {
            "enabled_count": enabled_count,
            "hit_replies": len([m for m in hit_markers if m in poller.seen_at]),
            "traced_features": traced,
            "dispatch_features_nonzero": sorted(nonzero.keys()),
            "alive_workers": sorted({w["feature"] for w in st.get("workers", []) if w.get("alive")}),
            "events_total": dispatch.get("events_total"),
            "sync_calls_total": dispatch.get("sync_calls_total"),
            "candidates_total": dispatch.get("candidates_total"),
            "unrelated_calls_zero": set(nonzero.keys()) <= {"probe_000", "probe_001"},
            "unrelated_trace_zero": set(traced.keys()) <= {"probe_000", "probe_001"},
        }
        log(f"  [audit] {json.dumps(result, ensure_ascii=False)}")
        return result
    finally:
        try:
            session.close()
        except Exception:
            pass


def measure_variant(name, binary_dir, env_extra, tiers, scenarios, baseline=False, rounds=ROUNDS, per_round=PER_ROUND, warmup_count=WARMUP):
    result = {"variant": name, "tiers": {}}
    pkg_dir = WORK / "packages"
    for tier in tiers:
        if tier == "control":
            root = WORK / "root_control"
            install_root(root, pkg_dir, [0, 1])
            enabled = 2
        elif tier == "disabled500" or tier.startswith("installed"):
            root = WORK / "root_scale"
            enabled = 2
        else:
            n = int(tier)
            root = WORK / "root_scale"
            enabled = n
        label = f"{name}-{tier}"
        log(f"[{name}] tier={tier} enabled={enabled} installed={'2' if tier=='control' else TOTAL_PROBES}")
        try:
            session = HostSession(binary_dir, root, enabled, env_extra=env_extra, label=label)
        except Exception as e:
            log(f"[{name}] tier={tier} startup failed: {e}")
            result["tiers"][tier] = {"error": str(e)}
            continue
        tier_out = {"enabled": enabled, "installed": 2 if tier == "control" else TOTAL_PROBES, "host_startup_ms": session.startup_ms, "scenarios": {}}
        try:
            # 基线二进制按小样本跑，避免 500 插件全量调用把单轮拖到不可接受
            r_use, n_use = (1, 1) if baseline else (rounds, per_round)
            try:
                # 冷启动第一条命中消息（含进程拉起、握手、init 预热）
                cold_marker = f"COLD-{name}-{tier}-{time.time_ns()}"
                cpoller = OutboxPoller(session.mock_port, ["g1"], [cold_marker])
                cpoller.start()
                ct0 = time.monotonic()
                session.send("g1", f"!{HIT_COMMAND} {HIT_KEYWORD} {cold_marker}")
                cpoller.wait(30)
                cold_ms = round((cpoller.seen_at[cold_marker] - ct0) * 1000, 3) if cold_marker in cpoller.seen_at else None
                cpoller.stop()
                st = warmup_fixed(session, root, 1 if baseline else warmup_count, 120.0 if baseline else 15.0)
                alive = sorted({w["feature"] for w in st.get("workers", []) if w.get("alive")})
                tier_out["cold_first_hit_ms"] = cold_ms
                tier_out["warm_alive_workers"] = alive
                for scenario in scenarios:
                    if scenario == "zero":
                        continue
                    if scenario == "eight" and not (tier == "control" or (tier.isdigit() and int(tier) >= 500)):
                        continue
                    log(f"[{name}] tier={tier} scenario={scenario} rounds={r_use} per_round={n_use}")
                    res = run_fixed(session, root, scenario, rounds=r_use, per_round=n_use, base_label=f"{name}-{tier}-{scenario}-", timeout_extra=180.0 if baseline else 12.0)
                    tier_out["scenarios"][scenario] = res
                if not baseline and "zero" in scenarios and (tier == "control" or (tier.isdigit() and int(tier) >= 500)):
                    log(f"[{name}] tier={tier} scenario=zero rounds=2 per_round={per_round}")
                    tier_out["zero_hit"] = run_zero(session, root, rounds=2, per_round=per_round)
                st_after = session.state()
                tier_out["final_budget"] = st_after.get("budget")
                tier_out["final_routing"] = st_after.get("routing")
                tier_out["final_features"] = sorted(((st_after.get("dispatch") or {}).get("features") or {}).keys())
                tier_out["alive_plugins_final"] = sorted({w["feature"] for w in st_after.get("workers", []) if w.get("alive")})
            except Exception as e:
                tier_out["error"] = str(e)
                log(f"[{name}] tier={tier} failed: {e}")
        finally:
            session.close()
        result["tiers"][tier] = tier_out
    return result


def evaluate_acceptance(results):
    """固定命中 2：500/1000 启用暖态 p95 增量 <= max(对照 p95*10%, 2ms)，且无关插件零调用/零唤醒。"""
    verdict = {}
    for variant in ("routed", "budgeted", "budgeted_low"):
        v = results.get(variant)
        if not v:
            continue
        for tier in [t for t in ("500", "1000") if t in v.get("tiers", {})] or ["500"]:
            ctrl = v["tiers"].get("control", {}).get("scenarios", {}).get("single")
            big = v["tiers"].get(tier, {}).get("scenarios", {}).get("single")
            if not ctrl or not big:
                continue
            cp95 = ctrl["round_p95_median_ms"]
            bp95 = big["round_p95_median_ms"]
            delta = round(bp95 - cp95, 3)
            limit = max(cp95 * 0.10, 2.0)
            zero = True
            for r in big["rounds_detail"]:
                touched = [f for f in r["dispatch_delta"]["features_touched"] if f not in ("probe_000", "probe_001")]
                if touched:
                    zero = False
                if r["missing"] or r["duplicates"]:
                    zero = False
            key = variant if tier == "500" else f"{variant}_{tier}"
            verdict[key] = {
                "tier": tier,
                "control_p95_ms": cp95, f"enabled{tier}_p95_ms": bp95, "delta_ms": delta,
                "limit_ms": round(limit, 3), "p95_within_limit": delta <= limit,
                "unrelated_zero_and_stable": zero,
            }
    return verdict


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--baseline", action="store_true", help="同时跑 2.0.1 基线二进制的小样本对照")
    ap.add_argument("--only-baseline", action="store_true", help="只跑 2.0.1 基线二进制")
    ap.add_argument("--out", default=str(OUT), help="结果 JSON 路径")
    ap.add_argument("--audit-only", action="store_true", help="只做零唤醒审计")
    ap.add_argument("--quick", action="store_true", help="缩减轮数用于冒烟")
    ap.add_argument("--variants", default="routed,budgeted")
    ap.add_argument("--tiers", default="control,100,300,500")
    ap.add_argument("--scenarios", default="single,eight,zero")
    ap.add_argument("--probes", type=int, default=500, help="探针安装规模（默认 500；v3 可跑 1000）")
    args = ap.parse_args()
    global TOTAL_PROBES
    TOTAL_PROBES = max(2, args.probes)
    for needed in [BIN / "acumen2", BIN / "acumen-mock-satori", PROBE_BIN]:
        if not needed.exists():
            raise SystemExit(f"missing binary: {needed}")
    WORK.mkdir(parents=True, exist_ok=True)
    (WORK / "logs").mkdir(parents=True, exist_ok=True)
    t_all = time.time()
    try:
        pkg_dir = build_packages()
        root_scale = WORK / "root_scale"
        install_root(root_scale, pkg_dir, list(range(TOTAL_PROBES)))
        if args.audit_only:
            audit = audit_zero_wake(root_scale, TOTAL_PROBES)
            print(json.dumps(audit, ensure_ascii=False, indent=2))
            return 0
        global ROUNDS, PER_ROUND
        if args.quick:
            ROUNDS, PER_ROUND = 2, 200
        tiers = [t.strip() for t in args.tiers.split(",") if t.strip()]
        scenarios = [s.strip() for s in args.scenarios.split(",") if s.strip()]
        variants = [] if args.only_baseline else [v.strip() for v in args.variants.split(",") if v.strip()]
        results = {}
        budgeted_env = {}
        routed_env = {"ACUMEN2_MAX_WORKERS": "512", "ACUMEN2_IDLE_TTL_MS": "60000"}
        low_env = {"ACUMEN2_MAX_WORKERS": "8", "ACUMEN2_IDLE_TTL_MS": "60000"}
        for variant in variants:
            env = routed_env if variant == "routed" else low_env if variant == "budgeted_low" else budgeted_env
            results[variant] = measure_variant(variant, BIN, env, tiers, scenarios, rounds=ROUNDS, per_round=PER_ROUND)
        if not args.only_baseline:
            audit = audit_zero_wake(root_scale, TOTAL_PROBES)
            results["audit_500" if TOTAL_PROBES == 500 else f"audit_{TOTAL_PROBES}"] = audit
        if args.baseline or args.only_baseline:
            if not (BASELINE_DIR / "acumen2").exists():
                raise SystemExit(f"baseline binary missing: {BASELINE_DIR}")
            results["baseline_2.0.1"] = measure_variant("baseline", BASELINE_DIR, {}, tiers, ["single"], baseline=True, warmup_count=2)
        results["acceptance"] = evaluate_acceptance(results)
        results["generated_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
        results["elapsed_s"] = round(time.time() - t_all, 1)
        # 移除原始逐条样本另存，避免结果文件过大
        samples = {}
        for variant, v in list(results.items()):
            if not isinstance(v, dict) or "tiers" not in v:
                continue
            for tier, t in v["tiers"].items():
                for scenario, sc in (t.get("scenarios") or {}).items():
                    if isinstance(sc, dict) and "raw_samples" in sc:
                        samples[f"{variant}/{tier}/{scenario}"] = sc.pop("raw_samples")
        out_path = Path(args.out)
        out_path.write_text(json.dumps(results, ensure_ascii=False, indent=2) + "\n")
        out_path.with_name(out_path.stem + "-samples.json").write_text(json.dumps(samples, ensure_ascii=False) + "\n")
        log("\nSUMMARY")
        for variant in variants:
            for tier, t in (results.get(variant, {}).get("tiers") or {}).items():
                sc = (t.get("scenarios") or {}).get("single")
                if sc:
                    log(f"  {variant:12s} tier={tier:10s} enabled={t.get('enabled')} single p50={sc['latency_ms_all_samples'].get('p50')} p95={sc['latency_ms_all_samples'].get('p95')} p99={sc['latency_ms_all_samples'].get('p99')} round_p95_med={sc['round_p95_median_ms']} calls={sc['rounds_detail'][-1]['dispatch_delta']['sync_calls_total']}")
        log(json.dumps(results.get("acceptance"), ensure_ascii=False, indent=2))
        log(f"wrote {out_path} elapsed={results['elapsed_s']}s")
        return 0
    finally:
        cleanup_all()


if __name__ == "__main__":
    sys.exit(main())
