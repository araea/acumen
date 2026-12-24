#!/usr/bin/env python3
"""v3 ambient 高峰换模型与世界/心情提示端到端验收。"""
import base64, json, os, shutil, signal, socket, subprocess, threading, time, urllib.request, datetime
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


PNG_1X1 = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")

class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path.startswith("/cat.png"):
            self.send_response(200)
            self.send_header("content-type", "image/png")
            self.send_header("content-length", str(len(PNG_1X1)))
            self.end_headers()
            self.wfile.write(PNG_1X1)
        else:
            self.send_response(404)
            self.end_headers()

    def do_POST(self):
        length = int(self.headers.get("content-length", "0") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        messages = body.get("messages") or []
        sys_text = " ".join(str(m.get("content", "")) for m in messages if m.get("role") == "system")
        last_user = ""
        last_role = messages[-1].get("role") if messages else ""
        last_text = str(messages[-1].get("content", "")) if messages else ""
        for m in reversed(messages):
            if m.get("role") == "user":
                last_user = str(m.get("content", ""))
                break
        with STATE["lock"]:
            STATE["requests"].append({"model": body.get("model"), "system": sys_text, "user": last_user, "tools": bool(body.get("tools"))})
        if last_role == "tool" and "额度已用完" in last_text:
            content = "QUOTA-STOP"
        elif last_role == "tool":
            content = ""
        elif "测试工具预算" in last_user:
            out = json.dumps({"choices": [{"message": {"role": "assistant", "content": None, "tool_calls": [
                {"id": "call-budget-1", "type": "function", "function": {"name": "satori_context", "arguments": "{}"}}
            ]}}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json")
            self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out); return
        elif "群聊里的一张表情包或图片" in sys_text or "这张表情适合用什么短标签" in last_text:
            content = "猫猫歪头"
        elif "这是某个 QQ 用户的头像" in sys_text or "这张头像长什么样" in last_user:
            content = "一只橘猫趴在键盘上"
        elif "群聊记忆整理助手" in sys_text:
            content = "[事] 中午吃了牛肉面\n[梗] 买板送车\n[我] 明天休假\n[人] u1 爱吃面"
        elif "群聊说话风格的归纳助手" in sys_text:
            content = "[风格] 句子短\n[口癖] 好家伙\n[接法] 顺着吐槽"
        elif "0-100" in sys_text or "判定" in sys_text:
            content = "90"
        elif "群管动作" in sys_text and "刷屏禁言" in last_user:
            content = '冷静一下\n{"action":"mute","user_id":"u2","minutes":15,"reason":"刷屏"}'
        elif "群管动作" in sys_text and "恶意刷屏" in last_user:
            content = '别刷了\n{"action":"recall","message_id":"m-rec-1"}'
        elif "表情包（可选" in sys_text and "贴个图" in last_user:
            content = "好嘞 [贴图:猫猫]"
        elif "群友刚才说的是" in sys_text:
            content = "回答：好"
        elif "请以你的身份自然地在群里接一句" in sys_text:
            content = "扫群接话"
        else:
            content = "回答：好"
        out = json.dumps({"choices": [{"message": {"role": "assistant", "content": content}}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)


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
    mock_env = os.environ.copy()
    mock_env["ACUMEN_MOCK_AVATAR"] = f"http://127.0.0.1:{model_port}/cat.png"
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, env=mock_env, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    for feature in ["oai", "ambient"]:
        m = json.loads((ROOT / f"crates/plugins/{feature}/manifest.json").read_text(encoding="utf-8"))
        import platform as pf
        if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
        else:
            m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
        mf = WORK / f"{feature}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{feature}.apkg"
        subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(mf), "--binary", str(BIN / f"acumen-{feature}"), "--out", str(pkg)], cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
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
dev_assets = "{ROOT / 'res/console'}"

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
sticker_max = 8
tools_enabled = true
tool_steps = 2
tool_action_budget = 1
members_enabled = true
member_limit = 4
member_refresh_hours = 12
scan_enabled = true
scan_interval_seconds = 5
reflect_enabled = true
reflect_interval_minutes = 10
reflect_min_fresh = 8
management_auto = true
management_groups = ["g-amb"]
management_actions = ["recall", "mute"]
management_daily = 10

[plugins.ambient.learning]
enabled = true
min_messages = 4
interval_minutes = 5
idle_seconds = 0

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
    env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000", "ACUMEN_AMBIENT_NOW": str(now_ts)})
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=f, stderr=subprocess.STDOUT)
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
        avatar_seen = wait_until(lambda: any("你的头像" in r.get("system", "") and "橘猫" in r.get("system", "") for r in STATE["requests"]), 10)
        ok("ambient.avatar_note_injected", bool(avatar_seen), [r.get("system", "")[-260:] for r in STATE["requests"][-2:]])
        reply_req = next((r for r in reqs if r.get("model") == "reply"), {})
        ok("ambient.peak_keeps_reply_without_swap_reply", bool(reply_req), [r["model"] for r in reqs])
        world = json.loads((root / "data/plugins/ambient/world.json").read_text(encoding="utf-8")) if (root / "data/plugins/ambient/world.json").exists() else {}
        ok("ambient.world_state_persisted", world.get("initialized") and "宁波" in reply_req.get("system", "") and "此刻的状态" in reply_req.get("system", ""), {"world": world, "has_world_prompt": "此刻的状态" in reply_req.get("system", "")})
        # ---- 复盘 / 学习 / 表情库 / 群管 / 定时扫群 ----
        import urllib.request as _url
        def mock_event(payload):
            return http_json(f"http://127.0.0.1:{mock_port}/mock/event", payload)
        def outbox_texts():
            items = http_json(f"http://127.0.0.1:{mock_port}/mock/outbox")[1].get("outbox", [])
            return [m.get("content", "") for m in items]
        state_path = root / "data/plugins/ambient/state.json"
        def ambient_chat():
            if not state_path.exists(): return {}
            chats = json.loads(state_path.read_text(encoding="utf-8")).get("chats") or {}
            return chats.get("g:g-amb") or chats.get("g:g:g-amb") or next(iter(chats.values()), {})

        # 群友头像：发言者的头像也走 oai 视觉描述，缓存进 ambient 状态并注入后续发言提示
        member_saved = wait_until(lambda: any(
            m.get("user") == "u1" and m.get("note") == "一只橘猫趴在键盘上"
            for m in (ambient_chat().get("members") or {}).values()
        ), 15)
        ok("ambient.member_avatar_saved", bool(member_saved), ambient_chat().get("members"))
        avatar_before = sum(1 for x in STATE["requests"] if "这是某个 QQ 用户的头像" in x.get("system", ""))
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 你知道我们头像吗"})
        member_prompt = wait_until(lambda: any("群友头像" in x.get("system", "") and "u1" in x.get("system", "") and "一只橘猫趴在键盘上" in x.get("system", "") for x in STATE["requests"]), 12)
        ok("ambient.member_avatar_injected", bool(member_prompt), [x.get("system", "")[-320:] for x in STATE["requests"][-2:]])
        avatar_after = sum(1 for x in STATE["requests"] if "这是某个 QQ 用户的头像" in x.get("system", ""))
        ok("ambient.member_avatar_cached", avatar_after == avatar_before, {"before": avatar_before, "after": avatar_after})
        oai_avatars = root / "data/plugins/oai/social/avatars.json"
        av = json.loads(oai_avatars.read_text(encoding="utf-8")).get("entries", {}) if oai_avatars.exists() else {}
        ok("ambient.member_avatar_cache_key", any(k.startswith("member:") and k.endswith(":u1") for k in av), list(av.keys()))

        for i in range(8):
            mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": f"牛肉面真香 {i}"})
        reflected = wait_until(lambda: "中午吃了牛肉面" in ambient_chat().get("threads", []), 15)
        ok("ambient.reflect_memory_saved", bool(reflected) and "买板送车" in ambient_chat().get("lore", []), ambient_chat().get("threads"))
        # 复盘记忆注入后续发言提示词
        before_n = len(STATE["requests"])
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 你还记得牛肉面吗"})
        injected = wait_until(lambda: any("中午吃了牛肉面" in x.get("system", "") and "最近聊的事" in x.get("system", "") for x in STATE["requests"][before_n:]), 12)
        ok("ambient.reflect_injected_into_prompt", bool(injected))

        learned = wait_until(lambda: any("好家伙" in e for e in (ambient_chat().get("learn_profile") or {}).get("expressions", [])), 15)
        ok("ambient.learning_profile_saved", bool(learned), ambient_chat().get("learn_profile"))
        before_n = len(STATE["requests"])
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 今天怎么样"})
        learned_used = wait_until(lambda: any("常挂嘴边" in x.get("system", "") and "好家伙" in x.get("system", "") for x in STATE["requests"][before_n:]), 12)
        ok("ambient.learning_injected_into_prompt", bool(learned_used))

        # 表情库：图片自动收藏进宿主共享库，并可按标签贴图（带表情子类型）
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1",
                    "content": f'<img src="http://127.0.0.1:{model_port}/cat.png"/> 猫猫'})
        sticker_dir = root / "data/social/stickers"
        def read_sticker_entries():
            p = sticker_dir / "index.json"
            if not p.exists(): return []
            return json.loads(p.read_text(encoding="utf-8")).get("entries") or []
        sticker_entries = wait_until(lambda: read_sticker_entries() if len(read_sticker_entries()) == 1 else None, 12) or []
        ok("ambient.sticker_saved_shared", bool(sticker_entries) and any(p.suffix == ".png" for p in sticker_dir.glob("*")), sorted(p.name for p in sticker_dir.glob("*")) if sticker_dir.exists() else [])
        sticker_entries = wait_until(lambda: (lambda es: es if len(es) == 1 and es[0].get("label") == "猫猫歪头" and es[0].get("vision_at", 0) > 0 else None)(read_sticker_entries()), 15) or []
        ok("ambient.sticker_auto_vision_label", len(sticker_entries) == 1 and sticker_entries[0].get("label") == "猫猫歪头" and sticker_entries[0].get("label_auto") is True and sticker_entries[0].get("source") == "ambient", sticker_entries)
        sticker_id = sticker_entries[0].get("id") if sticker_entries else 0
        before_out = len(outbox_texts())
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": f"/搭话 贴个图 #{sticker_id}"})
        sticker_sent = wait_until(lambda: any('sub-type="1"' in t and "<img" in t for t in outbox_texts()[before_out:]), 12)
        ok("ambient.sticker_sent_with_reply", bool(sticker_sent), outbox_texts()[before_out:])
        shared_after = json.loads((sticker_dir / "index.json").read_text(encoding="utf-8")).get("entries", [])
        ok("ambient.sticker_use_counted", bool(shared_after) and shared_after[0].get("uses", 0) >= 1, shared_after)

        # 群管动作：白名单群 + 模型 JSON 指令 → 撤回 / 禁言
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u2", "message_id": "m-rec-1", "text": "/搭话 恶意刷屏"})
        recalled = wait_until(lambda: "m-rec-1" in (http_json(f"http://127.0.0.1:{mock_port}/mock/actions")[1].get("deleted") or []), 12)
        ok("ambient.management_recall", bool(recalled), http_json(f"http://127.0.0.1:{mock_port}/mock/actions")[1])
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u2", "message_id": "m-mute-1", "text": "/搭话 刷屏禁言"})
        muted = wait_until(lambda: any(m.get("user_id") == "u2" and m.get("duration") == 900000 for m in (http_json(f"http://127.0.0.1:{mock_port}/mock/actions")[1].get("muted") or [])), 12)
        ok("ambient.management_mute", bool(muted), http_json(f"http://127.0.0.1:{mock_port}/mock/actions")[1])
        actions = http_json(f"http://127.0.0.1:{mock_port}/mock/actions")[1]
        ok("ambient.management_excluded_default_actions", "m-rec-1" in actions.get("deleted", []) and any(m.get("user_id") == "u2" for m in actions.get("muted", [])))

        # 定时扫群：schedule tick → 后台 gate → 补一句
        prev_scan = ambient_chat().get("last_scan", 0)
        scan_ran = wait_until(lambda: ambient_chat().get("last_scan", 0) > prev_scan, 15)
        ok("ambient.scan_tick_scheduled", bool(scan_ran), ambient_chat().get("last_scan"))
        before_out = len(outbox_texts())
        scan_sent = wait_until(lambda: len(outbox_texts()) > before_out, 12)
        log_text = (root / "logs/plugin-ambient.log").read_text(encoding="utf-8", errors="replace") if (root / "logs/plugin-ambient.log").exists() else ""
        ok("ambient.scan_job_ran_and_replied", bool(scan_sent) and "扫群判定分数" in log_text, outbox_texts()[-4:])

        # 工具动作预算：工具调用后即使这一轮没开口也要落盘，额度用完后第二次不再执行只回退文字
        budget_before = int(ambient_chat().get("tool_actions_count") or 0)
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 测试工具预算"})
        budget_persisted = wait_until(lambda: int(ambient_chat().get("tool_actions_count") or 0) >= 1, 15)
        ok("ambient.tool_budget_persisted_without_reply", bool(budget_persisted) and int(ambient_chat().get("tool_actions_count") or 0) == budget_before + 1, ambient_chat().get("tool_actions_count"))
        budget_day = ambient_chat().get("tool_actions_day", "")
        before_out = len(outbox_texts())
        mock_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 再次测试工具预算"})
        quota_reply = wait_until(lambda: any("QUOTA-STOP" in t for t in outbox_texts()[before_out:]), 15)
        ok("ambient.tool_budget_blocks_after_persist", bool(quota_reply) and int(ambient_chat().get("tool_actions_count") or 0) == budget_before + 1 and ambient_chat().get("tool_actions_day") == budget_day, outbox_texts()[before_out:])

        # 面板：返回表情库 / 复盘记忆 / 学习画像 / 管理记录
        token = (root / "state/console-token").read_text().strip()
        try:
            with _url.urlopen(_url.Request(f"http://127.0.0.1:{console_port}/api/plugins/ambient/panel/ambient_console?t={token}"), timeout=10) as resp:
                panel_text = resp.read().decode("utf-8", "replace")
            panel_obj = json.loads(panel_text)
            panel_data = panel_obj.get("data", panel_obj)
            ok("ambient.panel_exposes_memory_stickers_learning",
               len(panel_data.get("stickers", [])) >= 1
               and any(c.get("threads") for c in panel_data.get("chats", []))
               and any((c.get("learn_profile") or {}).get("expressions") for c in panel_data.get("chats", []))
               and any(any(m.get("user") == "u1" and m.get("note") == "一只橘猫趴在键盘上" for m in (c.get("members") or [])) for c in panel_data.get("chats", [])),
               {"stickers": len(panel_data.get("stickers", [])), "chats": len(panel_data.get("chats", []))})
        except Exception as err:
            ok("ambient.panel_exposes_memory_stickers_learning", False, repr(err)[:200])

    finally:
        out = ROOT / "docs/ambient-results.json"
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
