#!/usr/bin/env python3
"""同机对比实测：热替换、零 Rust 编译的资源/帮助修改、回复时延、内存与体积。"""
import hashlib, json, os, shutil, signal, socket, statistics, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = ROOT / "target/debug"
WORK = PREFIX / "tmp" / "ac2-bench"
OUT = {}

def sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def percentile(values, p):
    xs = sorted(values); k = max(0, min(len(xs) - 1, int(round((p / 100.0) * (len(xs) - 1)))))
    return xs[k]

def http_get(url):
    with urllib.request.urlopen(url, timeout=3) as r:
        return r.read().decode()

def http_post(url, body):
    data = json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, headers={"content-type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=5) as r:
        return json.loads(r.read().decode())

def outbox(port, channel):
    import urllib.request as u
    with u.urlopen("http://127.0.0.1:%d/mock/outbox?channel_id=%s" % (port, channel), timeout=3) as r:
        return [m.get("content", "") for m in json.loads(r.read().decode())["outbox"]]

def wait_until(fn, timeout=20, interval=0.02):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception: pass
        time.sleep(interval)
    return None

def timed_cargo(args, env=None, timeout=900):
    e = os.environ.copy()
    if env: e.update(env)
    t0 = time.monotonic()
    p = subprocess.run(["cargo", *args], cwd=ROOT, env=e, capture_output=True, text=True, timeout=timeout)
    dt = time.monotonic() - t0
    if p.returncode != 0:
        raise SystemExit(f"cargo {' '.join(args)} failed: {p.stderr[-1000:]}")
    return dt

def bench_static():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    # warm/no-op build timings
    OUT["build_host_noop_s"] = timed_cargo(["build", "-p", "acumen-host"])
    OUT["check_host_s"] = timed_cargo(["check", "-p", "acumen-host"])
    OUT["test_proto_sdk_s"] = timed_cargo(["test", "-p", "acumen-proto", "-p", "acumen-sdk"])
    OUT["build_release_warm_s"] = timed_cargo(["build", "--release", "-p", "acumen-host", "-p", "acumen-echo", "-p", "acumen-repeater", "-p", "acumen-ai-news"])
    host_before = sha(BIN / "acumen2")
    echo_src = ROOT / "crates/plugins/echo/src/main.rs"
    original = echo_src.read_text()
    times = []
    try:
        for i in range(5):
            echo_src.write_text(original + f"\n// bench-{i}\n")
            times.append(timed_cargo(["build", "-p", "acumen-echo"]))
    finally:
        echo_src.write_text(original)
    timed_cargo(["build", "-p", "acumen-echo"])
    OUT["edit_echo_build_s"] = times
    OUT["edit_echo_build_median_s"] = statistics.median(times)
    OUT["host_binary_unchanged_by_plugin_build"] = (sha(BIN / "acumen2") == host_before)
    OUT["sizes_bytes"] = {
        "debug_host": (BIN / "acumen2").stat().st_size,
        "release_host": (ROOT / "target/release/acumen2").stat().st_size,
        "release_echo": (ROOT / "target/release/acumen-echo").stat().st_size,
    }

def pss_kb(pid):
    try:
        for line in open(f"/proc/{pid}/smaps_rollup"):
            if line.startswith("Pss:"):
                return int(line.split()[1])
    except Exception:
        pass
    return 0

def bench_dev():
    d = WORK / "dev"; d.mkdir(parents=True, exist_ok=True)
    echo_src = ROOT / "crates/plugins/echo/src/main.rs"
    manifest = ROOT / "crates/plugins/echo/manifest.json"
    css = ROOT / "res/console-v2/app.css"
    original_src = echo_src.read_text(); original_manifest = manifest.read_text(); original_css = css.read_text()
    port = free_port()
    log_path = d / "dev.log"
    logf = open(log_path, "w")
    dev = subprocess.Popen([str(BIN / "acumen2"), "dev", "echo", "--port", str(port), "--root", str(d / "root")], cwd=ROOT, stdout=logf, stderr=subprocess.STDOUT)
    try:
        wait_until(lambda: "connected to mock" in log_path.read_text(), 40, 0.1)
        log = log_path.read_text()
        host_pid = int(log.split("host pid ")[1].split()[0])
        host_bin_hash = sha(BIN / "acumen2")
        con_line = next(l for l in log.splitlines() if l.startswith("[dev] console "))
        con_url = con_line.split("console ", 1)[1].strip()
        token = con_url.split("t=")[1]
        base = con_url.split("/?")[0]
        http_post(f"http://127.0.0.1:{port}/mock/event", {"group_id": "g1", "channel_id": "g1", "user_id": "u1", "text": "!echo warm"})
        wait_until(lambda: "warm" in outbox(port, "g1"), 6)
        host_sha0 = open(d / "root/packages/echo/2.0.0-dev.1/bin/acumen-echo", "rb").read() if (d / "root/packages/echo/2.0.0-dev.1/bin/acumen-echo").exists() else b""
        live_times = []; save_reply = []; build_count = 0
        for n in range(1, 11):
            before_builds = log_path.read_text().count("[dev] build OK")
            t0 = time.monotonic()
            echo_src.write_text(original_src + f"\n// bench-live-{n}\n")
            wait_until(lambda: log_path.read_text().count("LIVE in") >= n, 10, 0.01)
            live = time.monotonic() - t0
            live_times.append(live)
            marker = f"bench-reply-{n}"
            http_post(f"http://127.0.0.1:{port}/mock/event", {"group_id": "g1", "channel_id": "g1", "user_id": "u1", "text": "!echo " + marker})
            wait_until(lambda: marker in outbox(port, "g1"), 5, 0.005)
            save_reply.append(time.monotonic() - t0)
        OUT["dev_edit_live_s"] = live_times
        OUT["dev_edit_live_median_s"] = statistics.median(live_times)
        OUT["dev_save_to_reply_s"] = save_reply
        OUT["dev_save_to_reply_median_s"] = statistics.median(save_reply)
        OUT["dev_save_to_reply_p95_s"] = percentile(save_reply, 95)
        OUT["dev_save_to_reply_p99_s"] = percentile(save_reply, 99)
        # steady-state echo round-trip latency, 60 samples
        lat = []
        for i in range(60):
            marker = f"lat-{i}-{time.time_ns()}"
            t0 = time.monotonic()
            http_post(f"http://127.0.0.1:{port}/mock/event", {"group_id": "g1", "channel_id": "g1", "user_id": "u1", "text": "!echo " + marker})
            wait_until(lambda: marker in outbox(port, "g1"), 3, 0.002)
            lat.append(time.monotonic() - t0)
        OUT["reply_latency_ms"] = {
            "n": len(lat), "p50": statistics.median(lat) * 1000,
            "p95": percentile(lat, 95) * 1000, "p99": percentile(lat, 99) * 1000,
        }
        # UI asset edit: zero rust compile, visible live
        build_lines_before_assets = log_path.read_text().count("[dev] build OK")
        asset_times = []
        for n in range(1, 11):
            marker = f"bench-asset-{n}"
            t0 = time.monotonic()
            css.write_text(original_css + f"\n/* {marker} */\n")
            wait_until(lambda: marker in http_get(base + "/app.css"), 3, 0.005)
            asset_times.append(time.monotonic() - t0)
        OUT["ui_asset_edit_visible_s"] = asset_times
        OUT["ui_asset_edit_visible_median_s"] = statistics.median(asset_times)
        OUT["ui_asset_edit_rust_compiles"] = log_path.read_text().count("[dev] build OK") - build_lines_before_assets
        css.write_text(original_css)
        # manifest/help edit: zero rust compile, visible in console help API
        build_lines_before_help = log_path.read_text().count("[dev] build OK")
        m = json.loads(original_manifest)
        marker = "bench-help-" + str(int(time.time()))
        m["help_text"] = marker
        t0 = time.monotonic()
        manifest.write_text(json.dumps(m, ensure_ascii=False, indent=2))
        wait_until(lambda: marker in http_get(base + "/api/help?t=" + token), 6, 0.01)
        OUT["help_manifest_edit_visible_s"] = time.monotonic() - t0
        OUT["help_manifest_edit_rust_compiles"] = log_path.read_text().count("[dev] build OK") - build_lines_before_help
        OUT["help_manifest_edit_no_compile_logged"] = "manifest/help/config changed only" in log_path.read_text()
        manifest.write_text(original_manifest)
        time.sleep(1.5)
        st = json.loads(http_get(base + "/api/state?t=" + token))
        mock_state = json.loads(http_get(f"http://127.0.0.1:{port}/mock/state"))
        OUT["dev_invariants"] = {
            "host_pid": host_pid,
            "host_pid_unchanged": st["host"]["pid"] == host_pid,
            "mock_clients": mock_state.get("clients"),
            "mock_identified": mock_state.get("identified"),
            "satori_connections_online": sum(1 for c in st["satori"]["connections"] if c.get("online") and c.get("events_live")),
            "host_binary_sha256_unchanged": sha(BIN / "acumen2") == host_bin_hash,
        }
        # memory: process tree host + mock + echo worker
        mock_pids = []
        for pid in os.listdir("/proc"):
            if not pid.isdigit(): continue
            try:
                cmd = open(f"/proc/{pid}/cmdline", "rb").read().decode(errors="ignore")
            except Exception: continue
            if "acumen-mock-satori" in cmd and f"127.0.0.1:{port}" in cmd:
                mock_pids.append(int(pid))
        worker_pids = [w["pid"] for w in st.get("workers", []) if w.get("alive")]
        workers_pss = {w["feature"]: pss_kb(w["pid"]) for w in st.get("workers", []) if w.get("alive")}
        OUT["memory_pss_kb"] = {
            "host": pss_kb(host_pid),
            "mock": sum(pss_kb(p) for p in mock_pids),
            "plugin_workers": workers_pss,
        }
        OUT["memory_pss_total_kb"] = pss_kb(host_pid) + sum(pss_kb(p) for p in mock_pids) + sum(workers_pss.values())
        OUT["process_counts"] = {"host": 1, "mock": len(mock_pids), "workers": len(workers_pss)}
    finally:
        try:
            dev.send_signal(signal.SIGINT); dev.wait(timeout=12)
        except Exception:
            try: dev.kill(); dev.wait(timeout=3)
            except Exception: pass
        echo_src.write_text(original_src); manifest.write_text(original_manifest); css.write_text(original_css)
        logf.close()

def main():
    try:
        bench_static()
        bench_dev()
    finally:
        pass
    out = ROOT / "docs/v2/perf-results.json"
    out.write_text(json.dumps(OUT, ensure_ascii=False, indent=2))
    print(json.dumps(OUT, ensure_ascii=False, indent=2))
    return 0

if __name__ == "__main__":
    sys.exit(main())
