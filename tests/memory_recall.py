#!/usr/bin/env python3
"""长期记忆的插件接入验收：ambient 发言前自动注入旧事回忆，oai history_search 工具与群/私聊作用域隔离。"""
import json, os, shutil, signal, socket, sqlite3, subprocess, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-memory-recall"
RESULTS = []
PROCS = []
STATE = {"requests": [], "lock": threading.Lock()}

def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:500]) if detail else ""), flush=True)
    if not cond: raise AssertionError(name + " " + str(detail))

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def http_json(url, body=None, timeout=10):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, json.loads(r.read().decode())

def wait_until(fn, timeout=12.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception: pass
        time.sleep(interval)
    return None

class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        self.send_response(404); self.end_headers()
    def do_POST(self):
        n = int(self.headers.get("content-length", "0") or 0)
        try: body = json.loads(self.rfile.read(n) or b"{}")
        except Exception: body = {}
        messages = body.get("messages") or []
        sys_text = " ".join(str(m.get("content", "")) for m in messages if m.get("role") == "system")
        last = messages[-1] if messages else {}
        last_role = last.get("role")
        last_text = str(last.get("content", ""))
        user_text = ""
        for m in reversed(messages):
            if m.get("role") == "user": user_text = str(m.get("content", "")); break
        tcs = []
        for m in messages:
            for tc in (m.get("tool_calls") or []):
                tcs.append(tc.get("function"))
        with STATE["lock"]:
            STATE["requests"].append({"model": body.get("model"), "system": sys_text, "last_role": last_role, "last_text": last_text[:4000], "user": user_text[:1000], "tools": bool(body.get("tools")), "tcs": tcs})
        def plain(text):
            out = json.dumps({"choices": [{"message": {"role": "assistant", "content": text}}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)
        def tool_call(name, args):
            msg = {"role": "assistant", "content": None, "tool_calls": [{"id": "call_mem", "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}
            out = json.dumps({"choices": [{"message": msg}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)
        if last_role == "tool":
            if "越权搜索" in user_text:
                plain("越权被拒")
            elif "历史查到了" in user_text or "翻翻历史" in user_text:
                plain("历史查到了" if "稀有旧事" in last_text else "历史里没找到")
            else:
                plain("工具已执行")
            return
        if "越权搜索" in user_text:
            tool_call("history_search", {"query": "稀有旧事", "group_id": "g-other", "limit": 5}); return
        if "翻翻历史" in user_text:
            tool_call("history_search", {"query": "稀有旧事", "limit": 5}); return
        if "0-100" in sys_text or "判定" in sys_text:
            plain("90"); return
        if "更早以前的群聊回忆" in sys_text and "记得旧事" in user_text:
            plain("旧事我记得一点"); return
        plain("回答：好")

def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-ambient", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    model_port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", model_port), ModelHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("model", server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, env=os.environ.copy(), stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    import platform as pf
    for feature in ["oai", "ambient"]:
        m = json.loads((ROOT / f"crates/plugins/{feature}/manifest.json").read_text(encoding="utf-8"))
        if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
        else:
            m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
        mf = WORK / f"{feature}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{feature}.apkg"
        subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(mf), "--binary", str(BIN / f"acumen-{feature}"), "--out", str(pkg)], cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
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
dev_assets = "{ROOT / 'res/console'}"

[plugins.oai]
enabled = true
agent_default_model = "deepseek/gate"
agent_default_thinking = "off"

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-deep"

[plugins.ambient]
enabled = true
groups = ["g-amb"]
gate_model = "deepseek/gate"
reply_model = "deepseek/reply"
gate_fast = true
thinking = "off"
score_threshold = 10
cooldown_seconds = 0
max_per_hour = 100
life_enabled = false
mood_enabled = false
reflect_enabled = false
scan_enabled = false
learning_enabled = false
images_enabled = false
members_enabled = false
identity_enabled = false
quote_probability = 0
sticker_max = 0
tools_enabled = true
tool_steps = 3
tool_action_budget = 10
recall_enabled = true
recall_max = 3
recall_older_minutes = 60
""", encoding="utf-8")
    log = open(WORK / "host.log", "wb")
    env = os.environ.copy(); env["ACUMEN_ALLOW_PRIVATE_HTTP"] = "1"
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, log))
    try:
        token = wait_until(lambda: (root / "state/console-token").read_text().strip() if (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8 else "", 20)
        assert token, "console token not ready"
        base = f"http://127.0.0.1:{console_port}"
        assert wait_until(lambda: http_json(f"{base}/api/state?t={token}")[1].get("satori", {}).get("connections") and all(c.get("events_live") for c in http_json(f"{base}/api/state?t={token}")[1]["satori"]["connections"]), 20), "satori not live"
        # 向主库写入两条很久以前的旧事（一条本群、一条别的群）+ 一条私聊；由宿主后台索引任务吸收
        st_conns = http_json(f"{base}/api/state?t={token}")[1].get("satori", {}).get("connections") or []
        mock_login = st_conns[0].get("login_id", "red:bot-1") if st_conns else "red:bot-1"
        now = int(time.time())
        def payload(platform, channel, group, sender, uid, text):
            if group:
                return {"channel": {"id": channel, "name": "本群", "type": 0}, "guild": {"id": channel, "name": "本群"}, "member": {"name": sender, "nick": sender}, "user": {"id": uid, "name": sender}, "message": {"content": text}}
            return {"channel": {"id": channel, "type": 1}, "user": {"id": uid, "name": sender, "nick": sender}, "message": {"content": text}}
        dbp = root / "data/acumen.db"
        con = sqlite3.connect(str(dbp))
        seed = [
            ("hist-amb", "red", mock_login, "g-amb", "g-amb", "u9", "老群友", "以前在群里聊过稀有旧事的服务器迁移方案", payload("red", "g-amb", "g-amb", "老群友", "u9", "以前在群里聊过稀有旧事的服务器迁移方案")),
            ("hist-other", "red", mock_login, "g-other", "g-other", "u8", "别群人", "别群秘密的稀有旧事绝不能泄漏", payload("red", "g-other", "g-other", "别群人", "u8", "别群秘密的稀有旧事绝不能泄漏")),
            ("hist-priv", "red", mock_login, "private:3373167460", "", "3373167460", "号主", "私聊里提过稀有旧事的私密内容", payload("red", "private:3373167460", "", "号主", "3373167460", "私聊里提过稀有旧事的私密内容")),
        ]
        for i, (ev, plat, login, ch, grp, uid, sender, text, pay) in enumerate(seed):
            con.execute("INSERT INTO messages(event_id,platform,login_id,self_id,channel_id,group_id,user_id,message_id,text,payload,timestamp,received_at,msg_chars) VALUES(?,?,?,'bot',?,?,?,?,?,?,?,?,?)",
                        (ev, plat, login, ch, grp, uid, f"mid-old-{i}", text, json.dumps(pay, ensure_ascii=False), now - 7200 - i, now - 7200 - i, len(text)))
        con.commit(); con.close()
        http_json(f"{base}/api/search/sync?t={token}", {})
        ready = wait_until(lambda: (lambda d: d.get("index", {}).get("indexed_rows") == 3 and d.get("index", {}).get("pending_estimate") == 0 and not d.get("index", {}).get("building"))(http_json(f"{base}/api/search/status?t={token}")[1]) if http_json(f"{base}/api/search/status?t={token}")[0] == 200 else False, 15)
        ok("recall.old_history_indexed", bool(ready), http_json(f"{base}/api/search/status?t={token}")[1])
        def mock_event(payload):
            return http_json(f"http://127.0.0.1:{mock_port}/mock/event", payload)
        def outbox_texts():
            return [m.get("content", "") for m in http_json(f"http://127.0.0.1:{mock_port}/mock/outbox")[1].get("outbox", [])]
        # 1) ambient 发言前自动回忆：本群旧事被注入，别群与私聊内容不出现
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 记得旧事吗"})
        got_reply = wait_until(lambda: any("旧事我记得一点" in t for t in outbox_texts()), 15)
        with STATE["lock"]:
            reqs = list(STATE["requests"])
        recall_reqs = [r for r in reqs if "更早以前的群聊回忆" in r.get("system", "")]
        ok("recall.ambient_reply", bool(got_reply), outbox_texts()[-3:])
        ok("recall.ambient_injected", bool(recall_reqs) and any("稀有旧事" in r["system"] and "迁移方案" in r["system"] for r in recall_reqs), [r.get("system", "")[-400:] for r in recall_reqs[-2:]])
        ok("recall.ambient_scoped_no_leak", all("别群秘密" not in r["system"] and "私密内容" not in r["system"] for r in reqs), [("别群秘密" in r["system"], "私密内容" in r["system"]) for r in reqs[-4:]])
        # 2) 工具：ambient 工具循环经 oai agent_tool 调 history_search（同群授权）
        before = len(outbox_texts())
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 翻翻历史"})
        tool_reply = wait_until(lambda: any("历史查到了" in t for t in outbox_texts()[before:]), 15)
        with STATE["lock"]:
            tool_results = [r["last_text"] for r in STATE["requests"] if r.get("last_role") == "tool"]
        ok("tool.history_search_reply", bool(tool_reply), outbox_texts()[before:])
        ok("tool.history_search_scoped_result", any("稀有旧事" in t and "迁移方案" in t for t in tool_results) and all("别群秘密" not in t and "私密内容" not in t for t in tool_results), [t[:200] for t in tool_results[-3:]])
        # 3) 越权：工具显式指定别的群 → 宿主拒绝，工具结果不含别群内容
        before = len(outbox_texts())
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 越权搜索"})
        denied_reply = wait_until(lambda: any("越权被拒" in t for t in outbox_texts()[before:]), 15)
        with STATE["lock"]:
            tool_results = [r["last_text"] for r in STATE["requests"] if r.get("last_role") == "tool"]
        denied = [t for t in tool_results if "outside grant" in t or "cross_scope" in t]
        ok("tool.history_search_cross_scope_denied", bool(denied_reply) and bool(denied) and all("别群秘密" not in t for t in tool_results), [t[:200] for t in tool_results[-3:]])
    finally:
        out = ROOT / "docs/memory-recall-results.json"
        out.write_text(json.dumps({"results": RESULTS, "count": len(RESULTS), "all_ok": all(r["ok"] for r in RESULTS)}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        for name, proc, fh in reversed(PROCS):
            try:
                if name == "model": proc.shutdown(); proc.server_close()
                else:
                    proc.terminate()
                    try: proc.wait(timeout=5)
                    except Exception: proc.kill()
            except Exception: pass
            try:
                if fh: fh.close()
            except Exception: pass
    print(f"WROTE docs/memory-recall-results.json ({len(RESULTS)} checks)", flush=True)

if __name__ == "__main__":
    main()
