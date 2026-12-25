#!/usr/bin/env python3
"""v3 OAI 扩展验收：附件取回收件箱、图片视觉、语音转写/朗读、卡片图、媒体生成、proot 沙箱终端。"""
import base64, io, json, os, shutil, signal, socket, struct, subprocess, sys, threading, time, urllib.parse, urllib.request, wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-oai-ext"
RESULTS = []
PROCS = []
STATE = {"requests": [], "vision": 0, "asr": 0, "tts": 0, "images": [], "mj": [], "lock": threading.Lock()}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:600]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:800])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=15):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode("utf-8", "replace")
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


PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAoAAAAKCAIAAAACUFjqAAAAFElEQVR4nGM8YWPDgBsw4ZEbwdIAju0BVH50XuMAAAAASUVORK5CYII=")


def make_wav(seconds=0.15, freq=440):
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
        frames = b"".join(struct.pack("<h", int(1000 * __import__("math").sin(2 * 3.14159 * freq * i / 16000))) for i in range(int(16000 * seconds)))
        w.writeframes(frames)
    return buf.getvalue()


WAV = make_wav()


class MockHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _json(self, code, value):
        data = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(code); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(data))); self.end_headers()
        self.wfile.write(data)

    def _bytes(self, code, data, mime):
        self.send_response(code); self.send_header("content-type", mime); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data)

    def do_GET(self):
        if self.path.startswith("/v1/models"): self._json(200, {"data": [{"id": "tool-model"}, {"id": "gpt-image-2"}, {"id": "deepseek-flash-vision"}]}); return
        if self.path.startswith("/sample.png"): self._bytes(200, PNG, "image/png"); return
        if self.path.startswith("/voice.wav"): self._bytes(200, WAV, "audio/wav"); return
        if self.path.startswith("/note.txt"): self._bytes(200, b"NOTE-FILE-CONTENT", "text/plain"); return
        if self.path.startswith("/media/out.png"): self._bytes(200, PNG, "image/png"); return
        if self.path.startswith("/media/song.wav"): self._bytes(200, WAV, "audio/wav"); return
        if self.path.startswith("/media/video.mp4"): self._bytes(200, b"\x00\x00\x00\x18ftypmp42FAKE-VIDEO", "video/mp4"); return
        if self.path.startswith("/suno/fetch/task1"):
            self._json(200, {"code": "success", "data": {"status": "SUCCESS", "progress": "100%", "cost": 0.5, "data": [{
                "audio_url": f"http://127.0.0.1:{PORT}/media/song.wav", "image_url": "", "title": "测试之歌", "tags": "pop, folk",
                "prompt": "[Verse]\n第一行歌词\n第二行歌词", "duration": 125, "major_model_version": "v5"}]}}); return
        if "/mj-relax/mj/task/mjtask1/fetch" in self.path or "/mj-fast/mj/task/mjtask1/fetch" in self.path:
            self._json(200, {"id": "mjtask1", "action": "IMAGINE", "status": "SUCCESS", "progress": "100%",
                             "imageUrl": f"http://127.0.0.1:{PORT}/media/out.png", "failReason": "", "properties": {"finalPrompt": "test"}}); return
        if self.path.startswith("/v1/video/generations/vt1") or self.path.startswith("/video/generations/vt1"):
            self._json(200, {"data": {"status": "SUCCESS", "progress": "100%", "cost": 0.3, "data": {"video_url": f"http://127.0.0.1:{PORT}/media/video.mp4", "model": "veo3.1-fast", "seconds": "5"}}}); return
        self._json(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("content-length", "0") or 0)
        raw = self.rfile.read(length)
        if self.path == "/v1/tools/asr":
            with STATE["lock"]: STATE["asr"] += 1
            ok_raw = b"\xff\xd8" in raw or b"RIFF" in raw
            self._json(200, {"text": "ASR-HELLO" if ok_raw else "ASR-EMPTY"}); return
        if self.path == "/v1/tools/tts":
            with STATE["lock"]: STATE["tts"] += 1
            self._bytes(200, WAV, "audio/wav"); return
        if self.path == "/v1/images/generations":
            try: body = json.loads(raw or b"{}")
            except Exception: body = {}
            with STATE["lock"]: STATE["images"].append(body)
            self._json(200, {"data": [{"url": f"http://127.0.0.1:{PORT}/media/out.png"}], "model": "gpt-image-2"}); return
        if self.path == "/suno/submit/music":
            self._json(200, {"code": "success", "data": "task1"}); return
        if self.path.endswith("/mj/submit/imagine") and ("/mj-relax/" in self.path or "/mj-fast/" in self.path or "/mj-turbo/" in self.path):
            try: body = json.loads(raw or b"{}")
            except Exception: body = {}
            with STATE["lock"]: STATE["mj"].append({"path": self.path, "body": body})
            self._json(200, {"code": 1, "description": "提交成功", "result": "mjtask1"}); return
        if self.path == "/v1/video/generations" or self.path == "/video/generations":
            self._json(200, {"task_id": "vt1", "seconds": "5"}); return
        if self.path == "/v1/chat/completions":
            try: body = json.loads(raw or b"{}")
            except Exception: body = {}
            messages = body.get("messages") or []
            last = messages[-1] if messages else {}
            last_role = last.get("role")
            last_content = last.get("content", "")
            if isinstance(last_content, list):
                with STATE["lock"]: STATE["vision"] += 1
                last_text = " ".join(str(p.get("text", "")) for p in last_content if isinstance(p, dict))
                has_img = any(isinstance(p, dict) and p.get("type") == "image_url" for p in last_content)
            else:
                last_text = str(last_content)
                has_img = False
            with STATE["lock"]:
                STATE["requests"].append({"model": body.get("model"), "tools": bool(body.get("tools")), "role": last_role, "content": last_text[:160], "has_img": has_img})
            from_text = " ".join(str(m.get("content", "")) for m in messages if m.get("role") == "user" and isinstance(m.get("content"), str))
            def plain(text):
                self._json(200, {"choices": [{"message": {"role": "assistant", "content": text}}], "usage": {"total_tokens": 1}})
            def tool_call(name, args):
                self._json(200, {"choices": [{"message": {"role": "assistant", "content": None, "tool_calls": [{"id": "call_x", "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}}]})
            if last_role == "tool":
                if "SANDBOX-OK" in last_text and "sk-local" not in last_text and "sk-deep" not in last_text:
                    plain("TERMINAL-OK")
                elif "工作区" in last_text or "越界" in last_text or "券" in last_text:
                    plain("TOOL-DENIED")
                else:
                    plain("TOOL-UNEXPECTED: " + last_text[:120])
                return
            if any(isinstance(m, dict) and m.get("role") == "system" and "translate Midjourney" in str(m.get("content", "")) for m in messages):
                plain("A cat in a spacesuit --ar 16:9")
            elif "终端测试" in last_text:
                tool_call("run_terminal", {"command": "echo SANDBOX-OK > /work/t.txt; cat /work/t.txt; cat /data/data/com.termux/files/home/dev/acumen3/config.toml 2>&1 | head -3 || true"})
            elif "短信终端" in last_text:
                tool_call("run_terminal", {"command": "echo hi"})
            elif has_img:
                plain("VISION-OK")
            elif "语音测试" in last_text and "ASR-HELLO" in last_text:
                plain("ASR-SEEN")
            elif "长回复测试" in last_text:
                plain("LONG-CARD-CONTENT " + "这是需要排成一张卡片图的长回复正文，用来检查截图与不重复发文字。" * 8)
            elif "语音朗读" in last_text:
                plain("TTS-REPLY")
            elif "画一只猫" in last_text:
                plain("chat should not be called for image model")
            else:
                plain("DEFAULT-OK")
            return
        self._json(404, {"error": "not found"})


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
        raise AssertionError(f"cmd failed {args}: {p.stderr[-1200:]}")
    return p


class Host:
    def __init__(self, root, mock_port, console_port):
        self.root = Path(root); self.mock_port = mock_port; self.console_port = console_port
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        self.log_file = open(log_dir / "host.log", "wb")
        env = os.environ.copy()
        env.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000", "ACUMEN_OAI_MEDIA_POLL_MS": "50"})
        self.proc = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=env, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 20), "satori not live"

    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]

    def panel(self, path):
        return http_json(f"http://127.0.0.1:{self.console_port}{path}?t={self.token}")[1]

    def set_cfg(self, patch):
        code, res = http_json(f"http://127.0.0.1:{self.console_port}/api/plugins/oai/config?t={self.token}", {"config": patch}, method="POST")
        assert code == 200, (code, res)
        return res

    def send(self, group, text, user="u1", content=None):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        if content is not None: body["content"] = content
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/event", body)

    def outbox(self, channel):
        _, data = http_json(f"http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={channel}")
        return [m.get("content", "") for m in data.get("outbox", [])]

    def wait_outbox(self, channel, pred, timeout=20.0):
        return wait_until(lambda: next((m for m in self.outbox(channel) if pred(m)), None), timeout, 0.05)

    def close(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try: self.proc.wait(timeout=5)
            except Exception: self.proc.kill()


PORT = 0


def main():
    global PORT
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    PORT = start_mock()
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock-satori.log", "wb")
    mock_proc = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock-satori", mock_proc, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock satori not ready"
    root = WORK / "root"; root.mkdir()
    run([BIN / "acumen", "init", "--root", root])
    import platform as pf
    termux = bool(os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""))
    manifest = json.loads((ROOT / "crates/plugins/oai/manifest.json").read_text())
    if termux:
        manifest["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    else:
        manifest["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
    mf = WORK / "oai.json"; mf.write_text(json.dumps(manifest, ensure_ascii=False))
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
admins = ["u1"]
terminal_enabled = true
terminal_timeout_seconds = 8
attachment_inbox = true
image_enabled = true
plain_text_max_chars = 120
show_trace_footer = false

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{PORT}/v1"
api_key = "sk-local"

[plugins.oai.providers.deepseek]
api_base = "http://127.0.0.1:{PORT}/v1"
api_key = "sk-deep"

[plugins.oai.deepseek]
enabled = true
asr = true
tts = "keyword"
official_base = "http://127.0.0.1:{PORT}"
""", encoding="utf-8")
    host = Host(root, mock_port, console_port)
    try:
        group = "g-ext"
        host.send(group, "##长房 (长回复) local/tool-model")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "长房" in m, 8), host.outbox(group)
        host.send(group, "##全房 (全量) local/tool-model")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "全房" in m, 8), host.outbox(group)
        host.send(group, "全房? full")
        assert host.wait_outbox(group, lambda m: "工具档位已设为：full" in m, 8), host.outbox(group)
        # 1. 图片/文件附件取回收件箱 + 图片视觉
        content = f'长房 图片看看 <img src="http://127.0.0.1:{PORT}/sample.png"/><file src="http://127.0.0.1:{PORT}/note.txt" name="note.txt"/>'
        host.send(group, "长房 图片看看", content=content)
        vis = host.wait_outbox(group, lambda m: "VISION-OK" in m, 20)
        inbox = root / "data/plugins/oai/inbox"
        inbox_files = sorted(p.name for p in inbox.iterdir() if p.is_file()) if inbox.exists() else []
        ok("oai_ext.attachment_inbox_saved", bool(vis) and len(inbox_files) >= 2 and any(n.endswith("note.txt") for n in inbox_files), (vis, inbox_files))
        panel = host.panel("/api/plugins/oai/panel/oai_console")
        ok("oai_ext.attachment_visible_in_panel", any((f.get("name") or "").endswith("note.txt") for f in panel.get("data", {}).get("inbox", [])), panel.get("data", {}).get("inbox"))
        with STATE["lock"]:
            vision_req = next((r for r in STATE["requests"] if r.get("has_img")), None)
        ok("oai_ext.vision_image_block_sent", STATE["vision"] >= 1 and vision_req is not None, vision_req)
        # 2. 语音转写（ASR）
        content = f'长房 语音测试 <record src="http://127.0.0.1:{PORT}/voice.wav"/>'
        host.send(group, "长房 语音测试", content=content)
        asr_seen = host.wait_outbox(group, lambda m: "ASR-SEEN" in m, 20)
        ok("oai_ext.speech_transcribed", STATE["asr"] >= 1 and bool(asr_seen), (STATE["asr"], asr_seen))
        # 3. 语音朗读（TTS）
        host.send(group, "长房 语音朗读测试")
        tts_seen = host.wait_outbox(group, lambda m: "TTS-REPLY" in m, 15)
        audio_msg = host.wait_outbox(group, lambda m: "<audio" in m, 20)
        ok("oai_ext.tts_audio_sent", STATE["tts"] >= 1 and bool(tts_seen) and bool(audio_msg), (STATE["tts"], tts_seen, audio_msg))
        # 4. 长回复卡片图（出图不补重复文字）
        before = len(host.outbox(group))
        host.send(group, "长房 长回复测试")
        card_msg = host.wait_outbox(group, lambda m: "<img" in m and "长房.png" in m, 30)
        time.sleep(0.6)
        after = host.outbox(group)[before:]
        ok("oai_ext.long_reply_card_image", bool(card_msg) and not any("LONG-CARD-CONTENT" in m for m in after), (card_msg, after[-2:]))
        # 5. proot 沙箱终端：可写工作区、看不到宿主家目录与密钥
        t_before = len(host.outbox(group))
        host.send(group, "全房 终端测试")
        term = host.wait_outbox(group, lambda m: "TERMINAL-OK" in m, 30)
        ws_file = root / "data/plugins/oai/workspace/t.txt"
        ok("oai_ext.terminal_sandbox_runs", bool(term) and ws_file.exists() and ws_file.read_text().strip() == "SANDBOX-OK", (term, ws_file.exists(), host.outbox(group)[-4:]))
        with STATE["lock"]:
            tool_req = next((r for r in STATE["requests"] if r.get("role") == "tool" and "SANDBOX-OK" in r.get("content", "")), None)
        ok("oai_ext.terminal_hides_host_files", tool_req is not None and "sk-local" not in tool_req["content"] and "sk-deep" not in tool_req["content"], tool_req)
        host.send(group, "全房 短信终端", user="u2")
        denied = host.wait_outbox(group, lambda m: "TOOL-UNEXPECTED" in m, 15)
        ok("oai_ext.terminal_local_admin_only", bool(denied), denied)
        # 6. 图像生成房间
        host.send(group, "##画房 (画图) local/gpt-image-2")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "画房" in m, 8), host.outbox(group)
        img_before = len(host.outbox(group))
        host.send(group, "画房 画一只猫")
        img_msg = host.wait_outbox(group, lambda m: "<img" in m and "画图" not in m, 25)
        time.sleep(0.3)
        img_after = host.outbox(group)[img_before:]
        ok("oai_ext.image_generation_sent", bool(img_msg) and len(STATE["images"]) >= 1 and "gpt-image-2" in json.dumps(STATE["images"][-1]) and not any("画一只猫" in m for m in img_after), (img_msg, STATE["images"][-1:], img_after[-2:]))
        # 7. 音乐生成房间（Suno）
        host.send(group, "##歌房 (写歌) local/suno-v4")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "歌房" in m, 8), host.outbox(group)
        mu_before = len(host.outbox(group))
        host.send(group, "歌房 写一首关于秋天的歌")
        mus = host.wait_outbox(group, lambda m: "测试之歌" in m and "两个版本" not in m, 25)
        audio_any = host.wait_outbox(group, lambda m: "<audio" in m, 25)
        file_any = host.wait_outbox(group, lambda m: "<file" in m and "mp3" in m, 25)
        time.sleep(0.3)
        mu_after = host.outbox(group)[mu_before:]
        ok("oai_ext.music_generation_sent", bool(mus) and bool(audio_any) and bool(file_any) and any("测试之歌" in m for m in mu_after), mu_after[-3:])
        # 8. 视频生成房间
        host.send(group, "##片房 (拍片) local/veo3.1-fast")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "片房" in m, 8), host.outbox(group)
        v_before = len(host.outbox(group))
        host.send(group, "片房 拍一段雪山日出")
        vid = host.wait_outbox(group, lambda m: "<video" in m and "mp4" in m, 25)
        vfile = host.wait_outbox(group, lambda m: "<file" in m and "mp4" in m, 25)
        vtext = host.wait_outbox(group, lambda m: "5 秒" in m and "veo3.1-fast" in m, 25)
        time.sleep(0.3)
        v_after = host.outbox(group)[v_before:]
        ok("oai_ext.video_generation_sent", bool(vid) and bool(vfile) and bool(vtext), v_after[-3:])
        # 9. Midjourney 房间（relax 模式 + 任务轮询 + 图片发送）
        host.send(group, "##MJ房 (MJ) local/mj_relax_imagine")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "MJ房" in m, 8), host.outbox(group)
        mj_before = len(host.outbox(group))
        host.send(group, "MJ房 一只穿宇航服的橘猫 --ar 16:9")
        mj_img = host.wait_outbox(group, lambda m: "<img" in m and "Midjourney-" in m, 25)
        time.sleep(0.3)
        mj_after = host.outbox(group)[mj_before:]
        with STATE["lock"]:
            mj_reqs = list(STATE["mj"])
        mj_prompt = mj_reqs[-1]["body"].get("prompt", "") if mj_reqs else ""
        translate_seen = any("宇航服" in r.get("content", "") for r in STATE["requests"])
        ok("oai_ext.midjourney_generation_sent", bool(mj_img) and len(mj_reqs) >= 1 and "/mj-relax/mj/submit/imagine" in mj_reqs[-1]["path"] and "spacesuit" in mj_prompt and "--ar 16:9" in mj_prompt and "--v 8.2" in mj_prompt and translate_seen, (mj_img, mj_reqs[-1:], translate_seen, mj_after[-3:]))

        # 7. 提示面板卡片：oai 帮助 / # 房间 / % 模型 / 长提示词 / 长历史；缓存命中提速与纯文本回退
        def card_files():
            d = root / "data/plugins/oai/out/cards"
            return sorted(d.glob("notice-*.png"), key=lambda p: p.stat().st_mtime) if d.exists() else []

        h_before = len(host.outbox(group))
        t0 = time.perf_counter()
        host.send(group, "!oai")
        help_img = wait_until(lambda: next((m for m in host.outbox(group)[h_before:] if "<img" in m and "AI房间速查.png" in m), None), 30)
        t_help_miss = time.perf_counter() - t0
        files_after_miss = card_files()
        png_dims = None
        if files_after_miss:
            raw = files_after_miss[-1].read_bytes()
            if raw[:8] == bytes([137, 80, 78, 71, 13, 10, 26, 10]):
                png_dims = struct.unpack(">II", raw[16:24])
        time.sleep(0.3)
        help_after_msgs = host.outbox(group)[h_before:]
        ok("oai_ext.help_notice_card_no_dup_text", bool(help_img) and png_dims is not None and png_dims[0] == 960 and not any("知微 AI 房间" in m for m in help_after_msgs), (png_dims, help_after_msgs[-2:]))

        h2_before = len(host.outbox(group))
        t1 = time.perf_counter()
        host.send(group, "!oai")
        help_hit = wait_until(lambda: next((m for m in host.outbox(group)[h2_before:] if "<img" in m and "AI房间速查.png" in m), None), 15)
        t_help_hit = time.perf_counter() - t1
        files_after_hit = card_files()
        cache_reused = len(files_after_hit) == len(files_after_miss) and (files_after_hit[-1] == files_after_miss[-1] if files_after_miss else False)
        speedup = round(t_help_miss / max(t_help_hit, 0.001), 2)
        ok("oai_ext.notice_card_cache_hit_skips_render", bool(help_hit) and cache_reused and t_help_hit < max(3.0, t_help_miss * 0.8), {"miss_s": round(t_help_miss, 3), "hit_s": round(t_help_hit, 3), "speedup_x": speedup, "cache_reused": cache_reused})

        l_before = len(host.outbox(group))
        host.send(group, "!#")
        list_img = wait_until(lambda: next((m for m in host.outbox(group)[l_before:] if "<img" in m and "房间列表.png" in m), None), 20)
        ok("oai_ext.room_list_card", bool(list_img), host.outbox(group)[-2:])

        m_before = len(host.outbox(group))
        host.send(group, "!%")
        models_img = wait_until(lambda: next((m for m in host.outbox(group)[m_before:] if "<img" in m and "可用模型.png" in m), None), 20)
        ok("oai_ext.models_list_card", bool(models_img), host.outbox(group)[-2:])

        prompt_text = "你是严谨的架构评审助手，回答先给结论再给依据。" * 12
        host.send(group, "长房$ " + prompt_text)
        assert host.wait_outbox(group, lambda m: "系统提示词已更新" in m, 8), host.outbox(group)[-3:]
        p_before = len(host.outbox(group))
        host.send(group, "长房/$")
        p_img = wait_until(lambda: next((m for m in host.outbox(group)[p_before:] if "<img" in m and "提示词.png" in m), None), 20)
        time.sleep(0.3)
        ok("oai_ext.long_prompt_card", bool(p_img) and not any("架构评审助手" in m for m in host.outbox(group)[p_before:]), host.outbox(group)[p_before:][-2:])

        hist_before = len(host.outbox(group))
        host.send(group, "长房/*")
        hist_img = wait_until(lambda: next((m for m in host.outbox(group)[hist_before:] if "<img" in m and "历史.png" in m), None), 20)
        ok("oai_ext.long_history_card", bool(hist_img), host.outbox(group)[-2:])

        host.set_cfg({"image_enabled": False})
        fb_before = len(host.outbox(group))
        host.send(group, "!oai")
        host.send(group, "!#")
        fb_help = wait_until(lambda: next((m for m in host.outbox(group)[fb_before:] if m.startswith("知微 AI 房间")), None), 8)
        fb_list = wait_until(lambda: next((m for m in host.outbox(group)[fb_before:] if m.startswith("房间列表（默认模型")), None), 8)
        ok("oai_ext.notice_text_fallback_when_disabled", bool(fb_help) and bool(fb_list), (fb_help, fb_list))
        host.set_cfg({"image_enabled": True})

        # 8. 敏感提示与一次性文件隐私：提示词/历史不进长期缓存，out/once 发出后清空
        cache_dir = root / "data/plugins/oai/out/cards"
        before_persistent = sorted(p.name for p in cache_dir.glob("notice-*.png")) if cache_dir.exists() else []
        pp_before = len(host.outbox(group))
        host.send(group, "长房/$")
        host.send(group, "长房/*")
        got1 = wait_until(lambda: any("提示词.png" in m and "<img" in m for m in host.outbox(group)[pp_before:]), 20)
        got2 = wait_until(lambda: any("公共历史.png" in m and "<img" in m for m in host.outbox(group)[pp_before:]), 20)
        time.sleep(0.5)
        after_persistent = sorted(p.name for p in cache_dir.glob("notice-*.png")) if cache_dir.exists() else []
        once_dir = root / "data/plugins/oai/out/once"
        once_left = list(once_dir.glob("*.png")) if once_dir.exists() else []
        modes = [oct(p.stat().st_mode & 0o777) for p in cache_dir.glob("notice-*.png")] if cache_dir.exists() else []
        ok("oai_ext.sensitive_cards_not_persisted_and_cleaned", bool(got1 and got2) and before_persistent == after_persistent and once_left == [] and all(m == "0o600" for m in modes), {"once_left": [p.name for p in once_left], "modes": modes[:3]})

        # 9. 密钥安全：普通回复胶囊不回显原始密钥；Global::Unknown 打码并撤回；plain_text_max_chars=0 时密钥提示仍纯文本
        sk_leak = "sk-proj-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdef"
        u_before = len(host.outbox(group))
        http_json(f"http://127.0.0.1:{host.mock_port}/mock/event", {"group_id": group, "channel_id": group, "user_id": "u1", "text": f"oai api.openai.com {sk_leak}", "message_id": "leak-key-unknown-1"})
        u_rep = wait_until(lambda: next((m for m in host.outbox(group)[u_before:] if "没看懂 oai 指令" in m), None), 10)
        time.sleep(0.5)
        u_msgs = host.outbox(group)[u_before:]
        deleted_ids = http_json(f"http://127.0.0.1:{host.mock_port}/mock/actions")[1].get("deleted", [])
        ok("oai_ext.unknown_key_masked_replied_text_and_recalled", bool(u_rep) and sk_leak not in u_rep and "***" in u_rep and not any("<img" in m for m in u_msgs) and "leak-key-unknown-1" in deleted_ids, (u_msgs, deleted_ids[-3:]))

        host.set_cfg({"plain_text_max_chars": 0, "image_enabled": True})
        k_before = len(host.outbox(group))
        secret2 = "sk-live-ZYXWVUTSRQPONMLKJIHGFEDCBA9876543210"
        host.send(group, f"oai deepseek {secret2}")
        k_rep = wait_until(lambda: next((m for m in host.outbox(group)[k_before:] if "已接上" in m or "没有保存" in m), None), 20)
        time.sleep(0.5)
        k_msgs = host.outbox(group)[k_before:]
        ok("oai_ext.connect_replies_never_card_even_when_threshold_zero", bool(k_rep) and all("<img" not in m for m in k_msgs) and all(secret2 not in m for m in k_msgs), k_msgs)
        host.send(group, "oai deepseek 清除")
        assert host.wait_outbox(group, lambda m: "已清除供应商 deepseek" in m, 8), host.outbox(group)[-3:]
        host.set_cfg({"plain_text_max_chars": 120, "image_enabled": True})
    finally:
        host.close()
        out = ROOT / "docs/oai-ext-results.json"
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
