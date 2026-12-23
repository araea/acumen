#!/usr/bin/env python3
"""v3 oai 联网工具（web_search / web_fetch）与工具档位端到端验收。"""
import json, os, shutil, signal, socket, subprocess, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-tools"
RESULTS = []
PROCS = []
STATE = {"requests": [], "searches": 0, "lock": threading.Lock()}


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
    data = None; headers = {}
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


class MockHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _send(self, code, value):
        data = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        try: self.wfile.write(data)
        except Exception: pass

    def do_GET(self):
        if self.path.startswith("/page"):
            html = "<html><head><title>测试页</title><script>bad-script()</script></head><body><h1>标题</h1><p>PAGE-BODY 正文内容 &amp; 说明</p></body></html>".encode("utf-8")
            self.send_response(200)
            self.send_header("content-type", "text/html; charset=utf-8")
            self.send_header("content-length", str(len(html)))
            self.end_headers()
            self.wfile.write(html)
            return
        self._send(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("content-length", "0") or 0)
        raw = self.rfile.read(length)
        try: body = json.loads(raw or b"{}")
        except Exception: body = {}
        if self.path == "/v1/tools/search":
            with STATE["lock"]:
                STATE["searches"] += 1
            self._send(200, {"results": [
                {"title": "Acumen 文档", "url": "https://example.test/acumen", "summary": "RESULT-ONE 官方说明", "site_name": "example.test", "date": "2026-12-23"},
                {"title": "第二条", "url": "https://example.test/two", "summary": "RESULT-TWO 备用摘要"},
            ]})
            return
        if self.path == "/v1/tools/fetch":
            self._send(404, {"error": "fallback to local"})
            return
        if self.path == "/v1/chat/completions":
            messages = body.get("messages") or []
            tools = body.get("tools")
            users = [m.get("content", "") for m in messages if m.get("role") == "user"]
            last_user = users[-1] if users else ""
            last = messages[-1] if messages else {}
            with STATE["lock"]:
                STATE["requests"].append({"tools": bool(tools), "last_role": last.get("role"), "last_content": str(last.get("content", ""))[:200], "user": str(last_user)[:100]})
            def plain(text):
                self._send(200, {"choices": [{"message": {"role": "assistant", "content": text}}], "usage": {"total_tokens": 1}})
            def tool_call(name, args):
                self._send(200, {"choices": [{"message": {"role": "assistant", "content": None, "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}}]})
            last_content = str(last.get("content", ""))
            if last.get("role") == "tool":
                all_user = " ".join(str(u) for u in users)
                if "已写入" in last_content:
                    plain("LOCAL-WRITE-OK")
                elif "hello local" in last_content:
                    plain("LOCAL-READ-OK")
                elif "上限" in last_content:
                    plain("LIMIT-OK")
                elif "连续搜" in all_user:
                    tool_call("web_search", {"query": "连续搜索"})
                elif "RESULT-ONE" in last_content:
                    plain("FOUND: RESULT-ONE")
                elif "PAGE-BODY" in last_content:
                    plain("READ: PAGE-BODY")
                else:
                    plain("TOOL-UNEXPECTED: " + last_content[:80])
                return
            if "NO-TOOL" in str(last_user):
                plain("PLAIN-OK")
            elif "搜一下" in str(last_user):
                tool_call("web_search", {"query": "知微 测试"})
            elif "读网页" in str(last_user):
                tool_call("web_fetch", {"url": f"http://127.0.0.1:{PORT}/page"})
            elif "连续搜" in str(last_user):
                tool_call("web_search", {"query": "连续搜索"})
            elif "本地写" in str(last_user):
                tool_call("write_file", {"path": "notes/demo.txt", "content": "hello local"})
            elif "本地读" in str(last_user):
                tool_call("read_file", {"path": "notes/demo.txt"})
            elif "本地逃逸" in str(last_user):
                tool_call("read_file", {"path": "../config.toml"})
            else:
                plain("PLAIN-OK")
            return
        self._send(404, {"error": "not found"})


def start_mock():
    port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", port), MockHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("mock", server, None))
    return port


def run(args, env=None, timeout=120):
    merged = os.environ.copy()
    if env: merged.update(env)
    p = subprocess.run([str(a) for a in args], cwd=ROOT, env=merged, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"cmd failed {args}: {p.stderr[-1000:]}")
    return p


class Host:
    def __init__(self, root, mock_port, console_port):
        self.root = Path(root); self.mock_port = mock_port; self.console_port = console_port
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        self.log_file = open(log_dir / "host.log", "wb")
        merged = os.environ.copy()
        merged.update({"ACUMEN2_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_IDLE_TTL_MS": "120000"})
        self.proc = subprocess.Popen([str(BIN / "acumen2"), "serve", "--root", str(self.root)], cwd=ROOT, env=merged, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 20), "satori not live"

    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]

    def send(self, group, text, user="u1"):
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/event", {"group_id": group, "channel_id": group, "user_id": user, "text": text})

    def outbox(self, channel):
        _, data = http_json(f"http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={channel}")
        return [m.get("content", "") for m in data.get("outbox", [])]

    def wait_outbox(self, channel, pred, timeout=12.0):
        return wait_until(lambda: next((m for m in self.outbox(channel) if pred(m)), None), timeout, 0.02)

    def close(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try: self.proc.wait(timeout=5)
            except Exception: self.proc.kill()


PORT = 0


def main():
    global PORT
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen2", "acumen-echo", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    PORT = start_mock()
    mock_port, console_port = free_port(), free_port()
    mock_log = WORK / "mock.log"
    mock_out = open(mock_log, "wb")
    mock_proc = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock-satori", mock_proc, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock satori not ready"
    root = WORK / "root"; root.mkdir()
    run([BIN / "acumen2", "init", "--root", root])
    for feature in ["echo", "oai"]:
        manifest = ROOT / "crates/plugins" / ("oai" if feature == "oai" else "echo") / "manifest.json"
        pkg = WORK / f"{feature}.apkg"
        mp = staged_manifest(manifest, WORK / f"{feature}.json")
        exe = f"acumen-{feature}" + (".exe" if host_platform()["os"] == "windows" else "")
        run([BIN / "acumen2", "pack", "--manifest", mp, "--binary", BIN / exe, "--out", pkg])
        run([BIN / "acumen2", "install", pkg, "--root", root])
    (root / "config.toml").write_text(f"""command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = true
port = {console_port}
dev_assets = "{ROOT / 'res/console-v2'}"

[plugins.oai]
enabled = true
agent_default_model = "local/tool-model"
agent_default_thinking = "off"
admins = ["u1"]

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{PORT}/v1"
api_key = "sk-local"

[plugins.oai.search]
enabled = true
providers = ["deepseek"]
max_uses = 2
results = 4
timeout_seconds = 10

[plugins.oai.search.backends.deepseek]
api_key = "sk-search-test"
base_url = "http://127.0.0.1:{PORT}"
""", encoding="utf-8")
    host = Host(root, mock_port, console_port)
    try:
        host.send("g-tools", "##搜房 (联网) local/tool-model")
        assert host.wait_outbox("g-tools", lambda m: "已创建房间" in m, 8), host.outbox("g-tools")
        host.send("g-tools", "搜房? web")
        assert host.wait_outbox("g-tools", lambda m: "工具档位已设为：web" in m, 8), host.outbox("g-tools")
        host.send("g-tools", "搜房 搜一下知微")
        found = host.wait_outbox("g-tools", lambda m: "FOUND: RESULT-ONE" in m, 15)
        ok("oai.tool_search_end_to_end", bool(found), host.outbox("g-tools")[-3:])
        ok("oai.tool_search_called_backend", STATE["searches"] >= 1, STATE["searches"])
        with STATE["lock"]:
            tool_req = next((r for r in STATE["requests"] if r["tools"] and r["last_role"] == "tool"), None)
        ok("oai.tool_search_definition_sent", tool_req is not None and "RESULT-ONE" in tool_req["last_content"], tool_req)

        host.send("g-tools", "搜房 读网页")
        page = host.wait_outbox("g-tools", lambda m: "READ: PAGE-BODY" in m, 15)
        ok("oai.tool_fetch_fallback_local", bool(page), host.outbox("g-tools")[-3:])
        with STATE["lock"]:
            page_req = next((r for r in STATE["requests"] if r["tools"] and r["last_role"] == "tool" and "PAGE-BODY" in r["last_content"]), None)
        ok("oai.tool_fetch_strips_script", page_req is not None and "bad-script" not in page_req["last_content"], page_req)

        host.send("g-tools", "搜房 连续搜")
        limited = host.wait_outbox("g-tools", lambda m: "LIMIT-OK" in m, 15)
        ok("oai.tool_max_uses_enforced", bool(limited), host.outbox("g-tools")[-3:])
        ok("oai.tool_max_uses_backend_calls", STATE["searches"] == 3, STATE["searches"])

        host.send("g-tools", "##全房 (全量) local/tool-model")
        assert host.wait_outbox("g-tools", lambda m: "已创建房间" in m and "全房" in m, 8), host.outbox("g-tools")
        host.send("g-tools", "全房? full")
        assert host.wait_outbox("g-tools", lambda m: "工具档位已设为：full" in m, 8), host.outbox("g-tools")
        host.send("g-tools", "全房 本地写")
        wrote = host.wait_outbox("g-tools", lambda m: "LOCAL-WRITE-OK" in m, 15)
        ws_path = root / "data/plugins/oai/workspace/notes/demo.txt"
        ok("oai.local_write_end_to_end", bool(wrote) and ws_path.exists() and ws_path.read_text(encoding="utf-8") == "hello local", host.outbox("g-tools")[-3:])
        host.send("g-tools", "全房 本地读")
        read_back = host.wait_outbox("g-tools", lambda m: "LOCAL-READ-OK" in m, 15)
        ok("oai.local_read_end_to_end", bool(read_back), host.outbox("g-tools")[-3:])
        host.send("g-tools", "全房 本地逃逸")
        escaped = host.wait_outbox("g-tools", lambda m: "TOOL-UNEXPECTED" in m, 15)
        ok("oai.local_path_escape_rejected", bool(escaped) and ("工作区" in escaped or "路径" in escaped) and "sk-local" not in escaped, host.outbox("g-tools")[-3:])
        host.send("g-tools", "全房 本地逃逸", user="u2")
        non_admin = host.wait_outbox("g-tools", lambda m: "未知工具" in m, 15)
        ok("oai.local_tools_admin_only", bool(non_admin), host.outbox("g-tools")[-3:])
        host.send("g-tools", "##聊房 (无工具) local/tool-model")
        assert host.wait_outbox("g-tools", lambda m: "已创建房间" in m and "聊房" in m, 8), host.outbox("g-tools")
        with STATE["lock"]:
            before = len(STATE["requests"])
        host.send("g-tools", "聊房 NO-TOOL")
        plain = host.wait_outbox("g-tools", lambda m: "PLAIN-OK" in m, 12)
        ok("oai.tool_off_plain_chat", bool(plain), host.outbox("g-tools")[-3:])
        with STATE["lock"]:
            new_reqs = STATE["requests"][before:]
        ok("oai.tool_off_no_tools_param", all(not r["tools"] for r in new_reqs), new_reqs)
    finally:
        host.close()
        out = ROOT / "docs/v3/oai-tools-results.json"
        out.write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
        for name, proc, f in PROCS:
            try:
                if hasattr(proc, "shutdown"): proc.shutdown()
                elif proc.poll() is None:
                    proc.terminate()
                    try: proc.wait(timeout=3)
                    except Exception: proc.kill()
                if f: f.close()
            except Exception: pass
        print("WROTE", out, flush=True)


if __name__ == "__main__":
    main()
