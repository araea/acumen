#!/usr/bin/env python3
"""v3 同群不阻塞 + 可恢复任务模型自动回归与实测。

场景：release/debug 宿主 + echo + oai + mock-satori + 本地 OpenAI 兼容模型服务。
测量空闲 !echo 与慢模型（3 秒）在途期间同群/跨群 !echo 的中位、p95、p99 与最慢样本；
验证 AI 最终正确回复、停止取消、打断+追加、强杀重启恢复、禁用换代丢弃过期结果。
"""
import json, os, shutil, signal, socket, subprocess, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-jobs"
RESULTS = []
PROCS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))



def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def staged_manifest(src, dest):
    m = json.loads(Path(src).read_text(encoding="utf-8"))
    m["platform"] = host_platform()
    if m["platform"]["os"] == "windows" and not m.get("entry", "").endswith(".exe"):
        m["entry"] = m.get("entry", "") + ".exe"
    Path(dest).write_text(json.dumps(m, ensure_ascii=False, indent=2), encoding="utf-8")
    return Path(dest)

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=10):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode()
        try: return r.status, json.loads(text)
        except Exception: return r.status, text


def wait_until(fn, timeout=10.0, interval=0.02):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


class ModelState:
    def __init__(self):
        self.delay_ms = 0
        self.requests = []
        self.lock = threading.Lock()


MODEL = ModelState()


class ModelHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def _send(self, status, obj):
        data = json.dumps(obj, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path.rstrip("/") == "/v1/models":
            self._send(200, {"data": [{"id": "slow-model"}, {"id": "deepseek-flash"}]})
        else:
            self._send(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length else b"{}"
        if self.path == "/control":
            body = json.loads(raw or b"{}")
            with MODEL.lock:
                if "delay_ms" in body: MODEL.delay_ms = int(body["delay_ms"])
            self._send(200, {"ok": True, "delay_ms": MODEL.delay_ms})
            return
        if self.path.rstrip("/") == "/v1/chat/completions":
            body = json.loads(raw)
            msgs = body.get("messages") or []
            users = [m.get("content", "") for m in msgs if m.get("role") == "user"]
            with MODEL.lock:
                delay = MODEL.delay_ms
                MODEL.requests.append({"t": time.time(), "model": body.get("model"), "users": users, "delay_ms": delay})
            if delay > 0:
                time.sleep(delay / 1000.0)
            reply = "REPLY:" + " | ".join(users[-2:])
            try:
                self._send(200, {"choices": [{"message": {"role": "assistant", "content": reply}}], "usage": {"total_tokens": 1}})
            except Exception:
                pass
            return
        self._send(404, {"error": "not found"})


def start_model():
    port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", port), ModelHandler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    PROCS.append(("model", server, None))
    return port


def set_delay(port, ms):
    http_json(f"http://127.0.0.1:{port}/control", {"delay_ms": ms})


def request_log(port):
    with MODEL.lock:
        return list(MODEL.requests)


class Host:
    def __init__(self, root, mock_port, console_port, model_port, env=None):
        self.root = Path(root)
        self.mock_port = mock_port
        self.console_port = console_port
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        log = log_dir / (self.root.name + "-host.log"); log.write_bytes(b"")
        self.host_log_path = log
        merged = os.environ.copy()
        merged.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1",
            "ACUMEN_IDLE_TTL_MS": "120000",
            "ACUMEN_JOB_CONCURRENCY": "16",
            "ACUMEN_JOB_PER_FEATURE": "8",
        })
        if env: merged.update(env)
        self.log_file = open(log, "wb")
        self.proc = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=merged, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 20), "satori not live"

    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]

    def jobs(self, status=None):
        url = f"http://127.0.0.1:{self.console_port}/api/jobs?t={self.token}"
        if status: url += "&status=" + status
        return http_json(url)[1]

    def send(self, group, text, user="u1", message_id=None, manual_self=False, channel_id=None):
        body = {"group_id": group, "channel_id": channel_id or group, "user_id": user, "text": text}
        if message_id:
            body["message_id"] = message_id
        if manual_self:
            body["manual_self"] = True
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/event", body)

    def reactions(self):
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/state")[1].get("reactions", [])

    def outbox(self, channel):
        _, data = http_json(f"http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={channel}")
        return [m.get("content", "") for m in data.get("outbox", [])]

    def wait_outbox(self, channel, pred, timeout=10.0):
        return wait_until(lambda: next((m for m in self.outbox(channel) if pred(m)), None), timeout, 0.015)

    def kill(self, sig=signal.SIGKILL):
        if self.proc.poll() is None:
            self.proc.send_signal(sig)
            try: self.proc.wait(timeout=5)
            except Exception: self.proc.kill(); self.proc.wait()

    def close(self):
        self.kill(signal.SIGTERM)
        try: self.log_file.close()
        except Exception: pass


def echo_roundtrip(host, group, marker, timeout=5.0):
    before = len(host.outbox(group))
    t0 = time.perf_counter()
    host.send(group, f"!echo {marker}")
    while time.perf_counter() - t0 < timeout:
        box = host.outbox(group)
        if len(box) > before and any(marker in m for m in box[before:]):
            return (time.perf_counter() - t0) * 1000.0
        time.sleep(0.001)
    raise AssertionError(f"echo {marker} timeout")


def reaction_events(host, channel, message):
    return [r for r in host.reactions() if r.get("channel_id") == channel and r.get("message_id") == message]


def wait_reaction(host, channel, message, action, timeout=5.0):
    return wait_until(lambda: next((r for r in reaction_events(host, channel, message) if r.get("action") == action), None), timeout, 0.01)


def pct(values, p):
    if not values: return 0.0
    s = sorted(values)
    idx = min(len(s) - 1, max(0, round((p / 100.0) * (len(s) - 1))))
    return s[idx]


def stats(values):
    return {
        "n": len(values),
        "median_ms": round(pct(values, 50), 3),
        "p95_ms": round(pct(values, 95), 3),
        "p99_ms": round(pct(values, 99), 3),
        "max_ms": round(max(values), 3) if values else 0,
        "min_ms": round(min(values), 3) if values else 0,
    }


def make_config(root, mock_port, console_port, model_port):
    (root / "config.toml").write_text(f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = true
port = {console_port}
dev_assets = "{ROOT / 'res/console'}"

[plugins.oai]
enabled = true
agent_default_model = "local/slow-model"
agent_default_thinking = "off"
admins = []

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-local-test"
''')


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-echo", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    model_port = start_model()
    d = WORK / "run"; d.mkdir()
    root = d / "root"
    mock_port, console_port = free_port(), free_port()
    (WORK / "logs").mkdir(parents=True, exist_ok=True)
    mock_log = WORK / "logs/mock.log"
    mock_out = open(mock_log, "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    for pkg in [
        ("echo", ROOT / "crates/plugins/echo/manifest.json", "acumen-echo"),
        ("oai", ROOT / "crates/plugins/oai/manifest.json", "acumen-oai"),
    ]:
        apkg = d / f"{pkg[0]}.apkg"
        mp = staged_manifest(pkg[1], d / f"{pkg[0]}.json")
        exe = pkg[2] + (".exe" if host_platform()["os"] == "windows" else "")
        subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(mp), "--binary", str(BIN / exe), "--out", str(apkg)], cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen"), "install", str(apkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    # 先创建空配置再安装后写配置（安装会种子配置）
    make_config(root, mock_port, console_port, model_port)
    host = Host(root, mock_port, console_port, model_port)
    report = {"binary_dir": str(BIN), "started_at": time.time()}
    try:
        # 预热：房间与工作进程启动；触发消息先贴「正在处理」表情，回复送达后揭掉
        set_delay(model_port, 0)
        host.send("g1", "管家大人 预热", message_id="m-warm-1")
        warm_create = wait_reaction(host, "g1", "m-warm-1", "create", 10)
        assert host.wait_outbox("g1", lambda m: "预热" in m, 10), "warmup reply missing"
        ok("jobs.warmup_reply", True)
        warm_clear = wait_reaction(host, "g1", "m-warm-1", "delete", 5)
        ok("jobs.reaction_warmup_create_clear", bool(warm_create) and warm_create.get("emoji_id") == "124" and bool(warm_clear), (warm_create, warm_clear))

        # F2. 号主在客户端手发的消息不贴表情（旧实现端对不回原消息号），回复照常
        set_delay(model_port, 0)
        host.send("g1", "管家大人 手发 MANUAL1", user="qq-client:bot-1", message_id="m-manual-1", manual_self=True)
        manual_reply = host.wait_outbox("g1", lambda m: "MANUAL1" in m and "REPLY:" in m, 10)
        time.sleep(0.4)
        ok("jobs.manual_self_reply", bool(manual_reply), manual_reply)
        ok("jobs.manual_self_no_reaction", not reaction_events(host, "g1", "m-manual-1"), reaction_events(host, "g1", "m-manual-1"))

        # A. 空闲基线
        idle = [echo_roundtrip(host, "g1", f"IDLE-{i}") for i in range(20)]
        report["idle_echo"] = stats(idle)
        ok("jobs.echo_idle_median", pct(idle, 50) < 30.0, f"median={pct(idle, 50):.2f}ms")

        # B. 慢模型 3 秒在途，同群/跨群 !echo 延迟
        set_delay(model_port, 3000)
        t_start = time.time()
        host.send("g1", "管家大人 慢请求 SLOW1", message_id="m-slow-1")
        running = wait_until(lambda: any(j.get("kind") == "chat" and j.get("status") == "running" for j in host.jobs().get("jobs", [])), 5, 0.01)
        ok("jobs.slow_job_running", bool(running))
        slow_create = wait_reaction(host, "g1", "m-slow-1", "create", 3)
        ok("jobs.reaction_shown_while_running", bool(slow_create) and not any(r.get("action") == "delete" for r in reaction_events(host, "g1", "m-slow-1")), (slow_create, reaction_events(host, "g1", "m-slow-1")))
        same_group, other_group = [], []
        for i in range(16):
            same_group.append(echo_roundtrip(host, "g1", f"SLOW-SAME-{i}"))
            other_group.append(echo_roundtrip(host, "g2", f"SLOW-OTHER-{i}"))
        answer = host.wait_outbox("g1", lambda m: "慢请求 SLOW1" in m, 8)
        slow_elapsed = time.time() - t_start
        ok("jobs.slow_answer_correct", bool(answer) and "REPLY:" in answer, answer)
        slow_clear = wait_reaction(host, "g1", "m-slow-1", "delete", 3)
        ok("jobs.reaction_cleared_after_reply", bool(slow_clear), reaction_events(host, "g1", "m-slow-1"))
        report["slow_same_group_echo"] = stats(same_group)
        report["slow_other_group_echo"] = stats(other_group)
        report["slow_answer_elapsed_ms"] = round(slow_elapsed * 1000, 1)
        ok("jobs.slow_same_group_echo_median_lt_30ms", pct(same_group, 50) < 30.0, f"median={pct(same_group, 50):.2f}ms p95={pct(same_group, 95):.2f}ms")
        ok("jobs.slow_other_group_echo_median_lt_30ms", pct(other_group, 50) < 30.0, f"median={pct(other_group, 50):.2f}ms")

        # C. 停止取消
        set_delay(model_port, 3000)
        host.send("g1", "管家大人 长回答 CANCEL1", message_id="m-cancel-1")
        ok("jobs.cancel_job_running", bool(wait_until(lambda: any(j.get("status") == "running" and "CANCEL1" in json.dumps(j.get("payload", {}), ensure_ascii=False) for j in host.jobs().get("jobs", [])), 5, 0.01)))
        ok("jobs.cancel_reaction_shown", bool(wait_reaction(host, "g1", "m-cancel-1", "create", 3)))
        host.send("g1", "管家大人!")
        stop_reply = host.wait_outbox("g1", lambda m: "已停止" in m, 5)
        ok("jobs.cancel_stop_reply", bool(stop_reply), stop_reply)
        cancel_clear = wait_reaction(host, "g1", "m-cancel-1", "delete", 4)
        ok("jobs.cancel_reaction_cleared", bool(cancel_clear), reaction_events(host, "g1", "m-cancel-1"))
        time.sleep(3.4)
        ok("jobs.cancel_no_late_answer", not any("CANCEL1" in m and "REPLY:" in m for m in host.outbox("g1")))
        cancelled_jobs = [j for j in host.jobs().get("jobs", []) if "CANCEL1" in json.dumps(j.get("payload", {}), ensure_ascii=False)]
        ok("jobs.cancel_status_persisted", cancelled_jobs and cancelled_jobs[0].get("status") == "cancelled" and "user_stop" in (cancelled_jobs[0].get("error") or ""), cancelled_jobs[0].get("status") if cancelled_jobs else None)

        # D. 打断 + 追加：新消息取消旧任务，新任务上下文包含两条用户消息
        set_delay(model_port, 2200)
        before_reqs = len(request_log(model_port))
        host.send("g1", "管家大人 追加第一段 APPEND1", message_id="m-append-1")
        ok("jobs.append_first_running", bool(wait_until(lambda: any(j.get("status") == "running" and "APPEND1" in json.dumps(j.get("payload", {}), ensure_ascii=False) for j in host.jobs().get("jobs", [])), 5, 0.01)))
        ok("jobs.append_first_reaction", bool(wait_reaction(host, "g1", "m-append-1", "create", 3)))
        time.sleep(0.25)
        host.send("g1", "管家大人 追加第二段 APPEND2", message_id="m-append-2")
        ok("jobs.append_second_reaction", bool(wait_reaction(host, "g1", "m-append-2", "create", 3)))
        ok("jobs.append_replaced_reaction_cleared", bool(wait_reaction(host, "g1", "m-append-1", "delete", 4)), reaction_events(host, "g1", "m-append-1"))
        final = host.wait_outbox("g1", lambda m: "APPEND2" in m and "REPLY:" in m, 8)
        ok("jobs.append_final_answer", bool(final) and "APPEND1" in final and "APPEND2" in final, final)
        ok("jobs.append_final_reaction_cleared", bool(wait_reaction(host, "g1", "m-append-2", "delete", 3)), reaction_events(host, "g1", "m-append-2"))
        time.sleep(2.4)
        answers = [m for m in host.outbox("g1") if "REPLY:" in m and ("APPEND1" in m or "APPEND2" in m)]
        ok("jobs.append_only_one_answer", len(answers) == 1, answers)
        jobs_append = [j for j in host.jobs().get("jobs", []) if "APPEND" in json.dumps(j.get("payload", {}), ensure_ascii=False)]
        ok("jobs.append_first_replaced", any(j.get("status") == "cancelled" and "replaced" in (j.get("error") or "") for j in jobs_append), [(j.get("status"), j.get("error")) for j in jobs_append])

        # D2. 跨群不打断：同一公开房间在另一个群的消息不会取消本群正在生成的回复
        set_delay(model_port, 900)
        host.send("g1", "管家大人 跨群第一段 CROSS1", message_id="m-cross-1")
        ok("jobs.cross_group_first_running", bool(wait_until(lambda: any(j.get("status") == "running" and "CROSS1" in json.dumps(j.get("payload", {}), ensure_ascii=False) for j in host.jobs().get("jobs", [])), 5, 0.01)))
        ok("jobs.cross_group_first_reaction", bool(wait_reaction(host, "g1", "m-cross-1", "create", 3)))
        host.send("g2", "管家大人 跨群第二段 CROSS2", message_id="m-cross-2")
        first_answer = host.wait_outbox("g1", lambda m: "CROSS1" in m and "REPLY:" in m, 8)
        second_answer = host.wait_outbox("g2", lambda m: "CROSS2" in m and "REPLY:" in m, 8)
        ok("jobs.cross_group_both_answered", bool(first_answer) and bool(second_answer), (first_answer, second_answer))
        ok("jobs.cross_group_both_reactions_cleared", bool(wait_reaction(host, "g1", "m-cross-1", "delete", 3)) and bool(wait_reaction(host, "g2", "m-cross-2", "delete", 3)), (reaction_events(host, "g1", "m-cross-1"), reaction_events(host, "g2", "m-cross-2")))
        cross_jobs = [j for j in host.jobs().get("jobs", []) if "CROSS" in json.dumps(j.get("payload", {}), ensure_ascii=False)]
        ok("jobs.cross_group_not_replaced", cross_jobs and all(j.get("status") == "done" for j in cross_jobs), [(j.get("status"), j.get("error")) for j in cross_jobs])

        # E. 强杀宿主重启：运行中任务恢复且只发送一次
        set_delay(model_port, 900)
        host.send("g1", "管家大人 重启恢复 RECOVER1", message_id="m-recover-1")
        ok("jobs.recover_running_before_kill", bool(wait_until(lambda: any(j.get("status") == "running" and "RECOVER1" in json.dumps(j.get("payload", {}), ensure_ascii=False) for j in host.jobs().get("jobs", [])), 5, 0.01)))
        ok("jobs.recover_reaction_shown", bool(wait_reaction(host, "g1", "m-recover-1", "create", 3)))
        host.kill(signal.SIGKILL)
        restarted = Host(root, mock_port, console_port, model_port)
        host = restarted
        recovered = host.wait_outbox("g1", lambda m: "RECOVER1" in m and "REPLY:" in m, 12)
        ok("jobs.recovered_after_kill", bool(recovered), recovered)
        ok("jobs.recover_reaction_cleared", bool(wait_reaction(host, "g1", "m-recover-1", "delete", 4)), reaction_events(host, "g1", "m-recover-1"))
        time.sleep(0.8)
        recovered_all = [m for m in host.outbox("g1") if "REPLY:" in m and "RECOVER1" in m]
        ok("jobs.recovered_once", len(recovered_all) == 1, recovered_all)
        recovered_jobs = [j for j in host.jobs().get("jobs", []) if "RECOVER1" in json.dumps(j.get("payload", {}), ensure_ascii=False)]
        ok("jobs.recovered_status_done", any(j.get("status") == "done" and j.get("attempts", 0) >= 2 for j in recovered_jobs), [(j.get("status"), j.get("attempts")) for j in recovered_jobs])

        # F. 禁用插件：在途任务过期取消，迟到结果丢弃
        set_delay(model_port, 3000)
        host.send("g1", "管家大人 禁用过期 EXPIRE1", message_id="m-expire-1")
        ok("jobs.expire_job_running", bool(wait_until(lambda: any(j.get("status") == "running" and "EXPIRE1" in json.dumps(j.get("payload", {}), ensure_ascii=False) for j in host.jobs().get("jobs", [])), 5, 0.01)))
        ok("jobs.expire_reaction_shown", bool(wait_reaction(host, "g1", "m-expire-1", "create", 3)))
        subprocess.run([str(BIN / "acumen"), "disable", "oai", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
        expired = wait_until(lambda: next((j for j in host.jobs().get("jobs", []) if "EXPIRE1" in json.dumps(j.get("payload", {}), ensure_ascii=False) and j.get("status") == "cancelled"), None), 5, 0.02)
        ok("jobs.disabled_cancels_inflight", bool(expired), expired.get("error") if expired else None)
        ok("jobs.disabled_reaction_cleared", bool(wait_reaction(host, "g1", "m-expire-1", "delete", 5)), reaction_events(host, "g1", "m-expire-1"))
        time.sleep(3.2)
        ok("jobs.disabled_no_late_answer", not any("EXPIRE1" in m and "REPLY:" in m for m in host.outbox("g1")))
        subprocess.run([str(BIN / "acumen"), "enable", "oai", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)

        # G. 状态指标
        st = host.state()
        dump = st.get("dispatch", {}).get("jobs_done_total", 0)
        ok("jobs.metrics_exposed", dump >= 1 and st.get("jobs", {}).get("total", 0) >= 6, {"done": dump, "jobs": st.get("jobs", {}).get("counts")})
        report["dispatch"] = {k: st.get("dispatch", {}).get(k) for k in ["jobs_submitted_total", "jobs_done_total", "jobs_failed_total", "jobs_cancelled_total", "jobs_expired_total", "jobs_retried_total", "job_ms"]}
        report["jobs_summary"] = st.get("jobs", {}).get("counts")
        report["passed"] = len(RESULTS)
    finally:
        try: host.close()
        except Exception: pass
        for kind, proc, f in PROCS:
            if kind == "model":
                try: proc.shutdown()
                except Exception: pass
            else:
                if proc.poll() is None:
                    try: proc.terminate(); proc.wait(timeout=3)
                    except Exception:
                        try: proc.kill()
                        except Exception: pass
                if f:
                    try: f.close()
                    except Exception: pass
        out = ROOT / "docs/slow-model-results.json"
        out.parent.mkdir(parents=True, exist_ok=True)
        report["results"] = RESULTS
        out.write_text(json.dumps(report, ensure_ascii=False, indent=2))
        print("WROTE", out, flush=True)


if __name__ == "__main__":
    main()
