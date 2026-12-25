#!/usr/bin/env python3
"""DeepSeek 图片搜索（image_search）端到端验收：以文搜图、以图搜图、裁剪、大图文件通道、内容审核、重试、结果图视觉附加。"""
import base64, hashlib, json, os, shutil, signal, socket, struct, subprocess, sys, threading, time, urllib.request, zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-oai-image-search"
RESULTS = []
PROCS = []
STATE = {"deepseek": [], "model": [], "fail_once": 0, "lock": threading.Lock(), "port": 0}
MARKERS = {
    "以文搜图": ("image_search", {"mode": "text", "query": "找日落海报", "count": 3, "need_content": True}),
    "以图搜图附件": ("image_search", {"mode": "image", "source": "query.png", "query": "同风格海报", "attach": 1}),
    "以图搜图裁剪": ("image_search", {"mode": "image", "source": "big.png", "region": {"x_min": 0.5, "x_max": 1.0, "y_min": 0.0, "y_max": 1.0}, "attach": 0}),
    "以图搜图大图": ("image_search", {"mode": "image", "source": "large.png", "attach": 0}),
    "以图搜图URL": ("image_search", {"mode": "image", "source": None, "attach": 0}),
    "搜图重试": ("image_search", {"mode": "text", "query": "fail-once", "attach": 0}),
    "搜图风控": ("image_search", {"mode": "text", "query": "risk", "attach": 0}),
    "搜图空": ("image_search", {"mode": "text", "query": "empty", "attach": 0}),
    "搜图禁看": ("image_search", {"mode": "text", "query": "找日落海报", "count": 1, "attach": 0}),
}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:600]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail else ""), flush=True)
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


def wait_until(fn, timeout=15.0, interval=0.03):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def make_solid_png(width, height, rgb=(220, 40, 40)):
    raw = b"".join(bytes([0]) + bytes(rgb) * width for _ in range(height))
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return bytes([137, 80, 78, 71, 13, 10, 26, 10]) + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def make_noise_png(width, height):
    row_len = width * 3
    raw = bytearray()
    for _ in range(height):
        raw.append(0)
        raw.extend(os.urandom(row_len))
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return bytes([137, 80, 78, 71, 13, 10, 26, 10]) + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 1)) + chunk(b"IEND", b"")


def image_dims(data):
    if data.startswith(b"\x89PNG\r\n\x1a\n"):
        return struct.unpack(">II", data[16:24])
    if data.startswith(b"\xff\xd8"):
        i = 2
        while i + 9 < len(data):
            if data[i] != 0xFF:
                i += 1; continue
            marker = data[i + 1]; i += 2
            if marker in (0xD8, 0xD9) or 0xD0 <= marker <= 0xD7:
                continue
            if i + 2 > len(data):
                break
            seglen = struct.unpack(">H", data[i:i + 2])[0]
            if marker in (0xC0, 0xC1, 0xC2, 0xC3, 0xC5, 0xC6, 0xC7, 0xC9, 0xCA, 0xCB, 0xCD, 0xCE, 0xCF):
                h, w = struct.unpack(">HH", data[i + 3:i + 7])
                return (w, h)
            i += seglen
    return (0, 0)


RESULT_PNG = make_solid_png(64, 48, (30, 120, 200))
QUERY_PNG = make_solid_png(80, 60, (40, 200, 120))


class MockHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _send(self, code, value, ctype="application/json"):
        if isinstance(value, (dict, list)):
            data = json.dumps(value, ensure_ascii=False).encode(); ctype = "application/json"
        elif isinstance(value, bytes):
            data = value
        else:
            data = str(value).encode()
        self.send_response(code)
        self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        try: self.wfile.write(data)
        except Exception: pass

    def do_GET(self):
        if self.path.startswith("/img/result") or self.path.startswith("/img/query"):
            self._send(200, RESULT_PNG if "result" in self.path else QUERY_PNG, "image/png")
            return
        self._send(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("content-length", "0") or 0)
        raw = self.rfile.read(length)
        try: body = json.loads(raw or b"{}")
        except Exception: body = {}
        if self.path == "/v1/tools/search":
            auth = self.headers.get("Authorization", "")
            entry = {
                "auth": auth,
                "type": body.get("type"),
                "query": body.get("query"),
                "count": body.get("count"),
                "need_content": body.get("need_content"),
                "ori_question": body.get("ori_question"),
                "body_len": len(raw),
                "has_image_obj": "image" in body,
                "image_keys": sorted((body.get("image") or {}).keys()) if isinstance(body.get("image"), dict) else [],
                "has_region_field": "region" in body,
            }
            b64 = (body.get("image") or {}).get("base64") if isinstance(body.get("image"), dict) else None
            if isinstance(b64, str):
                entry["base64_len"] = len(b64)
                entry["base64_has_prefix"] = b64.startswith("data:")
                try:
                    decoded = base64.b64decode(b64, validate=True)
                    entry["image_dims"] = list(image_dims(decoded))
                    entry["image_bytes"] = len(decoded)
                except Exception as e:
                    entry["decode_error"] = str(e)
            with STATE["lock"]:
                STATE["deepseek"].append(entry)
            query = str(body.get("query") or "")
            if query == "fail-once":
                with STATE["lock"]:
                    STATE["fail_once"] += 1
                    n = STATE["fail_once"]
                if n == 1:
                    self._send(503, {"error": {"message": "busy now", "type": "server_error", "param": None, "code": 503}})
                else:
                    self._send(200, {"type": body.get("type") or "text_to_image", "results": [
                        {"image": {"originurl": f"http://127.0.0.1:{STATE['port']}/img/result.png", "image_alt": "RETRY", "url": f"http://127.0.0.1:{STATE['port']}/img/result.png", "thumbnail_url": f"http://127.0.0.1:{STATE['port']}/img/result.png"},
                         "rerank_score": 2.3, "title": "RETRY-OK", "url": "https://example.test/retry", "snippet": "retry snippet", "summary": "重试成功", "content": [], "site_name": "Example", "site_icon": None, "date": "2026-12-26T08:00:00+08:00", "authority": 3}
                    ]})
                return
            if query == "risk":
                self._send(400, {"error": {"message": "Content Exists Risk", "type": "invalid_request_error", "param": None, "code": "invalid_request_error"}})
                return
            if query == "empty":
                self._send(200, {"type": body.get("type") or "text_to_image", "results": []})
                return
            image = {"originurl": f"http://127.0.0.1:{STATE['port']}/img/origin.png", "image_alt": "日落海报画面", "url": f"http://127.0.0.1:{STATE['port']}/img/result-a.png", "thumbnail_url": f"http://127.0.0.1:{STATE['port']}/img/result-a.png"}
            content = [{"type": "text", "text": "页面正文第一段"}, {"type": "image", "img_url": f"http://127.0.0.1:{STATE['port']}/img/result-a.png", "img_alt": "正文图"}, {"type": "text", "text": "页面正文第二段"}]
            results = [
                {"image": image, "rerank_score": 2.4, "title": "RESULT-A 日落海报", "url": "https://example.test/poster-a", "snippet": "snippet-a", "summary": "summary-a 长摘要", "content": content, "site_name": "Example News", "site_icon": "https://example.test/favicon.ico", "date": "2026-12-26T08:00:00+08:00", "authority": 3},
                {"image": {"originurl": f"http://127.0.0.1:{STATE['port']}/img/origin-b.png", "image_alt": "第二张", "url": f"http://127.0.0.1:{STATE['port']}/img/result-b.png", "thumbnail_url": f"http://127.0.0.1:{STATE['port']}/img/result-b.png"}, "rerank_score": 1.8, "title": "RESULT-B 另一张", "url": "https://example.test/poster-b", "snippet": "snippet-b", "summary": "summary-b", "content": [], "site_name": "Example", "site_icon": None, "date": None, "authority": 2},
                {"image": {"originurl": "https://example.test/origin-c.png", "image_alt": "第三张", "url": None, "thumbnail_url": None}, "rerank_score": 1.2, "title": "RESULT-C 无临时链接", "url": "https://example.test/poster-c", "snippet": "snippet-c", "summary": "summary-c", "content": [], "site_name": "Example", "site_icon": None, "date": None, "authority": -1},
            ]
            while len(results) < (body.get("count") or 10):
                results.append({"image": {"originurl": "https://example.test/extra.png", "image_alt": "extra", "url": None, "thumbnail_url": None}, "rerank_score": 1.0, "title": "EXTRA", "url": "https://example.test/extra", "snippet": "extra", "summary": "extra", "content": [], "site_name": "Example", "site_icon": None, "date": None, "authority": 0})
            self._send(200, {"type": body.get("type") or "text_to_image", "results": results[:int(body.get("count") or 10)]})
            return
        if self.path == "/v1/chat/completions":
            messages = body.get("messages") or []
            tools = body.get("tools") or []
            tool_names = [((t.get("function") or {}).get("name")) for t in tools if isinstance(t, dict)]
            image_parts = 0
            last_user_prompt = ""
            def consider_user_text(text):
                nonlocal last_user_prompt
                if not text:
                    return
                if any(k in text for k in MARKERS) or "普通对话" in text or not last_user_prompt:
                    last_user_prompt = text
            for m in messages:
                content = m.get("content")
                if m.get("role") == "user":
                    if isinstance(content, str):
                        consider_user_text(content)
                    elif isinstance(content, list):
                        texts = []
                        for p in content:
                            if isinstance(p, dict) and p.get("type") == "image_url":
                                image_parts += 1
                            elif isinstance(p, dict) and p.get("type") == "text":
                                texts.append(str(p.get("text") or ""))
                        if texts:
                            consider_user_text("\n".join(texts))
            tool_contents = [str(m.get("content") or "") for m in messages if m.get("role") == "tool"]
            rec = {"tools": tool_names, "image_parts": image_parts, "roles": [m.get("role") for m in messages], "last_user_prompt": last_user_prompt[:120], "tool_count": len(tool_contents), "tool_snippets": [c[:300] for c in tool_contents[-1:]]}
            with STATE["lock"]:
                STATE["model"].append(rec)
            def plain(text):
                self._send(200, {"choices": [{"message": {"role": "assistant", "content": text}}], "usage": {"total_tokens": 1}})
            def tool_call(name, args):
                self._send(200, {"choices": [{"message": {"role": "assistant", "content": None, "tool_calls": [{"id": "call_img", "type": "function", "function": {"name": name, "arguments": json.dumps(args, ensure_ascii=False)}}]}}]})
            # 已经调用过工具：直接按场景返回完成标记（含附加图片后的二次 user 消息）
            if tool_contents:
                latest = tool_contents[-1]
                marker = "DONE-UNKNOWN"
                for key in MARKERS:
                    if key in last_user_prompt:
                        marker = f"DONE-{key}"
                        break
                if "Content Exists Risk" in latest:
                    plain(marker + "-RISK")
                elif "没有找到匹配的图片" in latest:
                    plain(marker + "-EMPTY")
                elif "RETRY-OK" in latest:
                    plain(marker + "-RETRY")
                elif "RESULT-A" in latest:
                    plain(marker + "-A")
                elif '"type":"image_to_image"' in latest or "image_to_image" in latest:
                    plain(marker + "-I2I")
                else:
                    plain(marker)
                return
            if "普通对话" in last_user_prompt:
                plain("PLAIN-OK")
                return
            for key, (name, args) in MARKERS.items():
                if key in last_user_prompt:
                    a = dict(args)
                    if a.get("source") is None:
                        a["source"] = f"http://127.0.0.1:{STATE['port']}/img/query.png"
                    tool_call(name, a)
                    return
            plain("PLAIN-OK")
            return
        self._send(404, {"error": "not found"})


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
        merged.update({"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000"})
        self.proc = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=merged, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 20), "satori not live"

    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]

    def send(self, group, text, content=None, user="u1"):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        if content is not None:
            body["content"] = content
        return http_json(f"http://127.0.0.1:{self.mock_port}/mock/event", body)

    def outbox(self, channel):
        _, data = http_json(f"http://127.0.0.1:{self.mock_port}/mock/outbox?channel_id={channel}")
        return [m.get("content", "") for m in data.get("outbox", [])]

    def wait_outbox(self, channel, pred, timeout=15.0):
        return wait_until(lambda: next((m for m in self.outbox(channel) if pred(m)), None), timeout, 0.03)

    def close(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try: self.proc.wait(timeout=5)
            except Exception: self.proc.kill()


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-echo", "acumen-oai", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    port = free_port()
    STATE["port"] = port
    server = ThreadingHTTPServer(("127.0.0.1", port), MockHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("mock", server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock_proc = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock-satori", mock_proc, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock satori not ready"
    root = WORK / "root"; root.mkdir()
    run([BIN / "acumen", "init", "--root", root])
    manifest = json.loads((ROOT / "crates/plugins/oai/manifest.json").read_text())
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        manifest["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    else:
        manifest["platform"] = {"os": "linux", "arch": "x86_64" if platform.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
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
attachment_inbox = true
image_enabled = false
show_trace_footer = false

[plugins.oai.providers.local]
api_base = "http://127.0.0.1:{port}/v1"
api_key = "sk-local"

[plugins.oai.search]
enabled = true
providers = ["deepseek"]
max_uses = 6
results = 8
timeout_seconds = 10
image_enabled = true
image_attach = 2
image_timeout_seconds = 15

[plugins.oai.search.backends.deepseek]
api_key = "sk-search-image"
base_url = "http://127.0.0.1:{port}"
""", encoding="utf-8")
    # 工作区测试图片
    ws = root / "data/plugins/oai/workspace"
    ws.mkdir(parents=True, exist_ok=True)
    (ws / "big.png").write_bytes(make_solid_png(120, 80, (10, 200, 40)))
    (ws / "large.png").write_bytes(make_noise_png(900, 900))
    host = Host(root, mock_port, console_port)
    try:
        group = "g-img-search"
        host.send(group, "##图搜房 (图片搜索) local/tool-model")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "图搜房" in m, 8), host.outbox(group)
        host.send(group, "图搜房? web")
        assert host.wait_outbox(group, lambda m: "工具档位已设为：web" in m, 8), host.outbox(group)

        # 1. 以文搜图 + need_content + 结果图视觉附加
        host.send(group, "图搜房 以文搜图 找几张日落海报")
        done = host.wait_outbox(group, lambda m: "DONE-以文搜图-A" in m, 20)
        ok("image_search.text_to_image_end_to_end", bool(done), host.outbox(group)[-3:])
        with STATE["lock"]:
            ds = list(STATE["deepseek"])
            model = list(STATE["model"])
        first = next((r for r in ds if r.get("type") == "text_to_image"), None)
        ok("image_search.text_request_schema", bool(first) and first["auth"] == "Bearer sk-search-image" and first["query"] == "找日落海报" and first["count"] == 3 and first["need_content"] is True and first["ori_question"] and "以文搜图" in first["ori_question"] and not first["has_image_obj"], first)
        ok("image_search.tool_definition_and_visual_attach", any("image_search" in r["tools"] for r in model) and any(r["image_parts"] >= 1 for r in model), model[-4:])
        ok("image_search.need_content_fields_in_tool_result", any(r["tool_snippets"] and "content_text" in r["tool_snippets"][0] and "页面正文" in r["tool_snippets"][0] and "content_images" in r["tool_snippets"][0] for r in model), [r["tool_snippets"] for r in model][-3:])
        ok("image_search.image_attachment_delivered_to_model", any(r["image_parts"] >= 2 for r in model), model[-5:])

        # 2. 以图搜图：收件箱附件 + 辅助 query + attach=1
        with STATE["lock"]:
            model_before = len(STATE["model"])
        content = f'图搜房 以图搜图附件 <img src="http://127.0.0.1:{port}/img/query.png"/>'
        host.send(group, "图搜房 以图搜图附件", content=content)
        done2 = host.wait_outbox(group, lambda m: "DONE-以图搜图附件-I2I" in m or "DONE-以图搜图附件-A" in m, 20)
        ok("image_search.image_to_image_from_inbox_attachment", bool(done2), host.outbox(group)[-3:])
        with STATE["lock"]:
            ds = list(STATE["deepseek"]); model = STATE["model"][model_before:]
        i2i = next((r for r in ds if r.get("type") == "image_to_image"), None)
        ok("image_search.image_request_schema_and_base64", bool(i2i) and i2i["auth"] == "Bearer sk-search-image" and i2i["query"] == "同风格海报" and i2i["image_keys"] == ["base64"] and i2i.get("base64_has_prefix") is False and i2i.get("base64_len", 0) > 50 and i2i.get("image_dims") == [80, 60] and i2i.get("has_region_field") is False, i2i)
        ok("image_search.image_to_image_attaches_result", any("tool" in r["roles"] and r["image_parts"] >= 2 for r in model), model)

        # 3. 以图搜图：工作区图片 + region 裁剪（120x80 -> 右半 60x80）
        host.send(group, "图搜房 以图搜图裁剪")
        done3 = host.wait_outbox(group, lambda m: "DONE-以图搜图裁剪-I2I" in m or "DONE-以图搜图裁剪-A" in m, 20)
        ok("image_search.image_to_image_region_crop", bool(done3), host.outbox(group)[-3:])
        with STATE["lock"]:
            ds = list(STATE["deepseek"])
        crop = next((r for r in reversed(ds) if r.get("type") == "image_to_image"), None)
        ok("image_search.region_crop_pixels_and_reencode", bool(crop) and crop.get("image_dims") == [60, 80] and crop.get("has_region_field") is False, crop)

        # 4. 大图 >1 MiB 请求体经文件通道上传（突破 1 MiB 协议帧 / 2 MiB body）
        host.send(group, "图搜房 以图搜图大图")
        done4 = host.wait_outbox(group, lambda m: "DONE-以图搜图大图-I2I" in m or "DONE-以图搜图大图-A" in m, 30)
        ok("image_search.large_query_image_file_channel", bool(done4), host.outbox(group)[-3:])
        with STATE["lock"]:
            ds = list(STATE["deepseek"])
        large = next((r for r in reversed(ds) if r.get("type") == "image_to_image" and r.get("image_dims") == [900, 900]), None)
        ok("image_search.large_request_body_over_1mib", bool(large) and large.get("body_len", 0) > 1024 * 1024 and large.get("base64_len", 0) > 1024 * 1024, {k: large.get(k) for k in ("body_len", "base64_len", "image_dims", "image_bytes")} if large else None)

        # 5. 公网 URL 以图搜图（由插件下载后转 base64）
        host.send(group, "图搜房 以图搜图URL")
        done5 = host.wait_outbox(group, lambda m: "DONE-以图搜图URL-I2I" in m or "DONE-以图搜图URL-A" in m, 20)
        ok("image_search.image_to_image_from_url", bool(done5), host.outbox(group)[-3:])
        with STATE["lock"]:
            ds = list(STATE["deepseek"])
        url_req = next((r for r in reversed(ds) if r.get("type") == "image_to_image" and r.get("image_dims") == [80, 60]), None)
        ok("image_search.url_download_and_base64", bool(url_req) and url_req.get("image_keys") == ["base64"], url_req)

        # 6. 503 自动重试
        host.send(group, "图搜房 搜图重试")
        done6 = host.wait_outbox(group, lambda m: "DONE-搜图重试-RETRY" in m, 20)
        with STATE["lock"]:
            n = STATE["fail_once"]
        ok("image_search.retry_on_503", bool(done6) and n >= 2, (done6, n))

        # 7. 内容审核 400 明确错误
        host.send(group, "图搜房 搜图风控")
        done7 = host.wait_outbox(group, lambda m: "DONE-搜图风控-RISK" in m, 20)
        ok("image_search.content_moderation_error", bool(done7), host.outbox(group)[-3:])

        # 8. 空结果
        host.send(group, "图搜房 搜图空")
        done8 = host.wait_outbox(group, lambda m: "DONE-搜图空-EMPTY" in m, 20)
        ok("image_search.empty_results", bool(done8), host.outbox(group)[-3:])

        # 9. attach=0 不附加图片
        with STATE["lock"]:
            before_models = len(STATE["model"])
        host.send(group, "图搜房 搜图禁看")
        done9 = host.wait_outbox(group, lambda m: "DONE-搜图禁看-A" in m, 20)
        ok("image_search.attach_zero_no_visual", bool(done9), host.outbox(group)[-3:])
        with STATE["lock"]:
            recent = STATE["model"][before_models:]
        ok("image_search.attach_zero_model_requests_have_no_image_parts", bool(recent) and all(r["image_parts"] == 0 for r in recent), recent)

        # 10. 工具档位 off 不挂载图片搜索
        host.send(group, "##静房 (无工具) local/tool-model")
        assert host.wait_outbox(group, lambda m: "已创建房间" in m and "静房" in m, 8), host.outbox(group)
        with STATE["lock"]:
            before = len(STATE["model"])
        host.send(group, "静房 普通对话")
        plain = host.wait_outbox(group, lambda m: "PLAIN-OK" in m, 12)
        with STATE["lock"]:
            reqs = STATE["model"][before:]
        ok("image_search.not_mounted_without_tools", bool(plain) and all("image_search" not in r["tools"] for r in reqs), reqs)
    finally:
        host.close()
        out = ROOT / "docs/oai-image-search-results.json"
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
