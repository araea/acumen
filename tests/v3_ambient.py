#!/usr/bin/env python3
"""v3 ambient 高峰换模型与世界/心情提示端到端验收。"""
import json, os, shutil, signal, socket, subprocess, threading, time, urllib.request, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-ambient"
RESULTS = []
PROCS = []
STATE = {"requests": [], "lock": threading.Lock()}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, timeout=10):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, json.loads(r.read().decode())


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


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        length = int(self.headers.get("content-length", "0") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        messages = body.get("messages") or []
        sys_text = " ".join(str(m.get("content", "")) for m in messages if m.get("role") == "system")
        with STATE["lock"]:
            STATE["requests"].append({"model": body.get("model"), "system": sys_text})
        content = "90" if "判定" in sys_text or "0-100" in sys_text else "回答：好"
        out = json.dumps({"choices": [{"message": {"role": "assistant", "content": content}}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen2", "acumen-ambient", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    model_port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", model_port), ModelHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("model", server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen2"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    for feature in ["oai", "ambient"]:
        m = json.loads((ROOT / f"crates/plugins/{feature}/manifest.json").read_text(encoding="utf-8"))
        import platform as pf
        if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
        else:
            m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
        mf = WORK / f"{feature}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{feature}.apkg"
        subprocess.run([str(BIN / "acumen2"), "pack", "--manifest", str(mf), "--binary", str(BIN / f"acumen-{feature}"), "--out", str(pkg)], cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen2"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    # 2026-09-28 周一 10:00 北京时间（高峰窗口内）
    beijing = datetime.timezone(datetime.timedelta(hours=8))
    now_ts = int(datetime.datetime(2026, 9, 28, 10, 0, tzinfo=beijing).timestamp())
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
agent_default_model = "deepseek/gate"
agent_default_thinking = "off"

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-deep"

[plugins.oai.providers.cheap]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-cheap"

[plugins.ambient]
enabled = true
groups = ["g-amb"]
gate_model = "deepseek/gate"
reply_model = "deepseek/reply"
gate_fast = true
thinking = "off"
score_threshold = 55
cooldown_seconds = 0
max_per_hour = 100
life_enabled = true
mood_enabled = true

[plugins.ambient.peak]
mode = "swap"
model = "cheap/fast"
swap_reply = false
windows = ["09:00-12:00"]
weekdays = [1, 2, 3, 4, 5]
holidays = []

[plugins.ambient.world]
enabled = true
city = "宁波"
age = 26
job = "上班"
salary = 8000
rent = 2000
latitude = 29.87
longitude = 121.54
""", encoding="utf-8")
    log_path = WORK / "host.log"
    f = open(log_path, "wb")
    env = os.environ.copy()
    env.update({"ACUMEN2_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_IDLE_TTL_MS": "120000", "ACUMEN2_AMBIENT_NOW": str(now_ts)})
    host = subprocess.Popen([str(BIN / "acumen2"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=f, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, f))
    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        token = (root / "state/console-token").read_text().strip()
        assert wait_until(lambda: http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")[1].get("satori", {}).get("connections") and all(c.get("events_live") for c in http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")[1]["satori"]["connections"]), 20), "satori not live"
        http_json(f"http://127.0.0.1:{mock_port}/mock/event", {"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "今天中午吃什么"})
        replied = wait_until(lambda: next((m for m in http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id=g-amb")[1].get("outbox", []) if "回答：" in m.get("content", "")), None), 15)
        ok("ambient.reply", bool(replied), (replied or {}).get("content"))
        with STATE["lock"]:
            reqs = list(STATE["requests"])
        ok("ambient.peak_swap_gate_model", len(reqs) >= 2 and reqs[0]["model"] == "fast", [r["model"] for r in reqs])
        ok("ambient.peak_keeps_reply_without_swap_reply", len(reqs) >= 2 and reqs[1]["model"] == "reply", [r["model"] for r in reqs])
        world = json.loads((root / "data/plugins/ambient/world.json").read_text(encoding="utf-8")) if (root / "data/plugins/ambient/world.json").exists() else {}
        ok("ambient.world_state_persisted", world.get("initialized") and "宁波" in reqs[1]["system"] and "此刻的状态" in reqs[1]["system"], {"world": world, "has_world_prompt": "此刻的状态" in (reqs[1]["system"] if len(reqs) > 1 else "")})
    finally:
        out = ROOT / "docs/v3/ambient-results.json"
        out.write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
        for name, proc, fobj in PROCS:
            try:
                if hasattr(proc, "shutdown"): proc.shutdown()
                elif proc.poll() is None:
                    proc.send_signal(signal.SIGTERM)
                    try: proc.wait(timeout=4)
                    except Exception: proc.kill()
                if fobj: fobj.close()
            except Exception:
                pass
        print("WROTE", out, flush=True)


if __name__ == "__main__":
    main()
