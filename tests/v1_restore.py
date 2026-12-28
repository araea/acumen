#!/usr/bin/env python3
"""V1 功能补齐验收：群头衔真实写入、违禁词规则本、统计多指标/禁言榜、欢迎审批与留档复核、lurker 长图/后台续跑、oai 工具链/提醒/手记/委派/代办、ambient 看图与身份。"""
import json, os, shutil, signal, socket, subprocess, sys, threading, time, urllib.request, datetime, base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-v1-restore"
RESULTS = []
PROCS = []
STATE = {"requests": [], "lock": threading.Lock()}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:600]) if detail else ""), flush=True)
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
    Path(dest).write_text(json.dumps(m, ensure_ascii=False, indent=2), encoding="utf-8")
    return Path(dest)


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=15):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode()
        try: return r.status, json.loads(text)
        except Exception: return r.status, text


def wait_until(fn, timeout=12.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def run(args, env=None, timeout=180):
    merged = os.environ.copy()
    if env: merged.update(env)
    p = subprocess.run([str(a) for a in args], cwd=ROOT, env=merged, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"cmd failed {args}: {p.stderr[-1200:]}")
    return p


PNG_1X1 = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        if self.path.startswith("/cat.png"):
            self.send_response(200); self.send_header("content-type", "image/png"); self.send_header("content-length", str(len(PNG_1X1))); self.end_headers(); self.wfile.write(PNG_1X1)
        else:
            self.send_response(404); self.end_headers()
    def do_POST(self):
        length = int(self.headers.get("content-length", "0") or 0)
        try: body = json.loads(self.rfile.read(length) or b"{}")
        except Exception: body = {}
        if not self.path.endswith("/chat/completions"):
            self.send_response(404); self.end_headers(); return
        messages = body.get("messages") or []
        sys_text = " ".join(str(m.get("content", "")) for m in messages if m.get("role") == "system")
        last = messages[-1] if messages else {}
        last_role = last.get("role")
        last_raw = last.get("content", "")
        last_text = json.dumps(last_raw, ensure_ascii=False) if not isinstance(last_raw, str) else last_raw
        with STATE["lock"]:
            STATE["requests"].append({"sys": sys_text[:6000], "last_role": last_role, "last_text": last_text[:4000], "raw": last_raw if isinstance(last_raw, list) else None, "tools": bool(body.get("tools")), "model": body.get("model")})
        def plain(text):
            out = json.dumps({"choices": [{"message": {"role": "assistant", "content": text}}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)
        def tool_call(name, args):
            msg = {"role": "assistant", "content": None, "tool_calls": [{"id": "call_" + str(len(messages)), "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}
            out = json.dumps({"choices": [{"message": msg}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)
        if "你是子助手" in sys_text:
            if last_role == "tool":
                plain("SUB-DONE: " + last_text[:40])
            else:
                plain("SUB-RESULT: 已核实")
            return
        if "0-100" in sys_text or "判定" in sys_text:
            plain("88"); return
        if "请以你的身份自然地在群里接一句" in sys_text or "有人叫了你" in sys_text or "群友刚才说的是" in sys_text:
            if last_role == "tool":
                plain("收到啦")
            else:
                plain("收到啦")
            return
        if last_role == "tool":
            if "已排好" in last_text: plain("SCHED-OK")
            elif "记下" in last_text: plain("NOTE-OK")
            elif '"plugins"' in last_text: plain("PLUGINS-OK")
            elif "统计" in last_text or "排行榜" in last_text: plain("CMD-OK")
            elif "conversation" in last_text or "recent" in last_text: plain("CTX-OK")
            elif "动作发送测试" in last_text or '"action":"send"' in last_text or '"action": "send"' in last_text: plain("ACT-OK")
            elif "这是群精华内容" in last_text: plain("GROUP-OK")
            elif "message.list" in last_text or "methods" in last_text: plain("API-OK")
            elif "BASH-OK" in last_text: plain("BASH-OK")
            elif "SUB-RESULT" in last_text: plain("DELEGATE-OK")
            else: plain("TOOL-OK:" + last_text[:80])
            return
        u = last_text
        if "工具代办" in u: tool_call("acumen_command", {"command": "统计 1"})
        elif "定时提醒" in u: tool_call("schedule", {"action": "add", "text": "喝水提醒", "in_minutes": 1})
        elif "记手记" in u: tool_call("note", {"action": "add", "text": "号主喜欢喝乌龙茶"})
        elif "查上下文" in u: tool_call("satori_context", {})
        elif "发动作" in u: tool_call("satori_action", {"request": {"action": "send", "text": "动作发送测试"}})
        elif "委派" in u: tool_call("delegate", {"task": "核实一件事"})
        elif "查群精华" in u: tool_call("satori_group", {"what": "essences"})
        elif "列能力" in u: tool_call("satori_api", {"action": "list", "keyword": "群文件"})
        elif "插件列表" in u: tool_call("acumen_plugins", {"action": "list"})
        elif "跑沙箱" in u: tool_call("bash", {"command": "echo BASH-OK"})
        else: plain("PLAIN-OK")


class Host:
    def __init__(self, root, mock_port, console_port):
        self.root = Path(root); self.mock_port = mock_port; self.console_port = console_port
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        self.log_file = open(log_dir / "host.log", "wb")
        merged = os.environ.copy(); merged.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000"})
        self.proc = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=merged, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 25), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 25), "satori not live"
    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]
    def mock_state(self):
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/state")[1]
    def actions(self):
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/actions")[1]
    def outbox(self, channel):
        _, data = http_json(f"http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={channel}")
        return [m.get("content", "") for m in data.get("outbox", [])]
    def wait_outbox(self, channel, pred, timeout=15.0):
        return wait_until(lambda: next((m for m in self.outbox(channel) if pred(m)), None), timeout, 0.05)
    def close(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try: self.proc.wait(timeout=6)
            except Exception: self.proc.kill()


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-echo", "acumen-oai", "acumen-ambient", "acumen-stats", "acumen-group-title", "acumen-welcome", "acumen-lurker", "acumen-keyword-guard", "acumen-mock-satori"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    model_port = free_port()
    model_server = ThreadingHTTPServer(("127.0.0.1", model_port), ModelHandler)
    threading.Thread(target=model_server.serve_forever, daemon=True).start()
    PROCS.append(("model", model_server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    run([BIN / "acumen", "init", "--root", root])
    features = ["echo", "oai", "ambient", "stats", "group_title", "welcome", "lurker", "keyword_guard"]
    dirs = {"group_title": "group-title", "keyword_guard": "keyword-guard"}
    for feature in features:
        d = dirs.get(feature, feature)
        mpath = ROOT / "crates/plugins" / d / "manifest.json"
        mp = staged_manifest(mpath, WORK / f"{feature}.json")
        exe = f"acumen-{d}" + (".exe" if host_platform()["os"] == "windows" else "")
        pkg = WORK / f"{feature}.apkg"
        extra = ["--file", f"crates/plugins/{d}/res/lurker.html:res/lurker.html"] if feature == "lurker" else []
        run([BIN / "acumen", "pack", "--manifest", mp, "--binary", BIN / exe, "--out", pkg] + extra)
        run([BIN / "acumen", "install", pkg, "--root", root])
    cfg = f"""command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = true
port = {console_port}

[plugins.oai]
enabled = true
admins = ["u-admin"]
agent_default_model = "local/tool-model"
agent_default_thinking = "off"
terminal_enabled = true
terminal_timeout_seconds = 20

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-local"

[plugins.ambient]
enabled = true
groups = ["g-amb"]
gate_model = "local/tool-model"
reply_model = "local/tool-model"
gate_persona = "你是搭话判定器，只回一个 0-100 的整数分数。"
cooldown_seconds = 0
max_per_hour = 30
quote_probability = 0.0
daily_budget = 0
adaptive_enabled = true
tools_enabled = false

[plugins.stats]
enabled = true
top_n = 10
ranking_limit = 20
daily_report = false
chat_charts = false

[plugins.group_title]
enabled = true
admins = ["u-admin"]
sync_remote = true

[plugins.welcome]
enabled = true
verify_enabled = true
verify_question = "请回答入群问题"
verify_answer = "答案"
verify_timeout_seconds = 5
verify_timeout_action = "record"
verify_max_attempts = 3
approve_enabled = true
approve_keywords = ["暗号"]
approve_reject = true
approve_reject_message = "暗号不对"
admins = ["u-admin"]

[plugins.lurker]
enabled = true
days = 30
min_messages = 1
newcomer_days = 0
managers = "staff"
admins = ["u-admin"]
pace = {{ interval_seconds = 1, burst = 50, rest_seconds = 0, max_per_run = 20 }}
list = {{ rows_per_image = 50, image = false }}

[plugins.keyword_guard]
enabled = true
admins = ["u-admin"]
managers = "staff"
rules = []
repeat_seconds = 1
notice_seconds = 0
"""
    (root / "config.toml").write_text(cfg, encoding="utf-8")
    host = Host(root, mock_port, console_port)
    def send(group, text="", user="u1", content=None, etype="message-created", message_id=None, extra=None, operator_id=None, timestamp=None):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text, "type": etype}
        if content is not None: body["content"] = content
        if message_id: body["message_id"] = message_id
        if extra: body["extra"] = extra
        if operator_id: body["operator_id"] = operator_id
        if timestamp: body["timestamp"] = timestamp
        return http_json(f"http://127.0.0.1:{mock_port}/mock/event", body)
    try:
        # ---------- 1. 群头衔真实写入 ----------
        send("g-title", "!群头衔 设置 永久摸鱼王", user="u1")
        ok("title.set_reply", bool(host.wait_outbox("g-title", lambda m: "已设置" in m and "永久摸鱼王" in m, 10)), host.outbox("g-title"))
        ms = host.mock_state()
        ok("title.remote_special_title", any(t.get("guild_id") == "g-title" and t.get("user_id") == "u1" and t.get("title") == "永久摸鱼王" for t in ms.get("special_titles", [])), ms.get("special_titles"))
        ok("title.display_switch_enabled", ms.get("title_display", {}).get("g-title") is True, ms.get("title_display"))
        send("g-title", "!群头衔 清除", user="u1")
        ok("title.clear_remote", bool(host.wait_outbox("g-title", lambda m: "已清除" in m, 8)) and any(t.get("title") == "" for t in host.mock_state().get("special_titles", [])), host.mock_state().get("special_titles"))

        # ---------- 2. 违禁词规则本 ----------
        send("g-kg", "!违禁词 添加 测试反动词 recall", user="u-admin")
        ok("kg.add", bool(host.wait_outbox("g-kg", lambda m: "已添加规则：测试反动词" in m, 10)), host.outbox("g-kg"))
        send("g-kg", "这里有 测 试 反 动 词 哦", user="u1", message_id="kw1")
        ok("kg.normalized_hit_recall", bool(wait_until(lambda: "kw1" in host.mock_state().get("deleted", []), 10)), host.mock_state().get("deleted"))
        send("g-kg", "!违禁词 改 1 mute 5", user="u-admin")
        ok("kg.edit_action_minutes", bool(host.wait_outbox("g-kg", lambda m: "已修改" in m and "禁言 5分钟" in m, 8)), host.outbox("g-kg")[-3:])
        send("g-kg", "测试反动词 再试", user="u1b", message_id="kw2")
        ok("kg.edit_takes_effect", bool(wait_until(lambda: any(m.get("user_id") == "u1b" and m.get("duration") == 300000 for m in host.actions().get("muted", [])), 10)), host.mock_state().get("muted"))
        send("g-kg", "!违禁词 停用 1", user="u-admin")
        ok("kg.disable", bool(host.wait_outbox("g-kg", lambda m: "已停用" in m, 8)))
        before_del = len(host.mock_state().get("deleted", []))
        send("g-kg", "测试反动词 停用期间", user="u1", message_id="kw3")
        time.sleep(0.5)
        ok("kg.disabled_no_action", "kw3" not in host.mock_state().get("deleted", []), host.mock_state().get("deleted"))
        send("g-kg", "!违禁词 启用 1", user="u-admin")
        ok("kg.enable", bool(host.wait_outbox("g-kg", lambda m: "已启用" in m, 8)))
        send("g-kg", r"!违禁词 正则添加 加\s*微\s*信 recall", user="u-admin")
        ok("kg.regex_add", bool(host.wait_outbox("g-kg", lambda m: "加" in m and "已添加规则" in m, 8)), host.outbox("g-kg")[-3:])
        send("g-kg", "加  微 信 看看", user="u3", message_id="kw4")
        ok("kg.regex_hit", bool(wait_until(lambda: "kw4" in host.mock_state().get("deleted", []), 10)), host.mock_state().get("deleted"))
        send("g-kg", "!违禁词 全含 领红包 先加群 mute 3", user="u-admin")
        ok("kg.require_all_add", bool(host.wait_outbox("g-kg", lambda m: "领红包 + 先加群" in m, 8)), host.outbox("g-kg")[-3:])
        send("g-kg", "先加群 领红包", user="u4", message_id="kw5")
        ok("kg.require_all_hit", bool(wait_until(lambda: any(m.get("user_id") == "u4" and m.get("duration") == 180000 for m in host.actions().get("muted", [])), 10)), host.mock_state().get("muted"))
        send("g-kg", "!违禁词 试 这里有测试反动词", user="u-admin")
        ok("kg.trial", bool(host.wait_outbox("g-kg", lambda m: "试运行结果" in m and "测试反动词" in m, 8)), host.outbox("g-kg")[-3:])
        send("g-kg", "!违禁词 删除 测试反动词", user="u-admin")
        ok("kg.delete", bool(host.wait_outbox("g-kg", lambda m: "已删除规则" in m, 8)))
        send("g-kg", "!违禁词 恢复", user="u-admin")
        ok("kg.restore", bool(host.wait_outbox("g-kg", lambda m: "已恢复规则" in m and "测试反动词" in m, 8)), host.outbox("g-kg")[-3:])
        send("g-kg", "!违禁词 全局添加 全局测试词 recall", user="u-admin")
        ok("kg.global_add", bool(host.wait_outbox("g-kg", lambda m: "已添加规则（全局）" in m, 8)), host.outbox("g-kg")[-3:])
        send("g-kg2", "这里有全局测试词", user="u5", message_id="kw6")
        ok("kg.global_hit", bool(wait_until(lambda: "kw6" in host.mock_state().get("deleted", []), 10)), host.mock_state().get("deleted"))

        # ---------- 3. 统计多指标与禁言榜 ----------
        send("g-stat", "第一条消息 m-s1", user="u1", message_id="m-s1")
        send("g-stat", "第二条消息", user="u2", message_id="m-s2")
        send("g-stat", "", user="u1", message_id="m-s3", content="<at id=\"u2\"/> 看这个")
        send("g-stat", "", user="u2", message_id="m-s4", content="<quote id=\"m-s1\"/> 回复你")
        send("g-stat", "", user="u2", message_id="m-s5", content="<face id=\"76\"/>")
        send("g-stat", "", user="u1", message_id="m-s6", content="<img src=\"http://127.0.0.1:1/x.png\"/>")
        time.sleep(0.6)
        send("g-stat", "!本群今日发言排行榜 10", user="u1")
        ok("stats.natural_rank", bool(host.wait_outbox("g-stat", lambda m: "本群 今日 发言 排行榜" in m and "u1" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日被艾特排行榜", user="u1")
        ok("stats.mention_received", bool(host.wait_outbox("g-stat", lambda m: "被艾特排行榜" in m and "u2" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日艾特他人排行榜", user="u1")
        ok("stats.mention_given", bool(host.wait_outbox("g-stat", lambda m: "艾特他人排行榜" in m and "u1" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日被回复排行榜", user="u1")
        ok("stats.reply_received", bool(host.wait_outbox("g-stat", lambda m: "被回复排行榜" in m and "u1" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日回复他人排行榜", user="u1")
        ok("stats.reply_given", bool(host.wait_outbox("g-stat", lambda m: "回复他人排行榜" in m and "u2" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日消息类型排行榜", user="u1")
        ok("stats.message_types", bool(host.wait_outbox("g-stat", lambda m: "消息类型分布" in m and "图片" in m and "表情" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日发言字数排行榜", user="u1")
        ok("stats.chars_rank", bool(host.wait_outbox("g-stat", lambda m: "发言字数排行榜" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日发言走势", user="u1")
        ok("stats.trend", bool(host.wait_outbox("g-stat", lambda m: "按日走势" in m, 10)), host.outbox("g-stat")[-5:])
        now_s = int(time.time())
        bj_tz = datetime.timezone(datetime.timedelta(hours=8))
        day_start = int(datetime.datetime.fromtimestamp(now_s, bj_tz).replace(hour=0, minute=0, second=0, microsecond=0).timestamp())
        now_ms = int(min(now_s, max(now_s - 1200, day_start + 1)) * 1000)
        send("g-stat", etype="guild-member-updated", user="u-bad", operator_id="u-admin", extra={"_type": "satori-qq/mute", "_data": {"duration": 600000}}, timestamp=now_ms)
        time.sleep(0.5)
        send("g-stat", "!本群今日管理员禁言时长排行榜", user="u1")
        ok("stats.ban_operator", bool(host.wait_outbox("g-stat", lambda m: "管理员禁言榜" in m and "u-admin" in m and "10分钟" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!本群今日禁言排行榜", user="u1")
        ok("stats.ban_member", bool(host.wait_outbox("g-stat", lambda m: "被禁言榜" in m and "u-bad" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!所有群今日发言排行榜", user="u1")
        ok("stats.all_groups", bool(host.wait_outbox("g-stat", lambda m: "所有群 今日 发言 排行榜" in m, 10)), host.outbox("g-stat")[-5:])
        send("g-stat", "!我的今日发言排行榜", user="u1")
        ok("stats.mine", bool(host.wait_outbox("g-stat", lambda m: "我的 今日 发言 排行榜" in m, 10)), host.outbox("g-stat")[-5:])

        # ---------- 4. 欢迎审批与验证留档复核 ----------
        send("g-wel", etype="guild-member-request", user="u-new", message_id="req-1", content="我有暗号")
        ok("welcome.approve_match", bool(wait_until(lambda: any(a.get("message_id") == "req-1" and a.get("approve") is True for a in host.mock_state().get("approvals", [])), 10)), host.mock_state().get("approvals"))
        send("g-wel", etype="guild-member-request", user="u-new2", message_id="req-2", content="对不上")
        ok("welcome.reject_mismatch", bool(wait_until(lambda: any(a.get("message_id") == "req-2" and a.get("approve") is False for a in host.mock_state().get("approvals", [])), 10)), host.mock_state().get("approvals"))
        send("g-wel", etype="guild-member-added", user="u-bad-verify", message_id="j-1")
        ok("welcome.verify_question", bool(host.wait_outbox("g-wel", lambda m: "请回答入群问题" in m, 10)), host.outbox("g-wel"))
        time.sleep(6.5)
        send("g-wel", "!欢迎 记录", user="u-admin")
        ok("welcome.record_listed", bool(host.wait_outbox("g-wel", lambda m: "验证未通过留档" in m and "u-bad-verify" in m and "验证超时" in m, 10)), host.outbox("g-wel")[-5:])
        send("g-wel", "!欢迎 记录 移出 1", user="u-admin")
        ok("welcome.review_plan", bool(host.wait_outbox("g-wel", lambda m: "将复核移出 1 人" in m, 10)), host.outbox("g-wel")[-3:])
        send("g-wel", "确认移出", user="u-admin", message_id="confirm-kick-1")
        ok("welcome.review_kick", bool(host.wait_outbox("g-wel", lambda m: "已复核移出 1 人" in m, 12)) and any(k.get("user_id") == "u-bad-verify" for k in host.mock_state().get("kicked", [])), (host.outbox("g-wel")[-4:], host.mock_state().get("kicked")))

        # ---------- 5. OAI 全量工具链、提醒与手记 ----------
        send("g-oai", "##助手 (测试) local/tool-model", user="u-admin")
        ok("oai.room_create", bool(host.wait_outbox("g-oai", lambda m: "已创建房间" in m and "助手" in m, 10)), host.outbox("g-oai"))
        send("g-oai", "助手? full", user="u-admin")
        ok("oai.room_full", bool(host.wait_outbox("g-oai", lambda m: "工具档位已设为：full" in m, 8)), host.outbox("g-oai")[-3:])
        send("g-oai", "助手 工具代办", user="u-admin")
        ok("oai.acumen_command_proxy", bool(host.wait_outbox("g-oai", lambda m: "CMD-OK" in m, 15)), host.outbox("g-oai")[-5:])
        send("g-oai", "助手 记手记", user="u-admin")
        ok("oai.note_add", bool(host.wait_outbox("g-oai", lambda m: "NOTE-OK" in m, 15)), host.outbox("g-oai")[-5:])
        with STATE["lock"]: before_reqs = len(STATE["requests"])
        send("g-oai", "助手 普通聊天", user="u-admin")
        ok("oai.plain_reply", bool(host.wait_outbox("g-oai", lambda m: m.endswith("PLAIN-OK"), 12)), host.outbox("g-oai")[-3:])
        with STATE["lock"]: new_reqs = STATE["requests"][before_reqs:]
        ok("oai.note_injected_owner", any("号主喜欢喝乌龙茶" in r["sys"] for r in new_reqs), [r["sys"][:120] for r in new_reqs])
        send("g-oai", "助手 查上下文", user="u-admin")
        ok("oai.satori_context", bool(host.wait_outbox("g-oai", lambda m: "CTX-OK" in m, 15)), host.outbox("g-oai")[-4:])
        send("g-oai", "助手 发动作", user="u-admin")
        ok("oai.satori_action_send", bool(host.wait_outbox("g-oai", lambda m: "ACT-OK" in m, 15)) and "动作发送测试" in host.outbox("g-oai"), host.outbox("g-oai")[-5:])
        send("g-oai", "助手 委派", user="u-admin")
        ok("oai.delegate", bool(host.wait_outbox("g-oai", lambda m: "DELEGATE-OK" in m, 25)), host.outbox("g-oai")[-4:])
        send("g-oai", "助手 查群精华", user="u-admin")
        ok("oai.satori_group", bool(host.wait_outbox("g-oai", lambda m: "GROUP-OK" in m, 15)), host.outbox("g-oai")[-4:])
        send("g-oai", "助手 列能力", user="u-admin")
        ok("oai.satori_api_list", bool(host.wait_outbox("g-oai", lambda m: "API-OK" in m, 15)), host.outbox("g-oai")[-4:])
        send("g-oai", "助手 插件列表", user="u-admin")
        ok("oai.plugins_list", bool(host.wait_outbox("g-oai", lambda m: "PLUGINS-OK" in m, 15)), host.outbox("g-oai")[-4:])
        send("g-oai", "助手 跑沙箱", user="u-admin")
        ok("oai.bash_tool", bool(host.wait_outbox("g-oai", lambda m: "BASH-OK" in m, 20)), host.outbox("g-oai")[-4:])
        send("g-oai", "助手 定时提醒", user="u-admin")
        ok("oai.schedule_add", bool(host.wait_outbox("g-oai", lambda m: "SCHED-OK" in m, 15)), host.outbox("g-oai")[-4:])
        rem_path = root / "data/plugins/oai/reminders.json"
        def due_soon():
            if not rem_path.exists(): return False
            items = json.loads(rem_path.read_text())
            if not items: return False
            items[0]["next"] = int(time.time()) + 2
            rem_path.write_text(json.dumps(items, ensure_ascii=False))
            return True
        ok("oai.reminder_persisted", bool(wait_until(due_soon, 5)), rem_path.exists())
        fired = host.wait_outbox("g-oai", lambda m: "喝水提醒" in m, 45)
        ok("oai.reminder_tick_fires", bool(fired), host.outbox("g-oai")[-4:])

        # ---------- 6. ambient 多模态与身份注入 ----------
        before_amb = len(STATE["requests"])
        send("g-amb", "", user="u1", message_id="amb-img-1", content=f"<img src=\"http://127.0.0.1:{model_port}/cat.png\"/> 看看猫")
        replied = host.wait_outbox("g-amb", lambda m: "收到啦" in m, 20)
        ok("ambient.reply_with_image", bool(replied), host.outbox("g-amb"))
        with STATE["lock"]: amb_reqs = STATE["requests"][before_amb:]
        ok("ambient.image_sent_to_model", any(isinstance(r.get("raw"), list) and any(isinstance(p, dict) and p.get("type") == "image_url" and str(p.get("image_url", {}).get("url", "")).startswith("data:image/png;base64,") for p in r["raw"]) for r in amb_reqs), [str(r.get("raw"))[:200] for r in amb_reqs])
        ok("ambient.identity_and_samples_in_prompt", any("本群信息" in r["sys"] and "群友说话样本" in r["sys"] for r in amb_reqs), [r["sys"][-400:] for r in amb_reqs[-2:]])

        # ---------- 7. lurker 后台分批暂停/继续 ----------
        now_ms2 = int(time.time() * 1000)
        members = [{"user": {"id": "u-owner", "name": "u-owner"}, "nick": "u-owner", "roles": [{"id": "OWNER", "name": "OWNER"}], "joined_at": now_ms2 - 120 * 86400000, "last_sent_at": now_ms2 - 86400000, "level": 1, "title": ""}]
        for i in range(1, 10):
            members.append({"user": {"id": f"u-bg{i}", "name": f"u-bg{i}"}, "nick": f"u-bg{i}", "roles": [{"id": "MEMBER", "name": "MEMBER"}], "joined_at": now_ms2 - 120 * 86400000, "last_sent_at": now_ms2 - 100 * 86400000, "level": 1, "title": ""})
        http_json(f"http://127.0.0.1:{mock_port}/mock/members", {"members": members})
        send("g-lurk-bg", "!潜水", user="u-admin")
        ok("lurk.bg_scan", bool(host.wait_outbox("g-lurk-bg", lambda m: "潜水名单" in m and "9 人" in m, 12)), host.outbox("g-lurk-bg")[-3:])
        send("g-lurk-bg", "!潜水 踢 1-9", user="u-admin")
        ok("lurk.bg_plan", bool(host.wait_outbox("g-lurk-bg", lambda m: "将移出 9 人" in m, 10)), host.outbox("g-lurk-bg")[-3:])
        send("g-lurk-bg", "!潜水 确认", user="u-admin")
        ok("lurk.bg_started", bool(host.wait_outbox("g-lurk-bg", lambda m: "已开始后台分批移出 9 人" in m, 10)), host.outbox("g-lurk-bg")[-3:])
        time.sleep(1.4)
        send("g-lurk-bg", "!潜水 暂停", user="u-admin")
        ok("lurk.bg_pause_reply", bool(host.wait_outbox("g-lurk-bg", lambda m: "已暂停后台移出" in m, 8)), host.outbox("g-lurk-bg")[-3:])
        time.sleep(1.5)
        kicked_paused = len([k for k in host.mock_state().get("kicked", []) if str(k.get("user_id", "")).startswith("u-bg")])
        ok("lurk.bg_paused_stops", 1 <= kicked_paused < 9, kicked_paused)
        send("g-lurk-bg", "!潜水 继续", user="u-admin")
        ok("lurk.bg_resume_reply", bool(host.wait_outbox("g-lurk-bg", lambda m: "已继续后台移出" in m, 8)), host.outbox("g-lurk-bg")[-3:])
        done = host.wait_outbox("g-lurk-bg", lambda m: "已移出 9 人" in m, 25)
        ok("lurk.bg_finishes_after_resume", bool(done), host.outbox("g-lurk-bg")[-4:])
        kicked_all = [k for k in host.mock_state().get("kicked", []) if str(k.get("user_id", "")).startswith("u-bg")]
        ok("lurk.bg_all_kicked", len({k.get("user_id") for k in kicked_all}) == 9, kicked_all)
    finally:
        try: host.close()
        except Exception: pass
        for kind, proc, _ in reversed(PROCS):
            if kind == "host": continue
            if hasattr(proc, "shutdown"):
                try: proc.shutdown(); proc.server_close()
                except Exception: pass
            elif proc.poll() is None:
                proc.terminate()
                try: proc.wait(timeout=3)
                except Exception: proc.kill()
        out = ROOT / "docs/v1-restore-results.json"
        out.write_text(json.dumps({"passed": sum(1 for r in RESULTS if r["ok"]), "total": len(RESULTS), "results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
        print("WROTE", out)


if __name__ == "__main__":
    main()

