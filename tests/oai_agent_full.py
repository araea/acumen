#!/usr/bin/env python3
"""全量智能体验收：admins 留空时 full 档完整工具链、跨会话历史、Satori/平台 API、只读数据库与宿主 shell。"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-oai-agent-full"
RESULTS = []
PROCS = []
STATE = {"requests": [], "lock": threading.Lock(), "tools": []}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:600]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=15):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode("utf-8", "replace")
        try: return r.status, json.loads(text)
        except Exception: return r.status, text


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def host_platform():
    import platform as pf
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    return {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def run(args, env=None, timeout=120):
    merged = os.environ.copy()
    if env: merged.update(env)
    p = subprocess.run([str(a) for a in args], cwd=ROOT, env=merged, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"cmd failed {args}: {p.stderr[-1200:]}")
    return p


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def _send(self, value):
        data = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data)
    def do_POST(self):
        n = int(self.headers.get("content-length", "0") or 0)
        try: body = json.loads(self.rfile.read(n) or b"{}")
        except Exception: body = {}
        messages = body.get("messages") or []
        tools = body.get("tools") or []
        last = messages[-1] if messages else {}
        last_role = last.get("role")
        last_text = str(last.get("content", ""))
        user_text = ""
        for m in reversed(messages):
            if m.get("role") == "user" and isinstance(m.get("content"), str):
                user_text = m["content"]; break
        with STATE["lock"]:
            STATE["requests"].append({"role": last_role, "content": last_text[:6000], "user": user_text[:500], "tools": [t.get("function", {}).get("name", "") for t in tools]})
        def plain(text): self._send({"choices": [{"message": {"role": "assistant", "content": text}}]})
        def tool_call(name, args):
            self._send({"choices": [{"message": {"role": "assistant", "content": None, "tool_calls": [{"id": "call_" + str(len(messages)), "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}}]})
        if last_role == "tool":
            if "查记录" in user_text:
                plain("HISTORY-OK" if "本群历史消息甲" in last_text and "本群历史消息乙" in last_text else "HISTORY-MISS:" + last_text[:120])
            elif "关键词记录" in user_text:
                plain("KW-OK" if "本群历史消息乙" in last_text and "本群历史消息甲" not in last_text else "KW-MISS:" + last_text[:160])
            elif "全库搜索" in user_text:
                plain("SEARCH-OK" if "跨群秘密记录" in last_text else "SEARCH-MISS:" + last_text[:120])
            elif "查参数" in user_text:
                plain("DESC-OK" if "special_title" in last_text and "params" in last_text else "DESC-MISS:" + last_text[:120])
            elif "原生搜索" in user_text:
                plain("NATIVE-OK" if "QQ原生全文搜索命中" in last_text else "NATIVE-MISS:" + last_text[:160])
            elif "列能力" in user_text:
                plain("API-LIST-OK" if "special_title" in last_text else "API-LIST-MISS:" + last_text[:120])
            elif "调平台接口" in user_text:
                plain("API-CALL-OK" if '"ok":true' in last_text.replace(" ", "") else "API-CALL-MISS:" + last_text[:120])
            elif "看账号" in user_text:
                plain("LOGINS-OK" if '"connections"' in last_text and "red:bot-1" in last_text else "LOGINS-MISS:" + last_text[:120])
            elif "查数据库" in user_text:
                plain("DB-OK" if '"n"' in last_text and "row_count" in last_text and "read_only" in last_text else "DB-MISS:" + last_text[:120])
            elif "跑命令" in user_text:
                plain("BASH-OK" if "退出码 0" in last_text and "data/acumen.db" in last_text and "row" not in last_text else "BASH-MISS:" + last_text[:160])
            else:
                plain("UNEXPECTED:" + last_text[:120])
            return
        if "看工具" in user_text:
            names = [t.get("function", {}).get("name", "") for t in tools]
            with STATE["lock"]: STATE["tools"] = names
            plain("TOOLS-OK")
            return
        if "查记录" in user_text: tool_call("satori_history", {"limit": 10})
        elif "关键词记录" in user_text: tool_call("satori_history", {"keyword": "历史消息乙", "limit": 5})
        elif "查参数" in user_text: tool_call("satori_api", {"action": "describe", "method": "special_title"})
        elif "全库搜索" in user_text: tool_call("history_search", {"query": "跨群秘密记录", "scope": "all", "limit": 5})
        elif "原生搜索" in user_text: tool_call("satori_api", {"action": "call", "method": "message_search", "params": {"keyword": "历史消息甲"}})
        elif "列能力" in user_text: tool_call("satori_api", {"action": "list", "keyword": "special"})
        elif "调平台接口" in user_text: tool_call("satori_api", {"action": "call", "method": "special_title", "params": {"guild_id": "g-full", "user_id": "u-random", "title": "智体头衔"}})
        elif "看账号" in user_text: tool_call("satori_api", {"action": "logins"})
        elif "查数据库" in user_text: tool_call("db_query", {"action": "query", "sql": "SELECT COUNT(*) AS n FROM messages"})
        elif "跑命令" in user_text:
            cmd = "pwd; test -f data/acumen.db && echo data/acumen.db; python3 -c \"import sqlite3; c=sqlite3.connect('data/acumen.db'); print(c.execute('SELECT COUNT(*) FROM messages').fetchone()[0])\""
            tool_call("bash", {"command": cmd})
        else: plain("PLAIN-OK")


def start_model():
    port = free_port()
    srv = ThreadingHTTPServer(("127.0.0.1", port), ModelHandler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    PROCS.append(("model", srv, None))
    return port


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    model_port = start_model()
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    run([BIN / "acumen", "init", "--root", root])
    manifest = json.loads((ROOT / "crates/plugins/oai/manifest.json").read_text(encoding="utf-8"))
    manifest["platform"] = host_platform()
    mf = WORK / "oai.json"; mf.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
    pkg = WORK / "oai.apkg"
    run([BIN / "acumen", "pack", "--manifest", mf, "--binary", BIN / "acumen-oai", "--out", pkg])
    run([BIN / "acumen", "install", pkg, "--root", root])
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
agent_default_model = "local/tool-model"
agent_default_thinking = "off"

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-local"
""", encoding="utf-8")
    log = open(WORK / "host.log", "wb")
    env = os.environ.copy(); env["ACUMEN_ALLOW_PRIVATE_HTTP"] = "1"
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, log))
    try:
        token = wait_until(lambda: (root / "state/console-token").read_text().strip() if (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8 else "", 20)
        assert token, "console not ready"
        base = f"http://127.0.0.1:{console_port}"
        state = lambda: http_json(f"{base}/api/state?t={token}")[1]
        assert wait_until(lambda: state().get("satori", {}).get("connections") and all(c.get("events_live") for c in state()["satori"]["connections"]), 20), "satori not live"
        login_id = state()["satori"]["connections"][0]["login_id"]
        def outbox():
            return [m.get("content", "") for m in http_json(f"http://127.0.0.1:{mock_port}/mock/outbox")[1].get("outbox", [])]
        def send(text, group="g-full", user="u-random"):
            http_json(f"http://127.0.0.1:{mock_port}/mock/event", {"group_id": group, "channel_id": group, "user_id": user, "text": text})
        def wait_reply(marker, timeout=20):
            return wait_until(lambda: next((t for t in outbox() if marker in t), None), timeout)
        # 创建全量房间（admins 完全留空）
        send("##全智 (测试)")
        assert wait_reply("已创建房间"), outbox()
        send("全智? full")
        assert wait_reply("工具档位已设为：full"), outbox()
        # 种入聊天记录（本群逐条事件 + 其他群直接写库后同步索引）
        send("全智 本群历史消息甲")
        assert wait_reply("PLAIN-OK"), outbox()
        send("全智 本群历史消息乙")
        assert wait_reply("PLAIN-OK"), outbox()
        con = sqlite3.connect(str(root / "data/acumen.db"))
        now = int(time.time())
        for i, (ch, grp, text) in enumerate([("g-other", "g-other", "跨群秘密记录只有号主全量档能搜"), ("private:777", "", "私聊里的跨群秘密记录")]):
            payload = {"channel": {"id": ch, "type": 0 if grp else 1}, "user": {"id": "u9", "name": "旧友"}, "message": {"content": text}}
            con.execute("INSERT INTO messages(event_id,platform,login_id,self_id,channel_id,group_id,user_id,message_id,text,payload,timestamp,received_at,msg_chars) VALUES(?,?,?,'bot-1',?,?,?,?,?,?,?,?,?)",
                        (f"agent-full-{i}", "red", login_id, ch, grp, "u9", f"agent-mid-{i}", text, json.dumps(payload, ensure_ascii=False), now - 3600 - i, now - 3600 - i, len(text)))
        con.commit(); con.close()
        http_json(f"{base}/api/search/sync?t={token}", {})
        wait_until(lambda: (lambda d: d.get("index", {}).get("indexed_rows", 0) >= 2 and d.get("index", {}).get("pending_estimate") == 0 and not d.get("index", {}).get("building"))(http_json(f"{base}/api/search/status?t={token}")[1]), 15)
        # 1) 工具挂载完整（admins 留空也必须是全量智能体）
        send("全智 看工具")
        assert wait_reply("TOOLS-OK"), outbox()
        tools = set(STATE["tools"])
        need = {"satori_history", "history_search", "satori_api", "satori_action", "db_query", "bash", "run_terminal", "read_file", "write_file", "edit", "glob", "grep", "satori_group", "satori_read", "satori_context", "delegate"}
        ok("agent_full.tools_mounted_without_admins", need <= tools, sorted(tools))
        # 2) 本群聊天记录
        send("全智 查记录")
        hist = wait_reply("HISTORY-OK")
        ok("agent_full.satori_history_reads_chat", bool(hist), (hist, outbox()[-3:], [r for r in STATE["requests"][-3:]]))
        # 2b) 关键词过滤在宿主 SQL 层生效
        send("全智 关键词记录")
        kw = wait_reply("KW-OK")
        ok("agent_full.satori_history_keyword_filter", bool(kw), (kw, outbox()[-2:]))
        # 3) 跨群/跨私聊全文检索 scope=all
        send("全智 全库搜索")
        search = wait_reply("SEARCH-OK")
        ok("agent_full.history_search_global_scope", bool(search), (search, outbox()[-3:]))
        # 4) satori_api list 平台专有能力
        send("全智 列能力")
        api_list = wait_reply("API-LIST-OK")
        ok("agent_full.satori_api_lists_platform_actions", bool(api_list), (api_list, outbox()[-3:]))
        # 4b) describe 返回平台动作参数
        send("全智 查参数")
        desc = wait_reply("DESC-OK")
        ok("agent_full.satori_api_describe_action", bool(desc), (desc, outbox()[-2:]))
        # 4c) QQ 原生 message_search 裸动作名自动走 internal/ 路由
        send("全智 原生搜索")
        native = wait_reply("NATIVE-OK")
        ok("agent_full.satori_api_qq_native_search", bool(native), (native, outbox()[-2:]))
        # 5) satori_api 裸动作名自动走 internal/ 路由（QQ 专有 special_title）
        send("全智 调平台接口")
        api_call = wait_reply("API-CALL-OK")
        mock_state = http_json(f"http://127.0.0.1:{mock_port}/mock/state")[1]
        ok("agent_full.satori_api_calls_platform_action", bool(api_call) and any(x.get("title") == "智体头衔" for x in mock_state.get("special_titles", [])), (api_call, mock_state.get("special_titles"), [r for r in STATE["requests"][-2:]]))
        # 6) logins 列表
        send("全智 看账号")
        logins = wait_reply("LOGINS-OK")
        ok("agent_full.satori_api_logins", bool(logins), (logins, outbox()[-2:]))
        # 7) db_query 只读 SQL
        send("全智 查数据库")
        db = wait_reply("DB-OK")
        ok("agent_full.db_query_readonly_sql", bool(db), (db, outbox()[-2:]))
        # 8) bash 真实宿主 shell 能看到 data/acumen.db 与消息数
        send("全智 跑命令")
        bash = wait_reply("BASH-OK", 25)
        ok("agent_full.bash_host_shell_reads_db", bool(bash), (bash, outbox()[-2:], [r for r in STATE["requests"][-2:]]))
    finally:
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
        out = ROOT / "docs/oai-agent-full-results.json"
        out.write_text(json.dumps({"results": RESULTS, "count": len(RESULTS), "all_ok": all(r["ok"] for r in RESULTS)}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"WROTE {out} ({len(RESULTS)} checks)", flush=True)


if __name__ == "__main__":
    main()
