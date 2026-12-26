#!/usr/bin/env python3
"""2.1.1 基线：慢模型 3 秒期间同群 !echo 阻塞实测（使用已保存的 2.1.1 宿主与签名包）。"""
import json, os, shutil, signal, socket, subprocess, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
CACHE_ROOT = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
BASE = ROOT / "dist/release-2.1.1/offline-2.1.1"
WORK = PREFIX / "tmp/ac3-slow-baseline"
DELAY = 3000


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=15):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode()
        try: return json.loads(text)
        except Exception: return text


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_GET(self):
        data = json.dumps({"data": [{"id": "slow-model"}]}).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def do_POST(self):
        n = int(self.headers.get("content-length", "0")); body = json.loads(self.rfile.read(n) or b"{}")
        users = [m.get("content", "") for m in (body.get("messages") or []) if m.get("role") == "user"]
        time.sleep(DELAY / 1000.0)
        out = json.dumps({"choices": [{"message": {"role": "assistant", "content": "REPLY:" + " | ".join(users[-2:])}}]}).encode()
        try:
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)
        except Exception: pass


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    host_bin = WORK / "acumen"; shutil.copy2(BASE / "acumen", host_bin); os.chmod(host_bin, 0o755)
    mock_bin = WORK / "acumen-mock-satori"
    # 使用当前仓库构建的 mock satori（协议与 2.1.1 一致）
    shutil.copy2(Path(os.environ.get("ACUMEN_MOCK_BIN", CACHE_ROOT / "acumen-target/release/acumen-mock-satori")), mock_bin); os.chmod(mock_bin, 0o755)
    root = WORK / "root"
    for pkg in ["echo", "oai"]:
        subprocess.run([str(host_bin), "install", str(BASE / "packages" / f"{pkg}.apkg"), "--root", str(root)], check=True, capture_output=True)
    mp, cp, modelp = free_port(), free_port(), free_port()
    model = ThreadingHTTPServer(("127.0.0.1", modelp), H)
    threading.Thread(target=model.serve_forever, daemon=True).start()
    mock_log = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(mock_bin), "--listen", f"127.0.0.1:{mp}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT)
    (root / "config.toml").write_text(f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mp}"
token = "devtoken"

[console]
enabled = true
port = {cp}

[plugins.oai]
enabled = true
agent_default_model = "local/slow-model"
agent_default_thinking = "off"
admins = []

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{modelp}/v1"
api_key = "sk-local-test"
''')
    log = open(WORK / "host.log", "wb")
    env = os.environ.copy(); env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000"})
    host = subprocess.Popen([str(host_bin), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT)
    try:
        for _ in range(300):
            if (root / "state/console-url.txt").exists() and (root / "state/console-token").exists():
                break
            time.sleep(0.05)
        token = (root / "state/console-token").read_text().strip()
        for _ in range(200):
            try:
                st = http_json(f"http://127.0.0.1:{cp}/api/state?t={token}")
                if any(c.get("events_live") for c in st.get("satori", {}).get("connections", [])): break
            except Exception: pass
            time.sleep(0.05)
        def send(group, text):
            http_json(f"http://127.0.0.1:{mp}/mock/event", {"group_id": group, "channel_id": group, "user_id": "u1", "text": text})
        def outbox(group):
            return [m.get("content", "") for m in http_json(f"http://127.0.0.1:{mp}/mock/outbox?channel_id={group}").get("outbox", [])]
        def wait(pred, timeout=15):
            end = time.time() + timeout
            while time.time() < end:
                v = pred()
                if v: return v
                time.sleep(0.005)
            return None
        send("g1", "管家大人 预热"); assert wait(lambda: next((m for m in outbox("g1") if "预热" in m), None), 15), "warmup"
        # 空闲 echo
        idle = []
        for i in range(5):
            t0 = time.perf_counter(); send("g1", f"!echo IDLE-{i}")
            assert wait(lambda: next((m for m in outbox("g1") if f"IDLE-{i}" in m), None), 5)
            idle.append((time.perf_counter() - t0) * 1000.0)
        # 慢模型在途期间同群与另一群 echo（旧实现串行等待，阻塞约 3 秒）
        send("g1", "管家大人 慢请求 BASE-SLOW")
        time.sleep(0.25)
        samples = []
        t0 = time.perf_counter(); send("g1", "!echo BASE-SAME")
        assert wait(lambda: next((m for m in outbox("g1") if "BASE-SAME" in m), None), 10)
        same_ms = (time.perf_counter() - t0) * 1000.0
        slow_ok = wait(lambda: next((m for m in outbox("g1") if "BASE-SLOW" in m), None), 10)
        report = {"version": "2.1.1", "delay_ms": DELAY, "idle_echo_ms": round(sorted(idle)[len(idle)//2], 3), "slow_same_group_echo_ms": round(same_ms, 3), "slow_answer_ok": bool(slow_ok)}
        (ROOT / "docs/slow-baseline-results.json").write_text(json.dumps(report, ensure_ascii=False, indent=2))
        print(json.dumps(report, ensure_ascii=False))
    finally:
        host.terminate(); mock.terminate()
        try: host.wait(timeout=5)
        except Exception: host.kill()
        try: mock.wait(timeout=5)
        except Exception: mock.kill()
        model.shutdown(); log.close(); mock_log.close()


if __name__ == "__main__":
    main()
