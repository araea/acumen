#!/usr/bin/env python3
"""v3 跨语言协议一致性：Go / Python 参考插件、机器可读契约、异常输入与故障恢复。"""
import json, os, shutil, signal, socket, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-protocol"
RESULTS = []
PROCS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=10):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode()
        try: return r.status, json.loads(text)
        except Exception: return r.status, text


def wait_until(fn, timeout=10.0, interval=0.01):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def ac2(*args, expect=0, timeout=60):
    p = subprocess.run([str(BIN / "acumen2"), *map(str, args)], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"acumen2 {' '.join(map(str,args))} rc={p.returncode}\n{p.stdout[-600:]}\n{p.stderr[-800:]}")
    return p


def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def pack_install(root, manifest_path, binary_path, out_name, entry=None):
    manifest = json.loads(Path(manifest_path).read_text(encoding="utf-8"))
    manifest["platform"] = host_platform()
    if manifest["platform"]["os"] == "windows" and not manifest.get("entry", "").endswith(".exe"):
        manifest["entry"] = manifest["entry"] + ".exe"
    staged = WORK / "manifests" / (out_name.replace(".apkg", ".json"))
    staged.parent.mkdir(parents=True, exist_ok=True)
    staged.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    out = WORK / "packages" / out_name
    out.parent.mkdir(parents=True, exist_ok=True)
    pack_bin = WORK / "packbin" / out_name.replace(".apkg", "")
    pack_bin.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(binary_path, pack_bin)
    os.chmod(pack_bin, 0o755)
    args = ["pack", "--manifest", staged, "--binary", pack_bin, "--entry", entry or manifest["entry"], "--out", out]
    ac2(*args)
    ac2("install", out, "--root", root)
    return out


def write_manifest(data, name):
    p = WORK / "manifests" / name
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(data, ensure_ascii=False, indent=2))
    return p


def make_pkg_manifest(base_path, pid, version="3.0.0", extra=None):
    m = json.loads(Path(base_path).read_text(encoding="utf-8"))
    m["platform"] = host_platform()
    if m["platform"]["os"] == "windows" and not m.get("entry", "").endswith(".exe"):
        m["entry"] = m.get("entry", "") + ".exe"
    m["id"] = pid
    m["version"] = version
    m["display_name"] = pid
    m["summary"] = "协议一致性测试探针 " + pid
    m["tagline"] = "协议测试"
    m["keywords"] = [pid]
    m["commands"] = [{"name": pid, "aliases": [], "args": "<参数>", "note": "测试", "scope": "any", "prefix": True}]
    m["features"] = [pid]
    m["provides"] = []
    m["uses"] = []
    m["permissions"] = ["send_message", "log"]
    m["entry"] = "bin/acumen-" + pid
    m["config"] = [{"key": "enabled", "label": "启用", "kind": "bool", "default": True, "description": "启用"}]
    m["subscriptions"] = [{"hook": "pipeline", "topics": ["message.created"], "priority": 50, "filter": {"command_only": True}}]
    if extra: m.update(extra)
    return m


class Host:
    def __init__(self, root, mock_port, console_port, env=None):
        self.root = Path(root); self.mock_port = mock_port; self.console_port = console_port
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        self.log_file = open(log_dir / (self.root.name + "-host.log"), "wb")
        merged = os.environ.copy()
        merged.update({"ACUMEN2_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_IDLE_TTL_MS": "120000", "ACUMEN2_JOB_QUEUE": "8"})
        if env: merged.update(env)
        self.proc = subprocess.Popen([str(BIN / "acumen2"), "serve", "--root", str(self.root)], cwd=ROOT, env=merged, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 20), "satori not live"

    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]

    def jobs(self, status=None, feature=None):
        url = f"http://127.0.0.1:{self.console_port}/api/jobs?t={self.token}"
        if status: url += "&status=" + status
        if feature: url += "&feature=" + feature
        return http_json(url)[1]

    def send(self, group, text, user="u1"):
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/event", {"group_id": group, "channel_id": group, "user_id": user, "text": text})

    def outbox(self, channel):
        _, data = http_json(f"http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={channel}")
        return [m.get("content", "") for m in data.get("outbox", [])]

    def ask(self, group, text, expect_sub=None, timeout=8.0):
        before = len(self.outbox(group))
        self.send(group, text)
        pred = (lambda m: expect_sub in m) if expect_sub else (lambda m: True)
        found = wait_until(lambda: next((m for m in self.outbox(group)[before:] if pred(m)), None), timeout, 0.01)
        return found

    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try: self.proc.wait(timeout=4)
            except Exception: self.proc.kill(); self.proc.wait()
        try: self.log_file.close()
        except Exception: pass


BAD_TEMPLATE = '''#!/usr/bin/env python3
import json, os, struct, sys, time
def read():
    h = sys.stdin.buffer.read(4)
    if len(h) < 4: return None
    n = struct.unpack(">I", h)[0]
    b = sys.stdin.buffer.read(n)
    return json.loads(b)
def write_raw(b):
    sys.stdout.buffer.write(struct.pack(">I", len(b)) + b)
    sys.stdout.buffer.flush()
def write(obj):
    write_raw(json.dumps(obj).encode())
hello = read()
pid = hello.get("plugin_id")
MODE = %r
if MODE == "badver":
    write({"type": "ready", "protocol": 1, "plugin_id": pid, "plugin_version": "9.9.9", "pid": os.getpid(), "commands": [], "subscriptions": [], "config_ok": True, "config_error": None})
    time.sleep(3)
elif MODE == "badbig":
    sys.stdout.buffer.write(struct.pack(">I", (2 << 20)))
    sys.stdout.buffer.flush()
    time.sleep(3)
elif MODE == "badjson":
    write_raw(b"not-json")
    time.sleep(3)
elif MODE == "ok":
    write({"type": "ready", "protocol": 1, "plugin_id": pid, "plugin_version": hello.get("plugin_version", "3.0.0"), "pid": os.getpid(), "commands": [], "subscriptions": ["pipeline:message.created"], "config_ok": True, "config_error": None, "capabilities": ["events"]})
    while True:
        f = read()
        if f is None: break
        if f.get("type") == "request":
            mid, method = f.get("id"), f.get("method")
            if method == "shutdown":
                write({"type": "response", "id": mid, "ok": True, "result": {"ok": True}})
                break
            write({"type": "response", "id": mid, "ok": True, "result": {"ok": True} if method != "handle_event" else {"result": {"action": "continue", "rewrite_text": None}}})
'''


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    (WORK / "logs").mkdir(parents=True, exist_ok=True)
    for name in ["acumen2", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build workspace first")
    # 编译 Go 参考插件与 Python 启动器（仅测试时构建，运行安装包不需要编译器）
    go_bin = WORK / "bin/acumen-goref"; go_bin.parent.mkdir(parents=True, exist_ok=True)
    p = subprocess.run(["go", "build", "-o", str(go_bin), "."], cwd=ROOT / "sdk/reference/go", capture_output=True, text=True, timeout=180)
    ok("protocol.go_build", p.returncode == 0 and go_bin.exists(), p.stderr[-300:])
    py_bin = WORK / "bin/acumen-pyref"
    py_src = (ROOT / "sdk/reference/python/pyref.py").read_text()
    py_src = py_src.replace("#!/usr/bin/env python3", "#!" + sys.executable, 1)
    py_bin.write_text(py_src)
    os.chmod(py_bin, 0o755)
    ok("protocol.python_build", py_bin.exists())

    # 机器可读契约存在且合法 JSON，协议样本可解析
    schema_path = ROOT / "docs/v3/protocol.schema.json"
    ok("protocol.schema_present", schema_path.exists() and json.loads(schema_path.read_text()).get("$schema") is not None)
    samples_dir = ROOT / "docs/v3/protocol-samples"
    sample_files = sorted(samples_dir.glob("*.json")) if samples_dir.exists() else []
    ok("protocol.samples_present", len(sample_files) >= 8 and all(isinstance(json.loads(f.read_text()), dict) for f in sample_files), len(sample_files))

    d = WORK / "run"; d.mkdir()
    root = d / "root"
    mock_port, console_port = free_port(), free_port()
    mock_log = open(WORK / "logs/mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_log))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"

    pack_install(root, ROOT / "sdk/reference/python/manifest.json", py_bin, "pyref.apkg")
    pack_install(root, ROOT / "sdk/reference/go/manifest.json", go_bin, "goref.apkg")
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

[plugins.pyref]
enabled = true

[plugins.goref]
enabled = true
''')
    host = Host(root, mock_port, console_port)
    try:
        # 1. 跨语言收发
        r = host.ask("g1", "!pyref echo PY-HELLO", "PY-HELLO")
        ok("protocol.python_echo", r == "PY-HELLO", r)
        r = host.ask("g1", "!goref echo GO-HELLO", "GO-HELLO")
        ok("protocol.go_echo", r == "GO-HELLO", r)

        # 2. 后台任务
        r = host.ask("g1", "!pyref slow 180 PYTAG", "ACCEPTED:PYTAG:")
        ok("protocol.python_job_accepted", bool(r), r)
        r = host.wait_outbox("g1", lambda m: m.startswith("JOB:PYTAG:"), 5) if hasattr(host, "wait_outbox") else wait_until(lambda: next((m for m in host.outbox("g1") if m.startswith("JOB:PYTAG:")), None), 5)
        ok("protocol.python_job_reply", bool(r) and r.startswith("JOB:PYTAG:job-"), r)
        r = host.ask("g1", "!goref slow 180 GOTAG", "ACCEPTED:GOTAG:")
        ok("protocol.go_job_accepted", bool(r), r)
        r = wait_until(lambda: next((m for m in host.outbox("g1") if m.startswith("JOB:GOTAG:")), None), 5)
        ok("protocol.go_job_reply", bool(r) and r.startswith("JOB:GOTAG:job-"), r)

        # 3. 双向服务调用（插件 -> 宿主 -> 另一语言插件）
        r = host.ask("g1", "!pyref pinghost", "SERVICE:")
        data = json.loads(r[len("SERVICE:"):]) if r and r.startswith("SERVICE:") else {}
        ok("protocol.python_to_go_service", data.get("pong") == "goref" and data.get("from") == "pyref", data)
        r = host.ask("g1", "!goref pinghost", "SERVICE:")
        data = json.loads(r[len("SERVICE:"):]) if r and r.startswith("SERVICE:") else {}
        ok("protocol.go_to_python_service", data.get("pong") == "pyref" and data.get("from") == "goref", data)

        # 4. 权限拒绝与跨目标范围拒绝
        r = host.ask("g1", "!pyref denied", "DENIED:")
        ok("protocol.python_permission_denied", r == "DENIED:permission_denied", r)
        r = host.ask("g1", "!goref denied", "DENIED:")
        ok("protocol.go_permission_denied", r == "DENIED:permission_denied", r)
        r = host.ask("g1", "!pyref cross", "CROSS:")
        ok("protocol.python_cross_scope_denied", r == "CROSS:cross_channel_denied", r)
        ok("protocol.cross_scope_no_leak", not any("CROSS-SHOULD-NOT-SEND" in m for m in host.outbox("other-group")))

        # 5. 任务幂等创建键
        r = host.ask("g1", "!pyref dupjob", "DUP:")
        bits = (r or "").split(":")
        ok("protocol.job_dedupe_same_id", len(bits) == 3 and bits[1].startswith("job-") and bits[1] == bits[2], r)
        wait_until(lambda: len([m for m in host.outbox("g1") if m.startswith("JOB:dup:")]) >= 1, 4)

        # 6. 任务取消：宿主/控制台取消后不产生迟到副作用
        r = host.ask("g1", "!pyref slow 1200 CXL", "ACCEPTED:CXL:")
        job_id = r.rsplit(":", 1)[-1] if r else ""
        ok("protocol.cancel_job_id", bool(wait_until(lambda: any(j["id"] == job_id and j["status"] == "running" for j in host.jobs()["jobs"]), 4)))
        st, res = http_json(f"http://127.0.0.1:{console_port}/api/jobs/{job_id}/cancel?t={host.token}", method="POST")
        ok("protocol.cancel_api", st == 200 and res["job"]["status"] == "cancelled", res.get("job", {}).get("status"))
        time.sleep(1.5)
        ok("protocol.cancel_no_side_effect", not any("JOB:CXL" in m for m in host.outbox("g1")))

        # 7. 崩溃恢复
        st0 = host.state()
        py_workers = {w["feature"]: w["pid"] for w in st0.get("workers", [])}
        host.send("g1", "!pyref crash")
        wait_until(lambda: not any(w["feature"] == "pyref" and w["pid"] == py_workers.get("pyref") and w["alive"] for w in host.state().get("workers", [])), 4)
        time.sleep(0.15)
        r = host.ask("g1", "!pyref echo AFTER-CRASH", "AFTER-CRASH", 10)
        ok("protocol.python_crash_recovered", r == "AFTER-CRASH", r)
        st1 = host.state()
        new_py = next((w for w in st1.get("workers", []) if w["feature"] == "pyref" and w["alive"]), None)
        ok("protocol.python_crash_new_worker_pid", new_py is not None and new_py["pid"] != py_workers.get("pyref"), (py_workers.get("pyref"), new_py["pid"] if new_py else None))

        # 8. 热替换：升级后新代服务，旧命令立即路由到新版本
        py_manifest_path = ROOT / "sdk/reference/python/manifest.json"
        m2 = json.loads(py_manifest_path.read_text(encoding="utf-8")); m2["version"] = "3.0.1"; m2["platform"] = host_platform()
        if m2["platform"]["os"] == "windows" and not m2.get("entry", "").endswith(".exe"):
            m2["entry"] = m2.get("entry", "") + ".exe"
        m2p = write_manifest(m2, "pyref-301.json")
        old_pid = next((w["pid"] for w in host.state().get("workers", []) if w["feature"] == "pyref"), None)
        pkg2 = WORK / "packages/pyref-301.apkg"
        ac2("pack", "--manifest", str(m2p), "--binary", str(py_bin), "--entry", "bin/acumen-pyref", "--out", str(pkg2))
        ac2("install", str(pkg2), "--root", str(root))
        ok("protocol.hot_swap_version", bool(wait_until(lambda: next((p for p in host.state().get("plugins", []) if p["id"] == "pyref"), {}).get("version") == "3.0.1", 8)))
        ok("protocol.hot_swap_new_process", bool(wait_until(lambda: next((w for w in host.state().get("workers", []) if w["feature"] == "pyref"), {}).get("version") == "3.0.1", 8)))
        r = host.ask("g1", "!pyref echo AFTER-UPGRADE", "AFTER-UPGRADE")
        ok("protocol.hot_swap_serves", r == "AFTER-UPGRADE", r)
        new_pid = next((w["pid"] for w in host.state().get("workers", []) if w["feature"] == "pyref"), None)
        ok("protocol.hot_swap_new_process_pid", new_pid is not None and new_pid != old_pid, (old_pid, new_pid))

        # 9. 版本/帧/JSON 异常输入：宿主不崩溃，其他插件继续服务
        bad_base = ROOT / "sdk/reference/python/manifest.json"
        for mode in ["badver", "badbig", "badjson"]:
            pid = "bad" + mode[3:]
            script = WORK / "packbin" / ("script-" + mode)
            script.parent.mkdir(parents=True, exist_ok=True)
            script.write_text(BAD_TEMPLATE % mode)
            os.chmod(script, 0o755)
            m = make_pkg_manifest(bad_base, pid)
            mp = write_manifest(m, pid + ".json")
            ac2("pack", "--manifest", str(mp), "--binary", str(script), "--entry", "bin/acumen-" + pid, "--out", str(WORK / "packages" / (pid + ".apkg")))
            ac2("install", str(WORK / "packages" / (pid + ".apkg")), "--root", str(root))
            wait_until(lambda: next((p for p in host.state().get("plugins", []) if p["id"] == pid), None) is not None, 5)
            host.send("g1", "!" + pid + " probe")
            wait_until(lambda: any(e.get("feature") == pid for e in host.state().get("worker_errors", [])), 5)
        st = host.state()
        err_feats = {e.get("feature") for e in st.get("worker_errors", [])}
        ok("protocol.bad_plugins_rejected", {"badver", "badbig", "badjson"} <= err_feats, err_feats)
        r = host.ask("g1", "!goref echo HOST-ALIVE-AFTER-BAD", "HOST-ALIVE-AFTER-BAD")
        ok("protocol.host_survives_bad_frames", r == "HOST-ALIVE-AFTER-BAD", r)

        # 10. 清单协议版本超界拒绝（旧宿主/不兼容协议保护）
        m_bad_proto = make_pkg_manifest(bad_base, "badproto", extra={"protocol": {"min": 3, "max": 3}})
        mp = write_manifest(m_bad_proto, "badproto.json")
        script = WORK / "packbin/script-ok"; script.write_text(BAD_TEMPLATE % "ok"); os.chmod(script, 0o755)
        p = ac2("pack", "--manifest", str(mp), "--binary", str(script), "--entry", "bin/acumen-badproto", "--out", str(WORK / "packages/badproto.apkg"), expect=None)
        install_p = None
        if p.returncode == 0:
            install_p = ac2("install", str(WORK / "packages/badproto.apkg"), "--root", str(root), expect=None)
        ok("protocol.manifest_proto_out_of_range_rejected", p.returncode != 0 or (install_p and install_p.returncode != 0), (p.returncode, install_p.returncode if install_p else None))

        # 11. 队列背压：有界队列满时返回可重试 overloaded，不静默丢
        wait_until(lambda: (host.jobs()["summary"]["queued"] == 0 and host.jobs()["summary"]["running"] == 0), 8)
        r = host.ask("g1", "!pyref flood 14", "FLOOD:")
        ok("protocol.flood_backpressure", r == "FLOOD:ok=8,overloaded=6", r)
        done = wait_until(lambda: len([m for m in host.outbox("g1") if m.startswith("JOB:f")]) >= 8, 6)
        ok("protocol.flood_accepted_jobs_run", bool(done), len([m for m in host.outbox("g1") if m.startswith("JOB:f")]))
        wait_until(lambda: (host.jobs()["summary"]["queued"] == 0 and host.jobs()["summary"]["running"] == 0), 8)

        st = host.state()
        ok("protocol.metrics_jobs", st.get("dispatch", {}).get("jobs_done_total", 0) >= 8 and st.get("dispatch", {}).get("jobs_submitted_total", 0) >= 10,
           {"done": st.get("dispatch", {}).get("jobs_done_total"), "submitted": st.get("dispatch", {}).get("jobs_submitted_total")})
        report = {"passed": len(RESULTS), "results": RESULTS, "state_jobs": st.get("jobs", {}).get("counts")}
    finally:
        try: host.close()
        except Exception: pass
        for kind, proc, f in PROCS:
            if proc.poll() is None:
                try: proc.terminate(); proc.wait(timeout=3)
                except Exception:
                    try: proc.kill()
                    except Exception: pass
            if f:
                try: f.close()
                except Exception: pass
        out = ROOT / "docs/v3/protocol-results.json"
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2))
        print("RESULTS_PLACEHOLDER", len(RESULTS), flush=True)


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print("ERROR:", exc, flush=True)
        out = ROOT / "docs/v3/protocol-results.json"
        if out.exists():
            out.write_text(json.dumps({"error": str(exc), "results": RESULTS}, ensure_ascii=False, indent=2))
        raise
