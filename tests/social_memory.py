#!/usr/bin/env python3
"""共享群聊记忆验收：宿主共享表情库（控制台 API / ambient 收藏与贴图 / OAI sticker 工具）、头像视觉描述与缓存、旧表情迁移。"""
import base64, json, os, platform as pf, shutil, signal, socket, struct, subprocess, threading, time, urllib.error, urllib.parse, urllib.request, zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-social"
RESULTS = []
PROCS = []
STATE = {"requests": [], "lock": threading.Lock(), "rename_id": 0, "pick_id": 0}

def make_png(r, g, b):
    raw = b"\x00" + bytes([r, g, b])
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

PNG_1X1 = make_png(10, 10, 10)
PNG_ORANGE = make_png(255, 140, 0)
PNG_CAT = make_png(0, 200, 100)
PNG_AVATAR = make_png(0, 100, 200)
GIF_1X1 = base64.b64decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7")
UI_UPLOAD_PNG = make_png(250, 10, 200)

def make_png_icon(fg, size=72):
    rows = []
    for y in range(size):
        row = bytearray([0])
        for x in range(size):
            dx, dy = x - size / 2 + 0.5, y - size / 2 + 0.5
            r2 = dx * dx + dy * dy
            px = (0, 0, 0, 0)
            if r2 <= (size * 0.44) ** 2:
                px = (fg[0], fg[1], fg[2], 255)
                eye = ((x - 25) ** 2 + (y - 27) ** 2 <= 16) or ((x - 47) ** 2 + (y - 27) ** 2 <= 16)
                smile = (abs(abs(dx) - 7) <= 1.5 and 40 <= y <= 47 and abs(dx) <= 11) or (abs(dy - 10) <= 2 and abs(dx) <= 12)
                if eye or smile: px = (32, 34, 40, 255)
            row += bytes(px)
        rows.append(bytes(row))
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(b"".join(rows))) + chunk(b"IEND", b"")


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:700]) if detail else ""), flush=True)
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
        text = r.read().decode()
        try: return r.status, json.loads(text)
        except Exception: return r.status, text


def http_raw(url, data=None, method="GET", headers=None, timeout=15):
    req = urllib.request.Request(url, data=data, headers=headers or {}, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, r.read(), dict(r.headers)
    except urllib.error.HTTPError as e:
        return e.code, e.read(), dict(e.headers)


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


def host_platform():
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(pf.machine().lower(), pf.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def staged_manifest(src, dest):
    m = json.loads(Path(src).read_text(encoding="utf-8"))
    m["platform"] = host_platform()
    Path(dest).write_text(json.dumps(m, ensure_ascii=False, indent=2), encoding="utf-8")
    return Path(dest)


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args): pass

    def do_GET(self):
        if self.path.startswith("/cat.png") or self.path.startswith("/avatar.png"):
            data = PNG_AVATAR if self.path.startswith("/avatar.png") else PNG_CAT
            self.send_response(200); self.send_header("content-type", "image/png"); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data)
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
            STATE["requests"].append({"sys": sys_text[:8000], "last_role": last_role, "last_text": last_text[:4000], "tools": bool(body.get("tools")), "model": body.get("model")})

        def plain(text):
            out = json.dumps({"choices": [{"message": {"role": "assistant", "content": text}}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)
        def tool_call(name, args):
            msg = {"role": "assistant", "content": None, "tool_calls": [{"id": "call_" + str(len(messages)), "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}
            out = json.dumps({"choices": [{"message": msg}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(out))); self.end_headers(); self.wfile.write(out)

        if "这是某个 QQ 用户的头像" in sys_text or "这张头像长什么样" in last_text:
            plain("一只橘猫趴在键盘上"); return
        if "群聊记忆整理助手" in sys_text:
            plain("[事] 在聊猫\n[梗] 买板送车\n[我] 明天休假\n[人] u1 爱吃面"); return
        if "群聊说话风格的归纳助手" in sys_text:
            plain("[风格] 句子短\n[口癖] 好家伙\n[接法] 顺着吐槽"); return
        if "0-100" in sys_text or "判定" in sys_text:
            plain("78"); return
        if "请以你的身份自然地在群里接一句" in sys_text or "有人叫了你" in sys_text or "群友刚才说的是" in sys_text or "群友在提问" in sys_text:
            if "关键词" in last_text:
                plain("好嘞 [贴图:猫猫]")
            elif "贴图" in last_text:
                id_ = STATE["pick_id"]
                plain(f"好嘞 [贴图:#{id_}]" if id_ else "好嘞 [贴图:猫猫]")
            elif "贴个橘猫" in last_text:
                plain("猫咪来啦 [贴图:橘猫]")
            else:
                plain("收到啦")
            return
        if last_role == "tool":
            if "stickers" in last_text and "label" in last_text: plain("LIST-OK")
            elif '"action":"save"' in last_text or '"action": "save"' in last_text or "duplicate" in last_text: plain("SAVE-OK")
            elif '"action":"send"' in last_text or '"action": "send"' in last_text or '"ids"' in last_text: plain("SEND-OK")
            elif "note" in last_text or "新标签" in last_text: plain("NOTE-OK")
            elif '"action":"send"' in last_text: plain("ACT-OK")
            elif "conversation" in last_text or "recent" in last_text: plain("CTX-OK")
            else: plain("TOOL-OK:" + last_text[:80])
            return
        u = last_text
        if "列表情" in u: tool_call("sticker", {"action": "list"})
        elif "贴个橘猫" in u: tool_call("sticker", {"action": "send", "keyword": "橘猫"})
        elif "贴关键字" in u: tool_call("sticker", {"action": "send", "keyword": "橘猫"})
        elif "偷表情" in u: tool_call("sticker", {"action": "save", "message_id": "m-img-oai", "index": 0, "note": "猫猫捂脸"})
        elif "改名实验" in u: tool_call("sticker", {"action": "note", "id": STATE["rename_id"], "label": "改名后的猫"})
        elif "贴指定" in u: tool_call("satori_action", {"request": {"action": "send", "parts": [{"type": "sticker", "id": STATE["pick_id"]}]}})
        else: plain("PLAIN-OK")


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-oai", "acumen-ambient", "acumen-mock-satori"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    model_port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", model_port), ModelHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("model", server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock_env = os.environ.copy()
    mock_env["ACUMEN_MOCK_AVATAR"] = f"http://127.0.0.1:{model_port}/avatar.png"
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, env=mock_env, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    # 预置旧版 ambient 本地表情，验证后台迁移到共享库
    legacy_dir = root / "data/plugins/ambient/stickers"; legacy_dir.mkdir(parents=True)
    (legacy_dir / "legacy.png").write_bytes(PNG_1X1)
    (root / "data/plugins/ambient/state.json").write_text(json.dumps({"chats": {}, "stickers": [{"file": "legacy.png", "name": "legacy.png", "mime": "image/png", "hint": "旧表情", "added_at": 1, "last_used": 0}]}, ensure_ascii=False), encoding="utf-8")
    for feature in ["oai", "ambient"]:
        mf = staged_manifest(ROOT / f"crates/plugins/{feature}/manifest.json", WORK / f"{feature}.json")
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
admins = ["u-admin"]
agent_default_model = "local/gate"
agent_default_thinking = "off"

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-local"

[plugins.ambient]
enabled = true
groups = ["g-amb"]
private = false
gate_model = "local/gate"
reply_model = "local/reply"
gate_fast = true
thinking = "off"
score_threshold = 55
cooldown_seconds = 0
max_per_hour = 100
sticker_max = 12
identity_enabled = true
images_enabled = true
image_limit = 2
reflect_enabled = false
learning_enabled = false
scan_enabled = false
tools_enabled = false
management_auto = false
""", encoding="utf-8")
    log_path = WORK / "host.log"
    log_f = open(log_path, "wb")
    env = os.environ.copy()
    env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000"})
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=log_f, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, log_f))
    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 25), "console not ready"
        token = (root / "state/console-token").read_text().strip()
        base = f"http://127.0.0.1:{console_port}"
        api = lambda path: f"{base}{path}{'&' if '?' in path else '?'}t={token}"
        state = lambda: http_json(api("/api/state"))[1]
        assert wait_until(lambda: state().get("satori", {}).get("connections") and all(c.get("events_live") for c in state()["satori"]["connections"]), 25), "satori not live"

        def stickers():
            return http_json(api("/api/social/stickers"))[1]

        def send_event(payload):
            return http_json(f"http://127.0.0.1:{mock_port}/mock/event", payload)

        def outbox(channel):
            _, data = http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={channel}")
            return [m.get("content", "") for m in data.get("outbox", [])]

        # ---- 1. 旧表情后台迁移进共享库 ----
        migrated = wait_until(lambda: any(s.get("label") == "旧表情" and s.get("source") == "ambient" for s in stickers().get("stickers", [])), 15)
        ok("social.legacy_migrated", bool(migrated), stickers())
        ok("social.legacy_file_cleaned", not (legacy_dir / "legacy.png").exists())

        # ---- 2. 控制台 API：鉴权 / 上传 / 去重 / 缩略图 / 重命名 / 非图片 ----
        code, _, _ = http_raw(f"{base}/api/social/stickers")
        ok("social.api_requires_auth", code == 401, code)
        code, body, _ = http_raw(api("/api/social/stickers?name=" + urllib.parse.quote("橘猫.png") + "&label=" + urllib.parse.quote("橘猫")), data=PNG_ORANGE, method="POST", headers={"content-type": "image/png"})
        up = json.loads(body.decode()) if code == 200 else {}
        orange_id = up.get("sticker", {}).get("id")
        ok("social.console_upload", code == 200 and orange_id and up.get("sticker", {}).get("label") == "橘猫" and up.get("duplicate") is False, up)
        code, body, _ = http_raw(api("/api/social/stickers?name=again.png&label=dup"), data=PNG_ORANGE, method="POST", headers={"content-type": "image/png"})
        dup = json.loads(body.decode()) if code == 200 else {}
        ok("social.console_upload_dedup", code == 200 and dup.get("duplicate") is True and dup.get("sticker", {}).get("id") == orange_id and dup.get("sticker", {}).get("label") == "橘猫", dup)
        code, body, _ = http_raw(api("/api/social/stickers?name=bad.png"), data=b"not an image", method="POST", headers={"content-type": "image/png"})
        ok("social.console_rejects_junk", code == 400, (code, body[:120]))
        code, body, hdr = http_raw(api(f"/api/social/stickers/{orange_id}/image"))
        ok("social.image_original", code == 200 and body == PNG_ORANGE and "image/png" in hdr.get("Content-Type", hdr.get("content-type", "")), (code, len(body)))
        code, body, hdr = http_raw(api(f"/api/social/stickers/{orange_id}/image?w=320"))
        ok("social.image_thumb", code == 200 and body[:8] == b"\x89PNG\r\n\x1a\n" and "image/png" in hdr.get("Content-Type", hdr.get("content-type", "")), (code, body[:8]))
        code, body, _ = http_raw(api("/api/social/stickers/" + str(orange_id)), data=json.dumps({"label": "  橘猫 打盹  "}).encode(), method="PATCH", headers={"content-type": "application/json"})
        renamed = json.loads(body.decode()) if code == 200 else {}
        ok("social.console_rename", code == 200 and renamed.get("sticker", {}).get("label") == "橘猫 打盹", renamed)
        code, body, _ = http_raw(api(f"/api/social/stickers?name=anim.gif&label=" + urllib.parse.quote("动图")), data=GIF_1X1, method="POST", headers={"content-type": "image/gif"})
        gif_up = json.loads(body.decode()) if code == 200 else {}
        ok("social.gif_kept", code == 200 and gif_up.get("sticker", {}).get("mime") == "image/gif" and gif_up.get("sticker", {}).get("ext") == "gif", gif_up)

        # ---- 3. Ambient：收藏进共享库、头像视觉描述与缓存、按编号/关键词贴图 ----
        send_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "message_id": "amb-img-1", "content": f'<img src="http://127.0.0.1:{model_port}/cat.png"/> 猫猫点头'})
        cat_entry = wait_until(lambda: next((s for s in stickers().get("stickers", []) if s.get("label") == "猫猫点头"), None), 15)
        ok("social.ambient_steals_to_shared", bool(cat_entry) and cat_entry.get("source") == "ambient" and cat_entry.get("group") == "g-amb", cat_entry or stickers())
        cat_id = cat_entry.get("id")
        before_out = len(outbox("g-amb"))
        STATE["pick_id"] = orange_id
        send_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 贴图给我看"})
        sent = wait_until(lambda: any('sub-type="1"' in t and "<img" in t for t in outbox("g-amb")[before_out:]), 15)
        ok("social.ambient_posts_shared_sticker", bool(sent), outbox("g-amb")[before_out:])
        after = stickers().get("stickers", [])
        used = next((s for s in after if s.get("id") == orange_id), {})
        ok("social.ambient_counts_use", used.get("uses", 0) >= 1 and used.get("last_used", 0) > 0, used)
        with STATE["lock"]:
            reqs = list(STATE["requests"])
        reply_reqs = [r for r in reqs if "请以你的身份自然地在群里接一句" in r["sys"]]
        ok("social.ambient_avatar_injected", bool(reply_reqs) and "你的头像" in reply_reqs[0]["sys"] and "橘猫" in reply_reqs[0]["sys"], reply_reqs[0]["sys"][-320:] if reply_reqs else "no reply")
        ok("social.ambient_sticker_prompt_lists_shared", bool(reply_reqs) and "共享表情库" not in reply_reqs[0]["sys"] and "表情包（可选" in reply_reqs[0]["sys"] and "橘猫" in reply_reqs[0]["sys"], "ok")
        # 第二次发言不重新调用视觉模型（头像描述缓存）
        avatar_calls_1 = sum(1 for r in reqs if "这是某个 QQ 用户的头像" in r["sys"])
        before_n = len(reqs)
        before_out = len(outbox("g-amb"))
        send_event({"group_id": "g-amb", "channel_id": "g-amb", "user_id": "u1", "text": "/搭话 用关键词贴一张"})
        got_kw = wait_until(lambda: any('sub-type="1"' in t and 'name="猫猫点头.png"' in t for t in outbox("g-amb")[before_out:]), 15)
        ok("social.ambient_keyword_pick", bool(got_kw), outbox("g-amb")[before_out:])
        with STATE["lock"]:
            new_reqs = STATE["requests"][before_n:]
        avatar_calls = sum(1 for r in STATE["requests"] if "这是某个 QQ 用户的头像" in r["sys"])
        ok("social.avatar_cache_single_vision_call", avatar_calls == avatar_calls_1 == 1, {"before": avatar_calls_1, "after": avatar_calls})

        # ---- 4. OAI：共享表情库提示、头像注入、sticker 工具与 satori_action 表情部件 ----
        # 预置一条带图消息供贴图偷图
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u2", "message_id": "m-img-oai", "content": f'<img src="http://127.0.0.1:{model_port}/cat.png"/> 群里好图'})
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "##助手 (测试) local/gate"})
        ok("social.oai_room_created", bool(wait_until(lambda: any("已创建房间" in t for t in outbox("g-oai")), 12)), outbox("g-oai")[-3:])
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "助手? full"})
        ok("social.oai_room_full", bool(wait_until(lambda: any("工具档位已设为：full" in t for t in outbox("g-oai")), 10)))
        with STATE["lock"]: before_room_reqs = len(STATE["requests"])
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "助手 列表情"})
        ok("social.oai_sticker_list_tool", bool(wait_until(lambda: any(t == "LIST-OK" for t in outbox("g-oai")), 15)), outbox("g-oai")[-4:])
        with STATE["lock"]:
            room_reqs = STATE["requests"][before_room_reqs:]
        sys0 = next((r["sys"] for r in room_reqs if r["sys"]), "")
        ok("social.oai_prompt_stickers_and_avatar", "共享表情库" in sys0 and "共享表情库" in sys0 and "橘猫" in sys0 and "你的头像" in sys0 and "一只橘猫" in sys0, sys0[-520:])
        before_out = len(outbox("g-oai"))
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "助手 贴个橘猫"})
        ok("social.oai_sticker_send_tool", bool(wait_until(lambda: any('sub-type="1"' in t and "<img" in t for t in outbox("g-oai")[before_out:]) and any(t == "SEND-OK" for t in outbox("g-oai")), 18)), outbox("g-oai")[-5:])
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "助手 偷表情"})
        saved_entry = wait_until(lambda: next((s for s in stickers().get("stickers", []) if s.get("label") == "猫猫捂脸"), None), 18)
        save_reply = wait_until(lambda: any(t == "SAVE-OK" for t in outbox("g-oai")), 10) if saved_entry else False
        ok("social.oai_sticker_save_tool", bool(saved_entry) and bool(save_reply), (saved_entry, outbox("g-oai")[-4:]))
        saved_id = saved_entry.get("id") if saved_entry else 0
        STATE["rename_id"] = saved_id
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "助手 改名实验"})
        ok("social.oai_sticker_note_tool", bool(wait_until(lambda: any(s.get("id") == saved_id and s.get("label") == "改名后的猫" for s in stickers().get("stickers", [])), 15)), stickers())
        before_out = len(outbox("g-oai"))
        STATE["pick_id"] = saved_id
        send_event({"group_id": "g-oai", "channel_id": "g-oai", "user_id": "u-admin", "text": "助手 贴指定"})
        ok("social.oai_satori_action_sticker_part", bool(wait_until(lambda: any('sub-type="1"' in t and "<img" in t for t in outbox("g-oai")[before_out:]), 18)), outbox("g-oai")[-5:])
        with STATE["lock"]:
            total_avatar_calls = sum(1 for r in STATE["requests"] if "这是某个 QQ 用户的头像" in r["sys"])
        ok("social.oai_shares_avatar_cache", total_avatar_calls == 1, total_avatar_calls)

        # ---- 4b. 控制台界面真实浏览器验收（表情墙/详情/搜索/上传/删除） ----
        seed_icons = [("猫猫笑", (255, 160, 60)), ("无语凝噎", (120, 130, 150)), ("点赞", (60, 150, 220)), ("痛哭", (80, 180, 200)), ("摸鱼", (90, 170, 120)), ("震惊", (230, 200, 70)), ("晚安", (90, 100, 180)), ("打Call", (230, 110, 140))]
        for label, color in seed_icons:
            code, body, _ = http_raw(api("/api/social/stickers?name=" + urllib.parse.quote(label + ".png") + "&label=" + urllib.parse.quote(label)), data=make_png_icon(color), method="POST", headers={"content-type": "image/png"})
            if code != 200: raise AssertionError(f"seed icon failed {label}: {code} {body[:120]}")
        ok("social.seed_ui_icons", len(stickers().get("stickers", [])) >= 11, len(stickers().get("stickers", [])))
        node = shutil.which("node")
        chrome = os.environ.get("CHROME", "/data/data/com.termux/files/usr/bin/chromium-browser")
        if node and Path(chrome).exists():
            ui_json = WORK / "ui-social.json"
            ui_env = os.environ.copy(); ui_env["UI_UPLOAD_B64"] = base64.b64encode(UI_UPLOAD_PNG).decode()
            ui = subprocess.run([node, str(ROOT / "scripts/ui_social_e2e.mjs"), f"{base}/?t={token}", str(ROOT / "docs/screenshots"), str(ui_json)], cwd=ROOT, env=ui_env, capture_output=True, text=True, timeout=120)
            data = json.loads(ui_json.read_text(encoding="utf-8")) if ui_json.exists() else {"ok": False, "results": {}}
            for name, item in (data.get("results") or {}).items():
                RESULTS.append({"name": "ui." + name, "ok": bool(item.get("ok")), "detail": str(item.get("detail", ""))[:600]})
            ok("social.ui_e2e_all", ui.returncode == 0 and data.get("ok") and len(data.get("results", {})) >= 9, {"rc": ui.returncode, "out": ui.stdout[-1600:], "err": ui.stderr[-800:], "results": {k: v.get("ok") for k, v in (data.get("results") or {}).items()}})
        else:
            print("SKIP social.ui_e2e (node/chromium unavailable)")

        # ---- 5. 面板与删除闭环 ----
        _, panel = http_json(api("/api/plugins/ambient/panel/ambient_console"))
        pdata = panel.get("data", {})
        ok("social.ambient_panel_shared", len(pdata.get("stickers", [])) >= 4 and any(c.get("avatar_note") == "一只橘猫趴在键盘上" for c in pdata.get("chats", [])), {"stickers": len(pdata.get("stickers", [])), "chats": [c.get("avatar_note") for c in pdata.get("chats", [])]})
        # 旧面板删除动作走共享库
        code, act = http_json(api("/api/plugins/ambient/panel/ambient_console/action/sticker_delete"), {"params": {"id": saved_id}, "confirm": "删除表情"})
        ok("social.panel_delete_shared", code == 200 and not any(s.get("id") == saved_id for s in stickers().get("stickers", [])), (code, act))
        # 控制台删除
        code, body, _ = http_raw(api(f"/api/social/stickers/{orange_id}"), method="DELETE")
        ok("social.console_delete", code == 200 and json.loads(body.decode()).get("deleted") is True and not any(s.get("id") == orange_id for s in stickers().get("stickers", [])), (code, body[:100]))
        code, _, _ = http_raw(api(f"/api/social/stickers/{orange_id}/image"))
        ok("social.deleted_image_404", code == 404, code)
        # 状态页/日志无 worker 错误
        st = state()
        ok("social.no_worker_errors", not st.get("worker_errors"), st.get("worker_errors"))
    finally:
        for name, proc, f in reversed(PROCS):
            try:
                if name == "model": proc.shutdown(); proc.server_close()
                elif proc.poll() is None:
                    proc.send_signal(signal.SIGTERM)
                    try: proc.wait(timeout=6)
                    except Exception: proc.kill()
            except Exception: pass
            try:
                if f: f.close()
            except Exception: pass
    out_path = ROOT / "docs" / "social-memory-results.json"
    out_path.write_text(json.dumps({"ok": all(r["ok"] for r in RESULTS), "count": len(RESULTS), "results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"WROTE {out_path}")


if __name__ == "__main__":
    main()
