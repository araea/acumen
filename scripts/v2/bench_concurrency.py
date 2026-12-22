#!/usr/bin/env python3
"""并发实测：单群顺序 50 条与 8 群并发 200 条 !echo 的端到端时延与宿主稳定性。"""
import json, os, shutil, signal, socket, statistics, subprocess, sys, threading, time, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = ROOT / "target/debug"
WORK = PREFIX / "tmp" / "ac2-concurrency"
OUT = ROOT / "docs/v2/concurrency-results.json"
PROCS = []
SEQ_GROUPS = ["g1"]
CONC_GROUPS = ["g1", "g2", "g3", "g4", "g5", "g6", "g7", "g8"]
SEQ_COUNT = 50
CONC_PER_GROUP = 25
CONC_WORKERS = 32


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def percentile(values, p):
    xs = sorted(values)
    k = max(0, min(len(xs) - 1, int(round((p / 100.0) * (len(xs) - 1)))))
    return xs[k]


def summary_ms(values):
    if not values:
        return {"n": 0}
    return {
        "n": len(values),
        "p50": round(percentile(values, 50) * 1000, 3),
        "p95": round(percentile(values, 95) * 1000, 3),
        "p99": round(percentile(values, 99) * 1000, 3),
        "min": round(min(values) * 1000, 3),
        "max": round(max(values) * 1000, 3),
        "mean": round(statistics.fmean(values) * 1000, 3),
    }


def http_json(url, body=None, timeout=10):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body).encode()
        headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, json.loads(r.read().decode())


def mock_event(port, group, text, user="u1"):
    http_json(f"http://127.0.0.1:{port}/mock/event", {
        "group_id": group, "channel_id": group, "user_id": user, "text": text,
    })


def outbox(port, channel, timeout=5):
    _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id={channel}", timeout=timeout)
    return [m.get("content", "") for m in data["outbox"]]


def wait_until(fn, timeout=10.0, interval=0.05):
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


def run(args, timeout=60):
    p = subprocess.run(args, cwd=ROOT, capture_output=True, text=True, timeout=timeout)
    if p.returncode != 0:
        raise RuntimeError(f"cmd failed ({p.returncode}): {' '.join(map(str, args))}\n{p.stderr[-1200:]}")
    return p


def start(args, env=None, log=None):
    merged = os.environ.copy()
    if env:
        merged.update(env)
    out = open(log, "wb") if log else subprocess.DEVNULL
    p = subprocess.Popen(args, cwd=ROOT, env=merged, stdout=out, stderr=subprocess.STDOUT)
    PROCS.append((p, out))
    return p


def stop(p, sig=signal.SIGINT):
    if p.poll() is None:
        try:
            p.send_signal(sig)
        except Exception:
            pass
        try:
            p.wait(timeout=5)
        except Exception:
            try:
                p.kill(); p.wait(timeout=3)
            except Exception:
                pass


def cleanup():
    for p, out in PROCS:
        if p.poll() is None:
            try:
                p.terminate(); p.wait(timeout=3)
            except Exception:
                try:
                    p.kill()
                except Exception:
                    pass
        if out and out is not subprocess.DEVNULL:
            try:
                out.close()
            except Exception:
                pass


def get_state(api, token):
    return http_json(f"{api}/api/state?t={token}")[1]


def echo_workers(state):
    return [
        {"pid": w["pid"], "worker_id": w.get("worker_id"), "generation": w.get("generation")}
        for w in state.get("workers", [])
        if w.get("feature") == "echo" and w.get("alive")
    ]


def sequential_phase(mock_port, run_id):
    markers = [f"seq-{run_id}-{i:02d}-OK" for i in range(SEQ_COUNT)]
    lat = []
    for marker in markers:
        t0 = time.monotonic()
        mock_event(mock_port, "g1", "!echo " + marker)
        end = time.monotonic() + 10.0
        seen = False
        while time.monotonic() < end:
            if any(marker in c for c in outbox(mock_port, "g1")):
                seen = True
                break
            time.sleep(0.002)
        t1 = time.monotonic()
        if not seen:
            raise RuntimeError(f"sequential echo timeout for {marker}")
        lat.append(t1 - t0)
    return {"groups": SEQ_GROUPS, "events": SEQ_COUNT, "latency_ms": summary_ms(lat)}


def concurrent_phase(mock_port, run_id):
    groups = {g: [f"conc-{run_id}-{g}-{i:02d}-OK" for i in range(CONC_PER_GROUP)] for g in CONC_GROUPS}
    marker_group = {m: g for g, ms in groups.items() for m in ms}
    all_markers = [m for g in CONC_GROUPS for m in groups[g]]
    starts = {}
    detected = {}
    lock = threading.Lock()
    stop_poll = threading.Event()
    errors = []

    def poller(group):
        pending = set(groups[group])
        while pending and not stop_poll.is_set():
            try:
                contents = outbox(mock_port, group, timeout=3)
                now = time.monotonic()
                hit = [m for m in pending if any(m in c for c in contents)]
                if hit:
                    with lock:
                        for m in hit:
                            detected.setdefault(m, now)
                            pending.discard(m)
            except Exception:
                pass
            time.sleep(0.003)

    poll_threads = [threading.Thread(target=poller, args=(g,), daemon=True) for g in CONC_GROUPS]
    for t in poll_threads:
        t.start()

    def post(group, marker):
        with lock:
            starts[marker] = time.monotonic()
        try:
            mock_event(mock_port, group, "!echo " + marker)
        except Exception as e:
            with lock:
                errors.append({"marker": marker, "error": str(e)})

    def all_done():
        with lock:
            return len(detected) >= len(all_markers)

    def wait_all(deadline):
        while time.monotonic() < deadline and not all_done():
            time.sleep(0.003)

    phase_start = time.monotonic()
    with ThreadPoolExecutor(max_workers=CONC_WORKERS) as ex:
        futures = []
        for g in CONC_GROUPS:
            for marker in groups[g]:
                futures.append(ex.submit(post, g, marker))
        for f in futures:
            f.result()
    post_done = time.monotonic()
    wait_all(post_done + 2.0)
    with lock:
        first_pass_missing = [m for m in all_markers if m not in detected]
    retried = []
    attempts = 0
    while not all_done() and attempts < 5:
        attempts += 1
        with lock:
            missing_now = [m for m in all_markers if m not in detected]
        for marker in missing_now:
            with lock:
                if marker in detected:
                    continue
            retried.append(marker)
            try:
                mock_event(mock_port, marker_group[marker], "!echo " + marker)
            except Exception as e:
                with lock:
                    errors.append({"marker": marker, "error": str(e)})
            time.sleep(0.03)
        wait_all(time.monotonic() + 5.0)
    phase_end = time.monotonic()
    stop_poll.set()
    for t in poll_threads:
        t.join(timeout=5)

    with lock:
        lat = [detected[m] - starts[m] for m in all_markers if m in detected and m in starts]
        missing = [m for m in all_markers if m not in detected]
    if errors or missing:
        raise RuntimeError(f"concurrent phase incomplete: errors={errors[:3]} missing={missing[:5]} total_missing={len(missing)}")
    retried_set = set(retried)
    clean_lat = [detected[m] - starts[m] for m in all_markers if m not in retried_set]
    elapsed = phase_end - phase_start
    send_window = post_done - phase_start
    return {
        "groups": CONC_GROUPS,
        "events_per_group": CONC_PER_GROUP,
        "total_events": len(all_markers),
        "max_workers": CONC_WORKERS,
        "latency_ms": summary_ms(lat),
        "latency_ms_excluding_retried": summary_ms(clean_lat),
        "first_pass_missing": len(first_pass_missing),
        "retried_events": len(retried_set),
        "retry_posts": len(retried),
        "retried_markers": sorted(retried_set),
        "total_elapsed_s": round(elapsed, 4),
        "post_window_s": round(send_window, 4),
        "throughput_events_per_s": round(len(all_markers) / elapsed, 2),
    }


def main():
    for b in ("acumen2", "acumen-mock-satori", "acumen-echo"):
        if not (BIN / b).exists():
            raise SystemExit(f"missing debug binary: {BIN / b}")
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    mock_port = free_port()
    console_port = free_port()
    pkg = WORK / "echo.apkg"
    root = WORK / "root"
    try:
        run([str(BIN / "acumen2"), "pack",
             "--manifest", str(ROOT / "crates/plugins/echo/manifest.json"),
             "--binary", str(BIN / "acumen-echo"),
             "--out", str(pkg)])
        run([str(BIN / "acumen2"), "install", str(pkg), "--root", str(root)])
        cfg = (
            'command_prefix = ["!"]\n\n'
            '[[bots]]\nid = "mock"\nenabled = true\nprotocol = "satori"\n'
            f'url = "http://127.0.0.1:{mock_port}"\ntoken = "devtoken"\n\n'
            f'[console]\nenabled = true\nport = {console_port}\n'
        )
        (root / "config.toml").write_text(cfg)
        mock = start([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}",
                      "--token", "devtoken", "--self-id", "bot-1"], log=WORK / "mock.log")
        host = start([str(BIN / "acumen2"), "serve", "--root", str(root)],
                     env={"ACUMEN2_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_IDLE_TTL_MS": "60000"},
                     log=WORK / "host.log")
        if not wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 15):
            raise RuntimeError("console did not become ready")
        token = (root / "state/console-token").read_text().strip()
        api = f"http://127.0.0.1:{console_port}"
        if not wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/mock/state")[1].get("identified") == 1, 15):
            raise RuntimeError("satori did not connect")
        wait_until(lambda: (root / "state/console-url.txt").exists(), 10)
        # warm up echo worker and verify all target groups route commands
        warm_marker = f"warm-{time.time_ns()}-OK"
        mock_event(mock_port, "g1", "!echo " + warm_marker)
        if not wait_until(lambda: any(warm_marker in c for c in outbox(mock_port, "g1")), 10):
            raise RuntimeError("warmup echo timeout")
        wait_until(lambda: len(echo_workers(get_state(api, token))) == 1, 5)
        st_before = get_state(api, token)
        workers_before = echo_workers(st_before)
        if len(workers_before) != 1:
            raise RuntimeError(f"expected single echo worker before bench, got {workers_before}")
        host_pid_before = st_before["host"]["pid"]
        conn_before = st_before["satori"]["connections"]
        total_connects_before = st_before["satori"]["total_connects"]
        mock_before = http_json(f"http://127.0.0.1:{mock_port}/mock/state")[1]

        run_id = str(time.time_ns())
        seq = sequential_phase(mock_port, run_id)
        conc = concurrent_phase(mock_port, run_id)

        time.sleep(0.05)
        st_after = get_state(api, token)
        workers_after = echo_workers(st_after)
        mock_after = http_json(f"http://127.0.0.1:{mock_port}/mock/state")[1]
        conn_after = st_after["satori"]["connections"]
        satori_online = bool(conn_after) and all(c.get("online") and c.get("events_live") for c in conn_after)
        invariants = {
            "host_pid_before": host_pid_before,
            "host_pid_after": st_after["host"]["pid"],
            "host_pid_unchanged": st_after["host"]["pid"] == host_pid_before and host.poll() is None,
            "echo_workers_before": workers_before,
            "echo_workers_after": workers_after,
            "echo_worker_pid_unchanged": len(workers_before) == 1 and len(workers_after) == 1 and workers_before[0]["pid"] == workers_after[0]["pid"],
            "echo_worker_single_process": len(workers_after) == 1,
            "satori_connections_before": len(conn_before),
            "satori_connections_after": len(conn_after),
            "satori_online": satori_online,
            "satori_total_connects_before": total_connects_before,
            "satori_total_connects_after": st_after["satori"]["total_connects"],
            "satori_connection_stable": satori_online and st_after["satori"]["total_connects"] == total_connects_before,
            "mock_identified": mock_after.get("identified"),
            "mock_events_delta": mock_after.get("events", 0) - mock_before.get("events", 0),
            "mock_events_expected": SEQ_COUNT + len(CONC_GROUPS) * CONC_PER_GROUP + conc["retry_posts"],
        }
        invariants["all_invariants_hold"] = (
            invariants["host_pid_unchanged"]
            and invariants["echo_worker_pid_unchanged"]
            and invariants["echo_worker_single_process"]
            and invariants["satori_connection_stable"]
            and invariants["mock_identified"] == 1
            and invariants["mock_events_delta"] == invariants["mock_events_expected"]
        )
        result = {
            "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "phase1_sequential": seq,
            "phase2_concurrent": conc,
            "invariants": invariants,
        }
        OUT.parent.mkdir(parents=True, exist_ok=True)
        OUT.write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n")
        print(json.dumps(result, ensure_ascii=False, indent=2))
        print(
            "SUMMARY "
            f"seq p50={seq['latency_ms']['p50']}ms p95={seq['latency_ms']['p95']}ms p99={seq['latency_ms']['p99']}ms | "
            f"conc p50={conc['latency_ms']['p50']}ms p95={conc['latency_ms']['p95']}ms p99={conc['latency_ms']['p99']}ms "
            f"throughput={conc['throughput_events_per_s']}/s | invariants={invariants['all_invariants_hold']}"
        )
        stop(host)
        stop(mock)
        return 0 if invariants["all_invariants_hold"] else 1
    finally:
        cleanup()
        shutil.rmtree(WORK, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
