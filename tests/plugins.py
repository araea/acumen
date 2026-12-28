#!/usr/bin/env python3
"""插件功能验收：自动回复、撤回跟随、开播提醒、媒体转换、图片切分。"""
import json, os, shutil, sqlite3, struct, subprocess, sys, threading, time, urllib.parse, zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import features as base

ROOT = base.ROOT
BIN = base.BIN
PREFIX = base.PREFIX
WORK = PREFIX / "tmp" / "ac2-plugins"

PLUGINS = [
    ("echo", "crates/plugins/echo/manifest.json", "acumen-echo", "echo"),
    ("recall", "crates/plugins/recall/manifest.json", "acumen-recall", "recall"),
    ("autoreply", "crates/plugins/autoreply/manifest.json", "acumen-autoreply", "autoreply"),
    ("live_remind", "crates/plugins/live-remind/manifest.json", "acumen-live-remind", "live_remind"),
    ("media", "crates/plugins/media/manifest.json", "acumen-media", "media"),
    ("image_split", "crates/plugins/image-split/manifest.json", "acumen-image-split", "image_split"),
    ("gif", "crates/plugins/gif/manifest.json", "acumen-gif", "gif"),
    ("lurker", "crates/plugins/lurker/manifest.json", "acumen-lurker", "lurker"),
    ("wordcloud", "crates/plugins/wordcloud/manifest.json", "acumen-wordcloud", "wordcloud"),
    ("repeater", "crates/plugins/repeater/manifest.json", "acumen-repeater", "repeater"),
    ("qr_scan", "crates/plugins/qr-scan/manifest.json", "acumen-qr-scan", "qr_scan"),
    ("ai_news", "crates/plugins/ai-news/manifest.json", "acumen-ai-news", "ai_news"),
    ("markdown", "crates/plugins/markdown/manifest.json", "acumen-markdown", "markdown"),
    ("gles", "crates/plugins/gles/manifest.json", "acumen-gles", "gles"),
    ("webshot", "crates/plugins/webshot/manifest.json", "acumen-webshot", "webshot"),
    ("video_parse", "crates/plugins/video-parse/manifest.json", "acumen-video-parse", "video_parse"),
    ("song", "crates/plugins/song/manifest.json", "acumen-song", "song"),
    ("oai", "crates/plugins/oai/manifest.json", "acumen-oai", "oai"),
    ("ambient", "crates/plugins/ambient/manifest.json", "acumen-ambient", "ambient"),
    ("keyword-guard", "crates/plugins/keyword-guard/manifest.json", "acumen-keyword-guard", "keyword_guard"),
    ("welcome", "crates/plugins/welcome/manifest.json", "acumen-welcome", "welcome"),
]


def make_png(width, height):
    raw = b"".join(bytes([0]) + bytes([220, 40, 40]) * width for _ in range(height))
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return bytes([137, 80, 78, 71, 13, 10, 26, 10]) + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")



def make_pdf(marker, pages=1):
    objs = {}
    page_ids = []
    next_id = 4
    for i in range(pages):
        page_ids.append(next_id)
        next_id += 2
    objs[1] = b"<< /Type /Catalog /Pages 2 0 R >>"
    kids = " ".join(f"{pid} 0 R" for pid in page_ids)
    objs[2] = ("<< /Type /Pages /Kids [" + kids + f"] /Count {pages} >>").encode()
    objs[3] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
    for i, pid in enumerate(page_ids):
        cid = pid + 1
        text = (marker + f"-P{i+1}").replace("(", "").replace(")", "")
        pad = bytes((33 + ((i * 37 + 11) % 90)) for i in range(1800))
        stream = f"BT /F1 24 Tf 50 700 Td ({text}) Tj ET\n%".encode() + pad + b"\n"
        objs[pid] = f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {cid} 0 R >>".encode()
        objs[cid] = b"<< /Length " + str(len(stream)).encode() + b" >>\nstream\n" + stream + b"\nendstream"
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = {}
    max_id = max(objs)
    for oid in range(1, max_id + 1):
        body = objs.get(oid, b"<< >>")
        offsets[oid] = len(out)
        out += f"{oid} 0 obj\n".encode() + body + b"\nendobj\n"
    xref = len(out)
    out += f"xref\n0 {max_id + 1}\n".encode()
    out += b"0000000000 65535 f \n"
    for oid in range(1, max_id + 1):
        out += f"{offsets[oid]:010d} 00000 n \n".encode()
    out += f"trailer\n<< /Size {max_id + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(out)


SITE = {"port": 0, "live": False, "nickname": "主播A", "title": "测试直播", "png": make_png(16, 16), "gif": b"", "song_video": b"", "llm_requests": [], "gles_token": "plugin-gles-token"}


class SiteHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def _send(self, status, body, ctype="application/octet-stream", headers=None):
        if isinstance(body, (dict, list)):
            body = json.dumps(body, ensure_ascii=False).encode()
            ctype = "application/json; charset=utf-8"
        elif isinstance(body, str):
            body = body.encode()
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if body:
            self.wfile.write(body)

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/":
            self._send(200, "ok", "text/plain", {"Set-Cookie": "ttwid=testttwid; Path=/; HttpOnly"})
            return
        if path.startswith("/webcast/room/web/enter/"):
            if "ttwid=testttwid" not in (self.headers.get("Cookie") or ""):
                self._send(403, {"error": "missing ttwid"})
                return
            payload = {"status_code": 0, "data": {"data": [{"status": 2 if SITE["live"] else 4, "title": SITE["title"]}], "user": {"nickname": SITE["nickname"]}}}
            self._send(200, payload)
            return
        if path == "/pic.png":
            self._send(200, SITE["png"], "image/png", {"ETag": '"pic1"'})
            return
        if path == "/anim.gif":
            self._send(200, SITE["gif"], "image/gif")
            return
        if path == "/page":
            html = "<!doctype html><html><head><meta charset=utf-8><style>body{margin:0;background:#e8eefc;font-family:sans-serif;padding:32px}h1{color:#24389c}p{font-size:20px}</style></head><body><h1>截图测试页面</h1><p>网页截图应当出现这段文字与浅蓝背景。</p></body></html>"
            self._send(200, html, "text/html; charset=utf-8")
            return
        if path == "/page-tall":
            blocks = "".join(f'<div style="box-sizing:border-box;height:80px;background:hsl({(i*37)%360},68%,58%);padding:8px;font-size:22px">区块 {i} 长页</div>' for i in range(44))
            html = '<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}</style></head><body>' + blocks + '</body></html>'
            self._send(200, html, "text/html; charset=utf-8")
            return
        if path == "/page-vh":
            html = '<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}#hero{height:100vh;background:#2c5870}#body{height:1100px;background:#f0ede6}</style></head><body><div id="hero"></div><div id="body"></div></body></html>'
            self._send(200, html, "text/html; charset=utf-8")
            return
        if path == "/page-short":
            html = '<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0}#box{height:180px;background:#e8eefc}</style></head><body><div id="box"></div></body></html>'
            self._send(200, html, "text/html; charset=utf-8")
            return
        if path == "/page-black":
            html = '<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0;background:#000;color:#111}#bar{height:18px;background:#fff}</style></head><body><div id="bar"></div></body></html>'
            self._send(200, html, "text/html; charset=utf-8")
            return
        if path == "/page-noise":
            stripes = "".join(f'<span style="display:inline-block;width:16px;height:16px;background:hsl({(i*47)%360},72%,{40+(i%5)*8}%)"></span>' for i in range(240))
            text = "".join(f'<p style="margin:2px;font-size:15px;color:#{((i*131)%0xffffff):06x}">第 {i} 行：截图压缩降质测试 abcdefghijklmnopqrstuvwxyz 0123456789</p>' for i in range(48))
            html = '<!doctype html><html><head><meta charset=utf-8><style>html,body{margin:0;padding:0;background:#f4f1ea}</style></head><body>' + stripes * 4 + text + '</body></html>'
            self._send(200, html, "text/html; charset=utf-8")
            return
        if path in ("/api/report", "/api/inbox", "/api/summary", "/api/status") or path.startswith(("/api/pdf/", "/api/sort-guide/")):
            if self.headers.get("Authorization") != "Bearer " + SITE["gles_token"]:
                self._send(401, {"error": "机器人访问令牌无效"})
                return
        if path == "/api/report":
            self._send(200, SITE.get("report", {"report": {"orders": [], "deliveries": []}}))
            return
        if path.startswith("/api/pdf/"):
            pid = path[len("/api/pdf/"):]
            data = SITE.get("pdfs", {}).get(pid)
            if data is None:
                self._send(404, {"error": "pdf not found"})
            else:
                self._send(200, data, "application/pdf")
            return
        if path.startswith("/api/sort-guide/"):
            data = SITE.get("guide")
            if data is None:
                self._send(404, {"error": "guide not found"})
            else:
                self._send(200, data, "application/pdf")
            return
        if path == "/api/v1/items":
            now_iso = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
            self._send(200, {"items": [
                {"id": "card-1", "title": "卡片头条测试", "summary": "这是一段用于卡片渲染与引用提取的摘要内容。",
                 "links": {"aihot": "https://aihot.example/items/card-1", "original": "https://orig.example/card-1"},
                 "source": {"name": "测试源"}, "category": "ai-models", "publishedAt": now_iso, "selected": True, "score": 95},
                {"id": "card-2", "title": "第二条资讯标题", "summary": "第二条摘要，用来验证序号提取只取指定条目。",
                 "links": {"aihot": "https://aihot.example/items/card-2", "original": "https://orig.example/card-2"},
                 "source": {"name": "第二源"}, "category": "industry", "publishedAt": now_iso, "selected": True, "score": 88},
            ]})
            return
        if path == "/api/v1/stories/s1":
            self._send(200, {"title": "热点一深度详情", "digest": "事件来龙去脉摘要"})
            return
        if path == "/api/v1/hot-topics":
            self._send(200, {"items": [{"rank": 1, "title": "热点一", "summary": "热点摘要", "links": {"story": "https://aihot.example/stories/s1"}}]})
            return
        if path in ("/qr.png", "/qrmulti.png"):
            key = "qr" if path == "/qr.png" else "qrmulti"
            self._send(200, SITE.get(key, b""), "image/png")
            return
        if path == "/clip.mp4":
            self._send(200, b"FAKEMP4DATA" * 8, "video/mp4")
            return
        if path == "/api/v1/dailies/latest":
            self._send(200, {"date": "2026-12-23", "headline": "日报头条测试", "overview": "今日 AI 圈概览内容",
                "sections": [{"label": "模型", "items": [{"title": "日报条目一", "summary": "条目摘要"}]}]})
            return
        if path in ("/leaderboard.md", "/leaderboard/prices.md"):
            self._send(200, "| 模型 | 分数 | 价格 |\n| --- | --- | --- |\n| 模型甲 | 95 | $1 |\n| 模型乙 | 90 | $2 |", "text/markdown")
            return
        if path == "/api/v1/codex-resets/recent":
            self._send(200, {"events": [{"title": "Codex 重置测试", "presentation": {"status": "待生效"}, "posts": [{"text": "官方重置消息"}]}]})
            return
        if path == "/song-video.mp4":
            self._send(200, SITE.get("song_video", b""), "video/mp4")
            return
        if path == "/song/spi":
            self._send(200, {"code": 0, "data": {"b_3": "testbuvid3"}})
            return
        if path in ("/song/search", "/song/search-auth"):
            if path == "/song/search-auth" and "SESSDATA=test" not in (self.headers.get("Cookie") or ""):
                self._send(403, {"code": -403, "message": "login required"})
                return
            self._send(200, {"code": 0, "data": {"result": [
                {"bvid": "BV1TEST00001", "title": "<em class=\"keyword\">晴天</em> 翻唱", "author": "翻唱歌手", "duration": "3:20", "play": 120},
                {"bvid": "BV1TEST00002", "title": "晴天 官方原唱", "author": "周杰伦", "duration": "4:29", "play": 9999},
                {"bvid": "BV1TEST00003", "title": "超长合集", "author": "合集", "duration": "3:00:00", "play": 50},
            ]}})
            return
        if path == "/netease/search":
            qs = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
            keyword = (qs.get("s") or [""])[0]
            if "MUSIC_U=test" not in (self.headers.get("Cookie") or ""):
                self._send(401, {"code": 301, "message": "need login"})
                return
            if "坏歌" in keyword:
                songs = [{"id": 999, "name": "坏歌", "artists": [{"name": "某"}], "duration": 50000}]
            else:
                songs = [{"id": 42, "name": "晴天", "artists": [{"name": "周杰伦"}], "duration": 269000}]
            self._send(200, {"code": 200, "result": {"songs": songs}})
            return
        if path == "/netease/outer":
            qs = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
            sid = (qs.get("id") or [""])[0]
            if "MUSIC_U=test" not in (self.headers.get("Cookie") or ""):
                self._send(403, {"code": 403, "message": "login required"})
                return
            if sid == "999":
                self._send(200, (b"<html>not music</html>" * 900), "text/html")
                return
            self._send(200, b"ID3" + b"\x00" * 20000, "audio/mpeg")
            return
        if path in ("/v1/models", "/llm/models"):
            self._send(200, {"object": "list", "data": [{"id": "mock-chat"}, {"id": "mock-reasoner"}]})
            return
        self._send(404, {"error": "not found"})

    def do_POST(self):
        path = urllib.parse.urlsplit(self.path).path
        length = int(self.headers.get("Content-Length") or 0)
        raw = self.rfile.read(length) if length else b"{}"
        if path.startswith("/api/pdf/"):
            if self.headers.get("Authorization") != "Bearer " + SITE["gles_token"]:
                self._send(401, {"error": "机器人访问令牌无效"})
                return
            pid = path[len("/api/pdf/"):]
            data = SITE.get("pdfs", {}).get(pid)
            if data is None:
                self._send(404, {"error": "pdf not found"})
            else:
                self._send(200, data, "application/pdf")
            return
        if path in ("/v1/chat/completions", "/llm/chat/completions"):
            try:
                body = json.loads(raw.decode() or "{}")
            except Exception:
                body = {}
            messages = body.get("messages") or []
            system = " ".join(str(m.get("content", "")) for m in messages if m.get("role") == "system")
            last_user = ""
            for m in reversed(messages):
                if m.get("role") == "user":
                    last_user = str(m.get("content", "")); break
            if "群友点歌" in last_user:
                content = "2"
            elif "搭话判定器" in system:
                content = "10" if "安静" in last_user else "80"
            else:
                content = "回答：" + last_user.replace("\n", " ")[:120]
            SITE.setdefault("llm_requests", []).append({"path": path, "body": body})
            self._send(200, {"choices": [{"message": {"role": "assistant", "content": content}}], "usage": {"total_tokens": 10}})
            return
        self._send(404, {"error": "not found"})


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    site_server = None
    try:
        subprocess.run(["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=16x16:rate=2:duration=1", "-f", "gif", str(WORK / "anim.gif")], check=True)
        SITE["gif"] = (WORK / "anim.gif").read_bytes()
        subprocess.run(["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=size=64x64:rate=10:duration=1", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:v", "mpeg4", "-c:a", "aac", "-shortest", str(WORK / "song-video.mp4")], check=True)
        SITE["song_video"] = (WORK / "song-video.mp4").read_bytes()
        ytdlp_bin = WORK / "fake-ytdlp.py"
        ytdlp_log = WORK / "ytdlp.log"
        nl = chr(10)
        fake_script = (
            '#!/data/data/com.termux/files/usr/bin/python3' + nl +
            'import os, shutil, sys' + nl +
            "open(%r, 'a').write(' '.join(sys.argv[1:]) + chr(10))" % str(ytdlp_log) + nl +
            'url = sys.argv[-1]' + nl +
            "if 'TOOBIG' in url:" + nl +
            "    open('video.mp4', 'wb').write(bytes([0,0,0,24]) + b'ftypmp42' + b'0' * (2 * 1024 * 1024 - 12))" + nl +
            'else:' + nl +
            "    shutil.copyfile(%r, 'video.mp4')" % str(WORK / "song-video.mp4") + nl +
            'sys.stdout.write(chr(34) + "测试视频" + chr(34) + chr(10))' + nl
        )
        ytdlp_bin.write_text(fake_script)
        os.chmod(ytdlp_bin, 0o755)
        site_port = base.free_port()
        SITE["port"] = site_port
        site_server = ThreadingHTTPServer(("127.0.0.1", site_port), SiteHandler)
        threading.Thread(target=site_server.serve_forever, daemon=True).start()
        site = f"http://127.0.0.1:{site_port}"

        pkg_dir = WORK / "packages"
        pkg_dir.mkdir()
        mock_port = base.free_port()
        console_port = base.free_port()
        root = WORK / "root"
        pkgs = {}
        for folder, manifest_rel, binary, feature in PLUGINS:
            out = pkg_dir / f"{folder}.apkg"
            extra = ["--file", "crates/plugins/lurker/res/lurker.html:res/lurker.html"] if folder == "lurker" else (["--file", "crates/plugins/gles/res/gles.html:res/gles.html"] if folder == "gles" else [])
            base.ac2("pack", "--manifest", ROOT / manifest_rel, "--binary", BIN / binary, "--out", out, *extra)
            pkgs[folder] = out
        for folder, manifest_rel, _, feature in PLUGINS:
            res = json.loads(base.ac2("install", pkgs[folder], root=root).stdout)
            want = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8")).get("version", "3.0.0")
            base.ok(f"install.{folder}", res.get("changed") and res.get("version") == want, res)

        cfg = 'command_prefix = ["!"]\n\n[[bots]]\nid = "mock1"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:%d"\ntoken = "devtoken"\n\n[console]\nenabled = true\nport = %d\ndev_assets = "%s"\n' % (
            mock_port, console_port, str(ROOT / "res/console"))
        (root / "config.toml").write_text(cfg)
        oai_dir = root / "data/plugins/oai"
        oai_dir.mkdir(parents=True, exist_ok=True)
        legacy_oai = {"api_base": "", "api_key": "", "models": [], "provider_models": {},
            "agents": [{"name": "旧房间", "description": "旧描述", "tools": "off", "model": "mock/mock-chat", "system_prompt": "旧提示",
                        "public_history": [{"role": "user", "content": "旧历史问题", "timestamp": 1},
                                           {"role": "assistant", "content": "旧历史回答", "timestamp": 2}],
                        "private_histories": {}, "generation_id": 0, "created_at": 1}],
            "default_model": "gpt-4o", "defaults_version": 0, "seeded_presets": []}
        (oai_dir / "config.json").write_text(json.dumps(legacy_oai, ensure_ascii=False))
        amb_dir = root / "data/plugins/ambient"
        amb_dir.mkdir(parents=True, exist_ok=True)
        (amb_dir / "persona.md").write_text("测试人格：你叫小微，说话简短。\n")
        # 1.x 旧规则文件直接放在插件数据目录，验证按旧格式读取。
        rules_dir = root / "data/plugins/autoreply"
        rules_dir.mkdir(parents=True, exist_ok=True)
        legacy_rules = {"next_id": 5, "rules": [
            {"id": 1, "enabled": True, "keywords": ["下载地址"], "mode": "exact", "replies": [{"text": "https://example.test/download"}], "groups": ["g-auto"]},
            {"id": 2, "enabled": True, "keywords": ["群规"], "mode": "contains", "replies": [{"text": "群规：保持活跃"}], "exclude": ["g-no"]},
            {"id": 3, "enabled": True, "keywords": ["^在吗"], "mode": "regex", "replies": [{"text": "在的"}], "groups": ["g-auto"]},
            {"id": 4, "enabled": True, "keywords": ["签到"], "mode": "contains", "replies": [{"text": "签到成功"}], "groups": ["g-auto"], "at_only": True},
            {"id": 5, "enabled": True, "keywords": ["暗号"], "mode": "contains", "replies": [{"text": "别的群"}], "groups": ["g-other"]},
        ], "trash": []}
        (rules_dir / "rules.json").write_text(json.dumps(legacy_rules, ensure_ascii=False, indent=2))

        notify_log = WORK / "notify.log"
        notify_bin = WORK / "notify.sh"
        notify_bin.write_text("#!/data/data/com.termux/files/usr/bin/bash\nprintf '%s\\n' \"$*\" >> \"$ACUMEN_NOTIFY_LOG\"\n")
        os.chmod(notify_bin, 0o755)

        mock = base.start([str(BIN / "acumen-mock-satori"), "--listen", "127.0.0.1:%d" % mock_port,
                           "--token", "devtoken", "--self-id", "bot-1"], log=WORK / "mock.log")
        host = base.start([str(BIN / "acumen"), "serve", "--root", str(root)], env={
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000", "ACUMEN_MAX_WORKERS": "32",
            "ACUMEN_NOTIFY_BIN": str(notify_bin), "ACUMEN_NOTIFY_LOG": str(notify_log), "ACUMEN_RECONCILE_GIVEUP_MS": "0",
            "ACUMEN_YTDLP_BIN": str(ytdlp_bin), "ACUMEN_YTDLP_LOG": str(ytdlp_log),
            "ACUMEN_DOWNLOAD_DIR": str(WORK / "download"),
        }, log=WORK / "host.log")
        base.ok("runtime.console_up", base.wait_until(lambda: (root / "state/console-url.txt").exists() and len((root / "state/console-token").read_text().strip()) > 8, 15))
        base.ok("runtime.mock_connected", base.wait_until(lambda: base.mock_state(mock_port).get("identified") == 1, 15))
        token = (root / "state/console-token").read_text().strip()
        api = f"http://127.0.0.1:{console_port}"

        def cget(path):
            code, data = base.http_json(api + path + ("&" if "?" in path else "?") + "t=" + token)
            if code != 200:
                raise AssertionError(f"GET {path} -> {code} {data}")
            return data

        def cpost(path, body=None):
            return base.http_json(api + path, body if body is not None else {}, token=token)

        def cfg_plugin(feature, config):
            code, data = cpost(f"/api/plugins/{feature}/config", {"config": config})
            if code != 200 or not (isinstance(data, dict) and data.get("ok")):
                raise AssertionError(f"config {feature} -> {code} {data}")
            return data
        db_path = root / "data/acumen.db"

        def db_rows(sql, args=()):
            con = sqlite3.connect(str(db_path), timeout=5)
            try:
                return con.execute(sql, args).fetchall()
            finally:
                con.close()

        def wait_outbox(port, group, pred, timeout=10):
            return base.wait_until(lambda: pred(base.outbox_texts(port, group)), timeout)

        def cnt_text(port, group, needle):
            return sum(1 for t in base.outbox_texts(port, group) if needle in t)

        cfg_plugin("autoreply", {
            "enabled": True, "quote": True, "owner_triggers": True, "menu": True, "managers": "staff",
            "admins": [], "ignore_users": [],
            "limits": {"contains_max_chars": 40, "cooldown_seconds": 0, "user_cooldown_seconds": 0, "per_minute": 0},
        })
        cfg_plugin("recall", {"enabled": True, "follow_recall": True})

        # --- 自动回复 ---
        res = base.send_event(mock_port, "g-auto", "下载地址！", user="u1", message_id="ar-exact-1")
        ok = wait_outbox(mock_port, "g-auto", lambda ts: "https://example.test/download" in ts)
        base.ok("autoreply.exact_normalized", bool(ok), base.outbox_texts(mock_port, "g-auto"))
        items = base.outbox_items(mock_port, "g-auto")
        base.ok("autoreply.quote_reply", bool(items) and items[0].get("params", {}).get("reply_to") == "ar-exact-1", items[:1])

        res = base.send_event(mock_port, "g-auto", "请问 群 规 是什么？", user="u2", message_id="ar-contain-1")
        base.ok("autoreply.contains_folded", bool(wait_outbox(mock_port, "g-auto", lambda ts: "群规：保持活跃" in ts)), base.outbox_texts(mock_port, "g-auto"))
        before = len(base.outbox_texts(mock_port, "g-auto"))
        base.send_event(mock_port, "g-auto", "!下载地址", user="u3", message_id="ar-prefix-1")
        time.sleep(0.6)
        base.ok("autoreply.command_prefix_skipped", len(base.outbox_texts(mock_port, "g-auto")) == before, base.outbox_texts(mock_port, "g-auto"))

        base.send_event(mock_port, "g-no", "群规 是什么", user="u1", message_id="ar-excl-1")
        time.sleep(0.6)
        base.ok("autoreply.exclude_group_silent", not base.outbox_texts(mock_port, "g-no"), base.outbox_texts(mock_port, "g-no"))
        base.send_event(mock_port, "g-other", "暗号", user="u1", message_id="ar-scope-1")
        base.ok("autoreply.scoped_group_reply", bool(wait_outbox(mock_port, "g-other", lambda ts: "别的群" in ts)), base.outbox_texts(mock_port, "g-other"))
        base.send_event(mock_port, "g-auto", "在吗？", user="u1", message_id="ar-regex-1")
        base.ok("autoreply.regex_reply", bool(wait_outbox(mock_port, "g-auto", lambda ts: "在的" in ts)), base.outbox_texts(mock_port, "g-auto"))

        base.send_event(mock_port, "g-auto", "签到", user="u1", message_id="ar-at-1")
        time.sleep(0.5)
        base.ok("autoreply.at_only_without_at_silent", cnt_text(mock_port, "g-auto", "签到成功") == 0, base.outbox_texts(mock_port, "g-auto"))
        base.send_event(mock_port, "g-auto", "", content='<at id="bot-1"/>签到', user="u1", message_id="ar-at-2")
        base.ok("autoreply.at_only_with_at_reply", bool(wait_outbox(mock_port, "g-auto", lambda ts: "签到成功" in ts)), base.outbox_texts(mock_port, "g-auto"))

        base.send_event(mock_port, "g-auto", "!问答", user="u1", message_id="ar-menu-1")
        ok = wait_outbox(mock_port, "g-auto", lambda ts: any("本群能问" in t and "下载地址" in t and "暗号" not in t for t in ts))
        base.ok("autoreply.menu_scoped", bool(ok), base.outbox_texts(mock_port, "g-auto")[-3:])

        base.send_event(mock_port, "g-mgmt", "!自动回复 加 客服 => 你好呀", user="u1")
        base.ok("autoreply.manage_denied_for_member", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: any("只有群主" in t for t in ts))), base.outbox_texts(mock_port, "g-mgmt"))
        base.send_event(mock_port, "g-mgmt", "!自动回复 加 客服 => 你好呀", user="u-admin")
        base.ok("autoreply.manage_add_ok", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: any("已添加规则" in t for t in ts))), base.outbox_texts(mock_port, "g-mgmt"))
        base.send_event(mock_port, "g-mgmt", "客服在吗", user="u1")
        base.ok("autoreply.added_rule_replies", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: "你好呀" in ts)), base.outbox_texts(mock_port, "g-mgmt"))
        base.send_event(mock_port, "g-mgmt", "!自动回复 开关 6", user="u-admin")
        base.ok("autoreply.toggle_off", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: any("已停用" in t for t in ts))), base.outbox_texts(mock_port, "g-mgmt"))
        before = cnt_text(mock_port, "g-mgmt", "你好呀")
        base.send_event(mock_port, "g-mgmt", "客服在吗", user="u1")
        time.sleep(0.5)
        base.ok("autoreply.toggled_rule_silent", cnt_text(mock_port, "g-mgmt", "你好呀") == before)
        base.send_event(mock_port, "g-mgmt", "!自动回复 删 6", user="u-admin")
        base.ok("autoreply.delete_ok", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: any("已删除规则 #6" in t for t in ts))))
        base.send_event(mock_port, "g-mgmt", "!自动回复 恢复", user="u-admin")
        base.ok("autoreply.restore_ok", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: any("已恢复规则 #6" in t for t in ts))))
        base.send_event(mock_port, "g-mgmt", "客服在吗", user="u1")
        base.ok("autoreply.restored_rule_replies", bool(wait_outbox(mock_port, "g-mgmt", lambda ts: cnt_text(mock_port, "g-mgmt", "你好呀") >= 2)))

        panel = cget("/api/plugins/autoreply/panel/autoreply_console")
        base.ok("autoreply.panel_view", panel.get("ok") and len(panel["data"].get("rules", [])) >= 5 and "summary" in panel["data"], panel["data"].get("summary"))
        code, data = cpost("/api/plugins/autoreply/panel/autoreply_console/action/trial", {"params": {"text": "群规是什么", "group": "g-auto"}})
        base.ok("autoreply.panel_trial", code == 200 and data["result"]["trial"].get("hit") is True and "会由" in data["result"]["message"], (code, data))
        code, data = cpost("/api/plugins/autoreply/panel/autoreply_console/action/save_rule", {"params": {"rule": {"keywords": ["面板词"], "mode": "contains", "replies": [{"text": "面板回复"}], "groups": ["g-panel"]}}})
        base.ok("autoreply.panel_save", code == 200 and data["result"].get("ok") and data["result"].get("id", 0) > 0, (code, data))
        new_id = data["result"]["id"]
        base.send_event(mock_port, "g-panel", "面板词测试", user="u1")
        base.ok("autoreply.panel_saved_rule_works", bool(wait_outbox(mock_port, "g-panel", lambda ts: "面板回复" in ts)))
        code, data = cpost(f"/api/plugins/autoreply/panel/autoreply_console/action/delete_rule", {"params": {"id": new_id}})
        base.ok("autoreply.panel_delete_needs_confirm", code == 409, (code, data))
        code, data = cpost(f"/api/plugins/autoreply/panel/autoreply_console/action/delete_rule", {"confirm": "确认删除规则", "params": {"id": new_id}})
        base.ok("autoreply.panel_delete_with_confirm", code == 200 and data["result"].get("ok"), (code, data))
        base.send_event(mock_port, "g-panel", "面板词测试", user="u1")
        time.sleep(0.5)
        base.ok("autoreply.deleted_rule_silent", cnt_text(mock_port, "g-panel", "面板回复") == 1)
        saved = json.loads((rules_dir / "rules.json").read_text())
        base.ok("autoreply.rules_persisted", any(r.get("id") == 6 for r in saved.get("rules", [])), len(saved.get("rules", [])))
        # autoreply 1.1：合并转发卡片与电商气泡
        code, data = cpost("/api/plugins/autoreply/panel/autoreply_console/action/save_rule", {"params": {"rule": {"keywords": ["转发卡片"], "mode": "contains", "groups": ["g-auto"], "replies": [{"forward": [
            {"name": "甲", "user_id": "u1", "text": "第一条 {name}"},
            {"name": "乙", "user_id": "u2", "text": "第二条 <tag>"}
        ]}]}}})
        base.ok("autoreply.forward_rule_saved", code == 200 and data["result"].get("ok"), (code, data))
        base.send_event(mock_port, "g-auto", "转发卡片", user="u1", message_id="ar-fwd-1")
        fwd_ok = base.wait_until(lambda: any('<message forward="true">' in m.get("content", "") and "第一条" in m.get("content", "") and "第二条" in m.get("content", "") and "&lt;tag&gt;" in m.get("content", "") and 'author id="u1" name="甲"' in m.get("content", "") for m in base.outbox_items(mock_port, "g-auto")), 12)
        base.ok("autoreply.merged_forward_card_sent", bool(fwd_ok), [m.get("content", "")[:160] for m in base.outbox_items(mock_port, "g-auto")][-3:])
        code, data = cpost("/api/plugins/autoreply/panel/autoreply_console/action/save_rule", {"params": {"rule": {"keywords": ["商品气泡"], "mode": "contains", "groups": ["g-auto"], "replies": [{"bubble": {
            "title": "测试商品", "desc": "这是电商气泡描述", "price": "¥99.00", "shop": "知微小店", "link": "https://example.test/item"
        }}]}}})
        base.ok("autoreply.bubble_rule_saved", code == 200 and data["result"].get("ok"), (code, data))
        base.send_event(mock_port, "g-auto", "商品气泡", user="u1", message_id="ar-bub-1")
        bub_ok = base.wait_until(lambda: any("<img" in m.get("content", "") and "internal:" in m.get("content", "") and "商品卡" in m.get("content", "") for m in base.outbox_items(mock_port, "g-auto")), 25)
        base.ok("autoreply.ecommerce_bubble_image_sent", bool(bub_ok), [m.get("content", "")[:120] for m in base.outbox_items(mock_port, "g-auto")][-3:])

        cfg_plugin("autoreply", {
            "enabled": True, "quote": True, "owner_triggers": True, "menu": True, "managers": "staff",
            "admins": [], "ignore_users": [],
            "limits": {"contains_max_chars": 40, "cooldown_seconds": 30, "user_cooldown_seconds": 120, "per_minute": 0},
        })
        code, data = cpost("/api/plugins/autoreply/panel/autoreply_console/action/save_rule", {"params": {"rule": {"keywords": ["冷却词"], "mode": "contains", "replies": [{"text": "冷却回复"}], "groups": ["g-cool"]}}})
        base.ok("autoreply.cooldown_rule_added", code == 200 and data["result"].get("ok"), (code, data))
        base.send_event(mock_port, "g-cool", "冷却词", user="u1", message_id="cool-1")
        base.ok("autoreply.cooldown_first_reply", bool(wait_outbox(mock_port, "g-cool", lambda ts: "冷却回复" in ts)))
        base.send_event(mock_port, "g-cool", "冷却词", user="u2", message_id="cool-2")
        time.sleep(0.6)
        base.ok("autoreply.cooldown_blocks_repeat", cnt_text(mock_port, "g-cool", "冷却回复") == 1, base.outbox_texts(mock_port, "g-cool"))

        # autoreply 1.1.1：owner_triggers 控制号主亲手发的消息（manual_self）是否触发
        code, data = cpost("/api/plugins/autoreply/panel/autoreply_console/action/save_rule", {"params": {"rule": {"keywords": ["号主专属问"], "mode": "contains", "groups": ["g-owner-ar"], "replies": [{"text": "号主专属答"}]}}})
        base.ok("autoreply.owner_rule_saved", code == 200 and data["result"].get("ok"), (code, data))
        ar_base = {"enabled": True, "quote": True, "menu": True, "managers": "staff", "admins": [], "ignore_users": [],
                   "limits": {"contains_max_chars": 40, "cooldown_seconds": 0, "user_cooldown_seconds": 0, "per_minute": 0}}
        cfg_plugin("autoreply", {**ar_base, "owner_triggers": False})
        base.http_json(f"http://127.0.0.1:{mock_port}/mock/event", {"group_id": "g-owner-ar", "channel_id": "g-owner-ar", "user_id": "bot-1", "manual_self": True, "text": "号主专属问", "message_id": "ar-owner-off"})
        time.sleep(0.7)
        base.ok("autoreply.owner_triggers_off_blocks_manual_self", "号主专属答" not in base.outbox_texts(mock_port, "g-owner-ar"), base.outbox_texts(mock_port, "g-owner-ar"))
        cfg_plugin("autoreply", {**ar_base, "owner_triggers": True})
        base.http_json(f"http://127.0.0.1:{mock_port}/mock/event", {"group_id": "g-owner-ar", "channel_id": "g-owner-ar", "user_id": "bot-1", "manual_self": True, "text": "号主专属问", "message_id": "ar-owner-on"})
        base.ok("autoreply.owner_triggers_on_replies_manual_self", bool(wait_outbox(mock_port, "g-owner-ar", lambda ts: "号主专属答" in ts)), base.outbox_texts(mock_port, "g-owner-ar"))

        # --- 撤回跟随与撤回指令 ---
        base.ok("recall.no_deletes_initially", base.mock_state(mock_port).get("deleted_count") == 0, base.mock_state(mock_port))
        base.send_event(mock_port, "g-recall", "!echo recall-origin", user="u1", message_id="trig-recall-1")
        origin = base.wait_until(lambda: next((m for m in base.outbox_items(mock_port, "g-recall") if m.get("content") == "recall-origin"), None), 8)
        base.ok("recall.echo_sent", bool(origin and origin.get("id")), origin)
        pending_saved = base.wait_until(lambda: any("trig-recall-1" in (r[0] or "") for r in db_rows("SELECT value FROM kv WHERE feature='recall' AND key='pending'")), 8)
        base.ok("recall.sent_hook_recorded", bool(pending_saved), db_rows("SELECT key, substr(value,1,120) FROM kv WHERE feature='recall'"))
        base.send_event(mock_port, "g-recall", "recall-origin", user="u1", etype="message-deleted", message_id="trig-recall-1")
        def reply_deleted():
            deleted = base.mock_state(mock_port).get("deleted", [])
            return origin["id"] in deleted
        base.ok("recall.follow_deleted_reply", bool(base.wait_until(reply_deleted, 8)), base.mock_state(mock_port).get("deleted"))
        base.send_event(mock_port, "g-recall", "!撤回", user="u1", message_id="trig-noquote")
        base.ok("recall.command_needs_quote", bool(wait_outbox(mock_port, "g-recall", lambda ts: any("请先引用" in t for t in ts))), base.outbox_texts(mock_port, "g-recall"))
        base.send_event(mock_port, "g-recall", "!echo recall-command-target", user="u1", message_id="trig-cmd-1")
        target = base.wait_until(lambda: next((m for m in base.outbox_items(mock_port, "g-recall") if m.get("content") == "recall-command-target"), None), 8)
        base.ok("recall.command_target_exists", bool(target and target.get("id")), target)
        base.send_event(mock_port, "g-recall", "", content=f'<quote id="{target["id"]}"/>!撤回', user="u1", message_id="trig-cmd-rm")
        def both_deleted():
            deleted = base.mock_state(mock_port).get("deleted", [])
            return target["id"] in deleted and "trig-cmd-rm" in deleted
        base.ok("recall.command_deletes_quoted_and_self", bool(base.wait_until(both_deleted, 8)), base.mock_state(mock_port).get("deleted"))

        # --- 开播提醒 ---
        cfg_plugin("live_remind", {
            "enabled": True, "poll_seconds": 3600, "phone_notifications": True,
            "targets": [{"group": "red:group:g-live", "streamers": [{"name": "主播A", "rid": "12345"}]}],
            "start_text": "开播 {name}", "end_text": "下播 {name}", "api_base": site,
        })
        tasks = base.wait_until(lambda: [t for t in cget("/api/tasks").get("tasks", []) if t["feature"] == "live_remind"], 8)
        base.ok("live.schedule_registered", bool(tasks) and tasks[0]["every_seconds"] == 15, tasks)
        SITE["live"] = False
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        base.ok("live.poll_baseline", code == 200 and data["result"]["result"]["polled"] == 1 and data["result"]["result"]["changes"] == [], (code, data))
        SITE["live"] = True
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        base.ok("live.first_change_pending", code == 200 and data["result"]["result"]["changes"] == [] and not base.outbox_texts(mock_port, "g-live"), (code, data))
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        base.ok("live.second_change_confirmed", code == 200 and data["result"]["result"]["changes"] == ["12345:on"], (code, data))
        base.ok("live.start_pushed", bool(wait_outbox(mock_port, "g-live", lambda ts: "开播 主播A" in ts)), base.outbox_texts(mock_port, "g-live"))
        def notify_lines():
            return notify_log.read_text().splitlines() if notify_log.exists() else []
        base.ok("live.start_phone_notified", bool(base.wait_until(lambda: any("acumen-live-12345" in l and "开播 主播A" in l for l in notify_lines()), 8)), notify_lines())
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        time.sleep(0.4)
        base.ok("live.no_duplicate_push", cnt_text(mock_port, "g-live", "开播 主播A") == 1 and len(notify_lines()) == 1, (base.outbox_texts(mock_port, "g-live"), notify_lines()))
        SITE["live"] = False
        cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        base.ok("live.stop_confirmed", code == 200 and data["result"]["result"]["changes"] == ["12345:off"], (code, data))
        base.ok("live.stop_pushed", bool(wait_outbox(mock_port, "g-live", lambda ts: "下播 主播A" in ts)), base.outbox_texts(mock_port, "g-live"))
        base.ok("live.stop_phone_notified", bool(base.wait_until(lambda: sum(1 for l in notify_lines() if "acumen-live-12345" in l and "下播 主播A" in l) == 1, 8)), notify_lines())
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/probe", {"params": {"rid": "12345"}})
        base.ok("live.probe_action", code == 200 and data["result"].get("live") is False and data["result"].get("nickname") == "主播A" and data["result"].get("title") == "测试直播", (code, data))
        view = cget("/api/plugins/live_remind/panel/live_remind_console")
        base.ok("live.panel_view", view.get("ok") and "12345" in view["data"].get("states", {}) and view["data"].get("last_poll", 0) > 0, view["data"].get("summary"))
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/save_settings", {"params": {"settings": {"start_text": "NEW {name} 开播啦"}}})
        base.ok("live.save_settings", code == 200 and data["result"].get("ok"), (code, data))
        SITE["live"] = True
        cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        base.ok("live.override_transition_sent", code == 200 and bool(wait_outbox(mock_port, "g-live", lambda ts: any("NEW 主播A 开播啦" in t for t in ts))), (code, data, base.outbox_texts(mock_port, "g-live")))
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/test_send", {"params": {"group": "g-live", "text": "试发一条"}})
        base.ok("live.test_send", code == 200 and bool(wait_outbox(mock_port, "g-live", lambda ts: "试发一条" in ts)), (code, data))
        before_notes = len(notify_lines())
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/test_phone", {"params": {}})
        base.ok("live.test_phone", code == 200 and bool(base.wait_until(lambda: len(notify_lines()) > before_notes and any("acumen-live-preview" in l for l in notify_lines()), 8)), (code, data, notify_lines()))
        kv_state = db_rows("SELECT value FROM kv WHERE feature='live_remind' AND key='state'")
        base.ok("live.state_persisted", bool(kv_state) and "12345" in kv_state[0][0], bool(kv_state))

        # live_remind 1.0.1：KV settings 不再覆盖 config.toml；面板保存与 WebUI 修改直接写 config.toml 立即生效
        def db_exec(sql, args=()):
            con = sqlite3.connect(str(db_path), timeout=5)
            try:
                con.execute(sql, args)
                con.commit()
            finally:
                con.close()
        db_exec("INSERT OR REPLACE INTO kv(feature, plugin_id, key, value, updated_at) VALUES('live_remind', 'live_remind', 'settings', ?, 0)",
                (json.dumps({"start_text": "KV残留 {name}", "api_base": "http://127.0.0.1:1"}, ensure_ascii=False),))
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/save_settings", {"params": {"settings": {"start_text": "WebUI直改 {name}", "poll_seconds": 60}}})
        base.ok("live.panel_save_writes_config_toml", code == 200 and data["result"].get("ok") and "WebUI直改 {name}" in (root / "config.toml").read_text(encoding="utf-8"), (code, data))
        # 再写入一条 KV 覆盖（确认不被 on_init 清掉时也绝不生效）
        db_exec("INSERT OR REPLACE INTO kv(feature, plugin_id, key, value, updated_at) VALUES('live_remind', 'live_remind', 'settings', ?, 0)",
                (json.dumps({"start_text": "KV残留 {name}"}, ensure_ascii=False),))
        SITE["live"] = False
        cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        SITE["live"] = True
        cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        code, data = cpost("/api/plugins/live_remind/panel/live_remind_console/action/poll_now", {"params": {}})
        base.ok("live.webui_text_transition", code == 200 and data["result"]["result"]["changes"] == ["12345:on"], (code, data))
        base.ok("live.kv_settings_never_overrides_config", bool(wait_outbox(mock_port, "g-live", lambda ts: any("WebUI直改 主播A" in t for t in ts))) and all("KV残留" not in t for t in base.outbox_texts(mock_port, "g-live")), base.outbox_texts(mock_port, "g-live")[-4:])
        db_exec("DELETE FROM kv WHERE feature='live_remind' AND key='settings'")
        SITE["live"] = False

        # --- 媒体转换 ---
        media_png = f"{site}/pic.png"
        base.send_event(mock_port, "g-media", "", content=f'<img src="{media_png}" name="src.png"/>!转链接', user="u1", message_id="media-1")
        base.ok("media.to_url_from_segments", bool(wait_outbox(mock_port, "g-media", lambda ts: any(media_png in t for t in ts))), base.outbox_texts(mock_port, "g-media"))
        base.send_event(mock_port, "g-media2", "", content=f'<img src="{media_png}" name="src.png"/>', user="u1", message_id="pic-msg-1")
        base.send_event(mock_port, "g-media2", "", content='<quote id="pic-msg-1"/>!转链接', user="u1", message_id="media-2")
        base.ok("media.to_url_from_quoted", bool(wait_outbox(mock_port, "g-media2", lambda ts: any(media_png in t for t in ts))), base.outbox_texts(mock_port, "g-media2"))
        base.send_event(mock_port, "g-media3", f"!转图片 {media_png}", user="u1", message_id="media-3")
        ok = base.wait_until(lambda: any("<img" in m.get("content", "") for m in base.outbox_items(mock_port, "g-media3")), 10)
        base.ok("media.to_image_uploaded", bool(ok), base.outbox_items(mock_port, "g-media3"))
        base.send_event(mock_port, "g-media4", f"!转视频 {site}/clip.mp4", user="u1", message_id="media-4")
        ok = base.wait_until(lambda: any("<video" in m.get("content", "") for m in base.outbox_items(mock_port, "g-media4")), 10)
        base.ok("media.to_video_uploaded", bool(ok), base.outbox_items(mock_port, "g-media4"))
        base.send_event(mock_port, "g-media5", "!转链接", user="u1", message_id="media-5")
        base.ok("media.no_media_message", bool(wait_outbox(mock_port, "g-media5", lambda ts: any("未检测到媒体文件" in t for t in ts))), base.outbox_texts(mock_port, "g-media5"))
        base.send_event(mock_port, "g-media6", "!转图片", user="u1", message_id="media-6")
        base.ok("media.no_link_message", bool(wait_outbox(mock_port, "g-media6", lambda ts: any("未检测到有效链接" in t for t in ts))), base.outbox_texts(mock_port, "g-media6"))

        # --- 图片切分 ---
        base.send_event(mock_port, "g-split", "", content=f'<img src="{media_png}" name="big.png"/>!裁剪 2x2', user="u1", message_id="split-1")
        def tile_items():
            return [m for m in base.outbox_items(mock_port, "g-split") if "<img" in m.get("content", "")]
        base.ok("image_split.four_tiles", bool(base.wait_until(lambda: len(tile_items()) == 4, 15)), len(tile_items()))
        names = " ".join(m.get("content", "") for m in tile_items())
        base.ok("image_split.tile_names", all(n in names for n in ["t1-1.png", "t1-2.png", "t2-1.png", "t2-2.png"]), names)
        out_root = root / "data/plugins/image_split/out"
        tile_dirs = [d for d in out_root.iterdir() if d.is_dir()] if out_root.exists() else []
        tile_files = [f for d in tile_dirs for f in d.iterdir() if f.suffix == ".png"]
        base.ok("image_split.files_on_disk", len(tile_files) == 4 and all(f.stat().st_size > 0 for f in tile_files), len(tile_files))
        base.send_event(mock_port, "g-split-bad", "", content=f'<img src="{media_png}" name="big.png"/>!裁剪 99x99', user="u1", message_id="split-bad")
        base.ok("image_split.limit_enforced", bool(wait_outbox(mock_port, "g-split-bad", lambda ts: any("最多 10 行 x 10 列" in t for t in ts))), base.outbox_texts(mock_port, "g-split-bad"))
        base.send_event(mock_port, "g-split-q", "", content=f'<img src="{media_png}" name="q.png"/>', user="u1", message_id="pic-msg-2")
        base.send_event(mock_port, "g-split-q", "", content='<quote id="pic-msg-2"/>!切图 2x2', user="u1", message_id="split-2")
        base.ok("image_split.quoted_source", bool(base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-split-q") if "<img" in m.get("content", "")]) == 4, 15)))

        # --- GIF 工具箱 ---
        base.send_event(mock_port, "g-gif-help", "!gif帮助", user="u1", message_id="gif-help")
        base.ok("gif.help", bool(wait_outbox(mock_port, "g-gif-help", lambda ts: any("合成gif" in t for t in ts))), base.outbox_texts(mock_port, "g-gif-help"))
        gif_url = f"{site}/anim.gif"
        base.send_event(mock_port, "g-gif", "", content=f'<img src="{gif_url}" name="anim.gif"/>!gif信息', user="u1", message_id="gif-info")
        ok = wait_outbox(mock_port, "g-gif", lambda ts: any("帧数：" in t and "尺寸：" in t for t in ts))
        base.ok("gif.info", bool(ok), base.outbox_texts(mock_port, "g-gif"))
        base.send_event(mock_port, "g-gif-scale", "", content=f'<img src="{gif_url}"/>!gif缩放 0.5', user="u1", message_id="gif-scale")
        base.ok("gif.scale_png_out", bool(wait_outbox(mock_port, "g-gif-scale", lambda ts: any(m.get("content", "").find("<img") >= 0 and "out.gif" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-scale")))))
        base.send_event(mock_port, "g-gif-rot", "", content=f'<img src="{gif_url}"/>!gif旋转 90', user="u1", message_id="gif-rot")
        base.ok("gif.rotate_out", bool(wait_outbox(mock_port, "g-gif-rot", lambda ts: any("out.gif" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-rot")))))
        base.send_event(mock_port, "g-gif-speed", "", content=f'<img src="{gif_url}"/>!gif变速 2', user="u1", message_id="gif-speed")
        base.ok("gif.speed_out", bool(wait_outbox(mock_port, "g-gif-speed", lambda ts: any("out.gif" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-speed")))))
        base.send_event(mock_port, "g-gif-rev", "", content=f'<img src="{gif_url}"/>!gif倒放', user="u1", message_id="gif-rev")
        base.ok("gif.reverse_out", bool(wait_outbox(mock_port, "g-gif-rev", lambda ts: any("out.gif" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-rev")))))
        base.send_event(mock_port, "g-gif-flip", "", content=f'<img src="{gif_url}"/>!gif翻转 垂直', user="u1", message_id="gif-flip")
        base.ok("gif.flip_out", bool(wait_outbox(mock_port, "g-gif-flip", lambda ts: any("out.gif" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-flip")))))
        base.send_event(mock_port, "g-gif-grid", "", content=f'<img src="{gif_url}"/>!gif拼图 2', user="u1", message_id="gif-grid")
        ok = wait_outbox(mock_port, "g-gif-grid", lambda ts: any("out.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-grid")))
        base.ok("gif.grid_out", bool(ok), base.outbox_items(mock_port, "g-gif-grid"))
        base.send_event(mock_port, "g-gif-frames", "", content=f'<img src="{gif_url}"/>!gif拆分', user="u1", message_id="gif-frames")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-gif-frames") if "<img" in m.get("content", "")]) == 2, 12)
        base.ok("gif.split_frames", bool(ok), base.outbox_items(mock_port, "g-gif-frames"))
        png_url = f"{site}/pic.png"
        base.send_event(mock_port, "g-gif-make", "", content=f'<img src="{png_url}"/>!合成gif 2x2 0.1 0', user="u1", message_id="gif-make")
        ok = wait_outbox(mock_port, "g-gif-make", lambda ts: any("out.gif" in m.get("content", "") for m in base.outbox_items(mock_port, "g-gif-make")))
        base.ok("gif.compose_from_grid", bool(ok), base.outbox_items(mock_port, "g-gif-make"))
        base.send_event(mock_port, "g-gif-none", "!gif信息", user="u1", message_id="gif-none")
        base.ok("gif.no_image_hint", bool(wait_outbox(mock_port, "g-gif-none", lambda ts: any("请附带图片" in t for t in ts))), base.outbox_texts(mock_port, "g-gif-none"))
        gif_dirs = [d for d in (root / "data/plugins/gif/out").iterdir() if d.is_dir()]
        base.ok("gif.output_files_exist", len(gif_dirs) >= 1 and any(p.suffix == ".gif" for d in gif_dirs for p in d.iterdir()), [str(d.name) for d in gif_dirs])

        # --- 潜水清理 ---
        cfg_plugin("lurker", {
            "enabled": True, "days": 30, "min_messages": 1, "newcomer_days": 7,
            "exempt": ["u-exempt"], "managers": "staff", "admins": ["u-admin"], "permanent": False,
            "pace": {"interval_seconds": 0, "burst": 15, "rest_seconds": 0, "max_per_run": 3},
            "warn": {"grace_days": 0, "mode": "mention", "batch": 20, "pause_seconds": 0,
                     "text": ["{at}\n{days}天提醒 {deadline}"], "digest_text": ["{names} {days} {deadline}"],
                     "private_text": ["私聊 {group} {days} {deadline}"], "escalate": False},
            "auto": {"enabled": True, "groups": ["g-lurk"], "weekdays": [], "time": "00:00", "warn": True,
                     "max_kicks": 10, "max_ratio": 90, "announce": True, "announce_text": ["自动移出 {count} 人：{names}"]},
        })
        now_ms = int(time.time() * 1000)
        def member(uid, roles, joined_days, last_days=None):
            row = {"user": {"id": uid, "name": uid}, "nick": uid, "roles": [{"id": r, "name": r} for r in roles],
                   "joined_at": now_ms - joined_days * 86400000, "level": 1, "title": ""}
            if last_days is not None:
                row["last_sent_at"] = now_ms - last_days * 86400000
            return row
        members = [
            member("u-owner", ["OWNER"], 120, 1), member("u-active", ["MEMBER"], 120, None),
            member("u2", ["MEMBER"], 90, 60), member("u3", ["MEMBER"], 90, 40),
            member("u4", ["MEMBER"], 60, None), member("u5", ["MEMBER"], 120, 70),
            member("u-extra", ["MEMBER"], 100, 80), member("u-auto", ["MEMBER"], 100, 75),
            member("u-new", ["MEMBER"], 2, None), member("u-exempt", ["MEMBER"], 120, 100),
        ]
        code, data = base.http_json(f"http://127.0.0.1:{mock_port}/mock/members", {"members": members})
        base.ok("lurk.members_seeded", code == 200 and data.get("count") == len(members), (code, data))
        base.send_event(mock_port, "g-lurk", "大家好", user="u-active", message_id="lurk-active-1")
        time.sleep(0.3)
        base.send_event(mock_port, "g-lurk", "!潜水", user="u1", message_id="lurk-scan-1")
        ok = wait_outbox(mock_port, "g-lurk", lambda ts: any("潜水名单" in t for t in ts))
        base.ok("lurk.scan_lists_silent", bool(ok), base.outbox_texts(mock_port, "g-lurk"))
        report = [t for t in base.outbox_texts(mock_port, "g-lurk") if "潜水名单" in t][-1]
        base.ok("lurk.scan_content", all(x in report for x in ["u2", "u3", "u4", "u5", "u-extra", "u-auto"]) and "u-active" not in report and "u-owner" not in report and "u-new" not in report, report)
        rows = db_rows("SELECT value FROM kv WHERE feature='lurker' AND key='scan:g-lurk'")
        scan = json.loads(rows[-1][0])
        entries = scan["entries"]
        base.ok("lurk.scan_state", len(entries) == 6 and scan["newcomers"] == 1 and any(k == "群主与管理员" for k, v in scan["protected"]) and any(k == "豁免名单" for k, v in scan["protected"]), (len(entries), scan["newcomers"], scan["protected"]))
        base.ok("lurk.schedule_registered", bool(base.wait_until(lambda: [t for t in cget("/api/tasks").get("tasks", []) if t["feature"] == "lurker"], 8)))
        e1, e2, e3, e4 = entries[0], entries[1], entries[2], entries[3]
        base.send_event(mock_port, "g-lurk", "!潜水 踢 1-2", user="u1")
        base.ok("lurk.kick_denied_member", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("要群主或管理员" in t for t in ts))), base.outbox_texts(mock_port, "g-lurk")[-2:])
        base.send_event(mock_port, "g-lurk", "!潜水 踢 1-2", user="u-admin", message_id="lurk-plan-1")
        base.ok("lurk.plan_two", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("将移出 2 人" in t for t in ts))), base.outbox_texts(mock_port, "g-lurk")[-2:])
        base.ok("lurk.plan_not_executed", len(base.mock_state(mock_port).get("kicked", [])) == 0, base.mock_state(mock_port).get("kicked"))
        base.send_event(mock_port, "g-lurk", "!潜水 确认", user="u-admin", message_id="lurk-confirm-1")
        ok = wait_outbox(mock_port, "g-lurk", lambda ts: any("已移出 2 人" in t for t in ts))
        kicked = base.mock_state(mock_port).get("kicked", [])
        base.ok("lurk.confirm_kicks_two", bool(ok) and {e1["id"], e2["id"]} <= {k["user_id"] for k in kicked}, (base.outbox_texts(mock_port, "g-lurk")[-2:], kicked))
        base.send_event(mock_port, "g-lurk", f"!潜水 踢 {e3['no']}", user="u-admin")
        base.ok("lurk.plan_third", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("将移出 1 人" in t for t in ts))))
        base.send_event(mock_port, "g-lurk", "!潜水 取消", user="u-admin")
        base.ok("lurk.cancel_plan", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("好，不移出了" in t for t in ts))) and len(base.mock_state(mock_port).get("kicked", [])) == 2)
        base.send_event(mock_port, "g-lurk", f"!潜水 踢 {e3['no']}", user="u-admin")
        wait_outbox(mock_port, "g-lurk", lambda ts: sum(1 for t in ts if "将移出 1 人" in t) >= 2)
        base.send_event(mock_port, "g-lurk", "!潜水 确认", user="u-admin", message_id="lurk-confirm-2")
        ok = wait_outbox(mock_port, "g-lurk", lambda ts: sum(1 for t in ts if "已移出 1 人" in t) >= 1)
        kicked = base.mock_state(mock_port).get("kicked", [])
        base.ok("lurk.confirm_third", bool(ok) and e3["id"] in {k["user_id"] for k in kicked} and len(kicked) == 3, (base.outbox_texts(mock_port, "g-lurk")[-2:], kicked))
        base.send_event(mock_port, "g-lurk", f"!潜水 提醒 {e4['no']}", user="u-admin", message_id="lurk-warn-1")
        ok = wait_outbox(mock_port, "g-lurk", lambda ts: any("已提醒 1 人" in t for t in ts))
        warn_items = [m for m in base.outbox_items(mock_port, "g-lurk") if "<at id=" in m.get("content", "")]
        base.ok("lurk.warn_mention", bool(ok) and any(f'<at id="{e4["id"]}"/>' in m.get("content", "") and "30天提醒" in m.get("content", "") for m in warn_items), warn_items)
        rows = db_rows("SELECT value FROM kv WHERE feature='lurker' AND key='scan:g-lurk'")
        scan_after = json.loads(rows[-1][0])
        base.ok("lurk.warned_persisted", any(x["id"] == e4["id"] and x.get("warned", 0) > 0 for x in scan_after["entries"]), scan_after["entries"])
        base.send_event(mock_port, "g-lurk", f"!潜水 豁免 {e4['id']}", user="u-admin")
        base.ok("lurk.exempt_added", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("已加入豁免" in t for t in ts))), base.outbox_texts(mock_port, "g-lurk")[-2:])
        before = len(base.outbox_texts(mock_port, "g-lurk"))
        base.send_event(mock_port, "g-lurk", "!潜水", user="u1")
        ok = base.wait_until(lambda: len(base.outbox_texts(mock_port, "g-lurk")) > before, 8)
        latest = base.outbox_texts(mock_port, "g-lurk")[-1] if ok else ""
        base.ok("lurk.exempt_removed_from_scan", bool(ok) and "潜水名单" in latest and e4["id"] not in latest and "豁免名单" in latest, latest)
        base.send_event(mock_port, "g-lurk", "!潜水 天数 90", user="u-admin")
        base.ok("lurk.days_override", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("潜水天数已设为 90 天" in t for t in ts))) and "90" in (db_rows("SELECT value FROM kv WHERE feature='lurker' AND key='override:g-lurk'")[-1][0]), base.outbox_texts(mock_port, "g-lurk")[-2:])
        base.send_event(mock_port, "g-lurk", "!潜水 天数 默认", user="u-admin")
        base.ok("lurk.days_override_reset", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("恢复默认天数" in t for t in ts))))
        base.send_event(mock_port, "g-lurk", "!潜水 记录", user="u-admin")
        base.ok("lurk.history", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("最近记录" in t and "kick" in t for t in ts))), base.outbox_texts(mock_port, "g-lurk")[-2:])
        kicked_ids = {k["user_id"] for k in base.mock_state(mock_port).get("kicked", [])}
        scan_now = json.loads(db_rows("SELECT value FROM kv WHERE feature='lurker' AND key='scan:g-lurk'")[-1][0])
        remaining = [e for e in scan_now["entries"] if e["id"] not in kicked_ids and e["id"] != e4["id"]]
        base.ok("lurk.remaining_two", len(remaining) == 2, [e["id"] for e in remaining])
        rem1, rem2 = remaining[0], remaining[1]
        view = cget("/api/plugins/lurker/panel/lurker_console?group=g-lurk")
        base.ok("lurk.panel_view", view.get("ok") and view["data"].get("group") == "g-lurk" and view["data"].get("scan") and len(view["data"]["history"]) >= 2, view["data"].get("summary"))
        code, data = cpost("/api/plugins/lurker/panel/lurker_console/action/plan_kick", {"params": {"group": "g-lurk", "nums": str(rem1["no"])}})
        base.ok("lurk.panel_plan", code == 200 and data["result"].get("ok") and len(data["result"].get("plan", {}).get("targets", [])) == 1, (code, data))
        code, data = cpost("/api/plugins/lurker/panel/lurker_console/action/confirm_kick", {"params": {"group": "g-lurk"}})
        base.ok("lurk.panel_confirm_requires_confirm", code == 409, (code, data))
        code, data = cpost("/api/plugins/lurker/panel/lurker_console/action/confirm_kick", {"confirm": "确认移出", "params": {"group": "g-lurk"}})
        kicked = base.mock_state(mock_port).get("kicked", [])
        base.ok("lurk.panel_confirm_kicks", code == 200 and data["result"].get("ok") and rem1["id"] in {k["user_id"] for k in kicked} and len(kicked) == 4, (code, data, kicked))
        base.send_event(mock_port, "g-lurk", f"!潜水 提醒 {rem2['no']}", user="u-admin", message_id="lurk-warn-2")
        base.ok("lurk.warn_rem2", bool(wait_outbox(mock_port, "g-lurk", lambda ts: sum(1 for t in ts if "已提醒 1 人" in t) >= 2)))
        code, data = cpost("/api/plugins/lurker/panel/lurker_console/action/auto_run", {"params": {"group": "g-lurk"}})
        kicked = base.mock_state(mock_port).get("kicked", [])
        base.ok("lurk.auto_run_escalates", code == 200 and data["result"].get("ok") and rem2["id"] in {k["user_id"] for k in kicked} and len(kicked) == 5, (code, data, kicked))
        base.ok("lurk.auto_announce", bool(wait_outbox(mock_port, "g-lurk", lambda ts: any("自动移出 1 人" in t and rem2["id"] in t for t in ts))), base.outbox_texts(mock_port, "g-lurk")[-3:])
        history = db_rows("SELECT value FROM kv WHERE feature='lurker' AND key='history:g-lurk'")
        base.ok("lurk.history_has_auto", bool(history) and "auto_kick" in history[-1][0], bool(history))

        # lurker 1.0.1：list.rows_per_image 分页、pace.burst/rest_seconds 节奏、warn.escalate 到期自动移出
        seeded_lurker_members = json.loads(json.dumps(members))
        now_ms2 = int(time.time() * 1000)
        extra_members = []
        for i in range(1, 9):
            extra_members.append({"user": {"id": f"u-page{i}", "name": f"u-page{i}"}, "nick": f"u-page{i}",
                                  "roles": [{"id": "MEMBER", "name": "MEMBER"}],
                                  "joined_at": now_ms2 - 120 * 86400000, "last_sent_at": now_ms2 - 90 * 86400000, "level": 1, "title": ""})
        base.http_json(f"http://127.0.0.1:{mock_port}/mock/members", {"members": extra_members})
        cfg_plugin("lurker", {
            "enabled": True, "days": 30, "min_messages": 1, "newcomer_days": 0, "exempt": [], "managers": "staff", "admins": ["u-admin"],
            "list": {"rows_per_image": 3},
            "pace": {"interval_seconds": 0, "burst": 2, "rest_seconds": 1, "max_per_run": 10},
            "warn": {"grace_days": 3, "mode": "mention", "batch": 20, "pause_seconds": 0,
                     "text": ["{at} 提醒 {days}"], "digest_text": ["{names} {days}"], "private_text": ["私聊 {days}"], "escalate": False},
            "auto": {"enabled": False, "groups": [], "weekdays": [], "time": "00:00", "warn": True,
                     "max_kicks": 10, "max_ratio": 90, "announce": True, "announce_text": ["自动移出 {count} 人：{names}"]},
        })
        base.send_event(mock_port, "g-lurk-page", "!潜水", user="u-admin", message_id="lurk-page-scan")
        base.ok("lurk.rows_per_image_paginates", bool(base.wait_until(lambda: sum(1 for t in base.outbox_texts(mock_port, "g-lurk-page") if "潜水名单" in t) >= 3, 8)), base.outbox_texts(mock_port, "g-lurk-page"))
        page_msgs = [t for t in base.outbox_texts(mock_port, "g-lurk-page") if "潜水名单" in t]
        first_page_rows = sum(1 for line in page_msgs[0].splitlines() if line[:1].isdigit() and ". " in line)
        base.ok("lurk.first_page_row_limit", first_page_rows == 3, page_msgs[0])
        base.send_event(mock_port, "g-lurk-page", "!潜水 踢 1-3", user="u-admin")
        base.ok("lurk.pace_plan_three", bool(wait_outbox(mock_port, "g-lurk-page", lambda ts: any("将移出 3 人" in t for t in ts))))
        t_kick0 = time.time()
        base.send_event(mock_port, "g-lurk-page", "!潜水 确认", user="u-admin")
        base.ok("lurk.pace_burst_rest_applied", bool(wait_outbox(mock_port, "g-lurk-page", lambda ts: any("已移出 3 人" in t for t in ts), 15)) and (time.time() - t_kick0) >= 0.9, round(time.time() - t_kick0, 2))

        # warn.escalate：只踢被提醒过且到期未冒泡的人
        esc_members = [
            {"user": {"id": "u-es1", "name": "u-es1"}, "nick": "u-es1", "roles": [{"id": "MEMBER", "name": "MEMBER"}],
             "joined_at": now_ms2 - 120 * 86400000, "last_sent_at": now_ms2 - 90 * 86400000, "level": 1, "title": ""},
            {"user": {"id": "u-es2", "name": "u-es2"}, "nick": "u-es2", "roles": [{"id": "MEMBER", "name": "MEMBER"}],
             "joined_at": now_ms2 - 120 * 86400000, "last_sent_at": now_ms2 - 90 * 86400000, "level": 1, "title": ""},
        ]
        base.http_json(f"http://127.0.0.1:{mock_port}/mock/members", {"members": esc_members})
        cfg_plugin("lurker", {
            "enabled": True, "days": 30, "min_messages": 1, "newcomer_days": 0,
            "pace": {"interval_seconds": 0, "burst": 0, "rest_seconds": 0, "max_per_run": 10},
            "warn": {"grace_days": 0, "mode": "mention", "batch": 20, "pause_seconds": 0,
                     "text": ["{at} 提醒 {days}"], "digest_text": ["{names} {days}"], "private_text": ["私聊 {days}"], "escalate": True},
            "auto": {"enabled": False, "groups": [], "weekdays": [], "time": "00:00", "warn": False,
                     "max_kicks": 10, "max_ratio": 90, "announce": False, "announce_text": ["自动移出 {count} 人：{names}"]},
        })
        base.send_event(mock_port, "g-lurk-esc", "!潜水", user="u-admin")
        base.ok("lurk.escalate_scan", bool(wait_outbox(mock_port, "g-lurk-esc", lambda ts: any("潜水名单" in t for t in ts))))
        base.send_event(mock_port, "g-lurk-esc", "!潜水 提醒 1", user="u-admin")
        ok_esc_warn = wait_outbox(mock_port, "g-lurk-esc", lambda ts: any("已提醒 1 人" in t and "自动移出" in t for t in ts))
        base.ok("lurk.escalate_warn_registered", bool(ok_esc_warn), base.outbox_texts(mock_port, "g-lurk-esc")[-3:])
        tasks_now = cget("/api/tasks").get("tasks", [])
        lurk_tasks = [t for t in tasks_now if t.get("feature") == "lurker"]
        base.ok("lurk.tick_task_exists_for_escalate", bool(lurk_tasks), tasks_now)
        for t in lurk_tasks:
            cpost(f"/api/tasks/{t['id']}/run", {})
        def es1_kicked():
            ks = {k.get("user_id") for k in base.mock_state(mock_port).get("kicked", [])}
            return "u-es1" in ks
        base.ok("lurk.warn_escalate_kicks_warned_after_grace", bool(base.wait_until(es1_kicked, 25)), base.mock_state(mock_port).get("kicked", []))
        base.ok("lurk.warn_escalate_spares_unwarned", "u-es2" not in {k.get("user_id") for k in base.mock_state(mock_port).get("kicked", [])})
        # escalate=False 时提醒不进入待移出队列
        cfg_plugin("lurker", {"warn": {"grace_days": 0, "mode": "mention", "batch": 20, "pause_seconds": 0,
                                      "text": ["{at} 提醒 {days}"], "digest_text": ["{names} {days}"], "private_text": ["私聊 {days}"], "escalate": False}})
        base.http_json(f"http://127.0.0.1:{mock_port}/mock/members", {"members": esc_members})
        base.send_event(mock_port, "g-lurk-esc2", "!潜水", user="u-admin")
        base.ok("lurk.no_escalate_scan", bool(wait_outbox(mock_port, "g-lurk-esc2", lambda ts: any("潜水名单" in t for t in ts))))
        base.send_event(mock_port, "g-lurk-esc2", "!潜水 提醒 1", user="u-admin")
        base.ok("lurk.no_escalate_warn", bool(wait_outbox(mock_port, "g-lurk-esc2", lambda ts: any("已提醒 1 人" in t for t in ts))))
        for t in [t for t in cget("/api/tasks").get("tasks", []) if t.get("feature") == "lurker"]:
            cpost(f"/api/tasks/{t['id']}/run", {})
        time.sleep(2.0)
        base.ok("lurk.warn_escalate_false_never_auto_kicks", "u-es2" not in {k.get("user_id") for k in base.mock_state(mock_port).get("kicked", [])})
        base.http_json(f"http://127.0.0.1:{mock_port}/mock/members", {"members": seeded_lurker_members})
        # --- 词云 ---
        cfg_plugin("wordcloud", {"enabled": True, "limit": 20, "vertical": False, "width": 320, "height": 240,
                                 "font_path": "", "font_family": "", "max_msg": 5000})
        for idx, (uid, text) in enumerate([("u1", "人工智能 机器学习 深度学习"), ("u2", "人工智能 大模型 机器学习"),
                                            ("u1", "人工智能 大模型 智能体"), ("u2", "大模型 应用 人工智能")]):
            base.send_event(mock_port, "g-wc", text, user=uid, message_id=f"wc-msg-{idx}")
        time.sleep(0.4)
        base.send_event(mock_port, "g-wc", "!词云 本群 今日", user="u1", message_id="wc-cmd-1")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-wc") if "wordcloud.png" in m.get("content", "")]) >= 1, 20)
        base.ok("wordcloud.group_today_image", bool(ok), base.outbox_items(mock_port, "g-wc")[-1:])
        png_files = list((root / "data/plugins/wordcloud/out").glob("*/wordcloud.png"))
        base.ok("wordcloud.png_valid", bool(png_files) and png_files[0].read_bytes()[:8] == bytes([137,80,78,71,13,10,26,10]) and png_files[0].stat().st_size > 500, [(f.stat().st_size if f.exists() else 0) for f in png_files])
        try:
            from PIL import Image as _PILImage
            _im = _PILImage.open(png_files[0]).convert("RGB")
            _bg = _im.getpixel((0, 0))
            _ink = sum(1 for px in _im.get_flattened_data() if px != _bg)
            base.ok("wordcloud.png_has_ink", _ink > 1000, f"bg={_bg} ink={_ink} size={_im.size}")
        except ImportError:
            pass
        before_wc = len([m for m in base.outbox_items(mock_port, "g-wc") if "wordcloud.png" in m.get("content", "")])
        base.send_event(mock_port, "g-wc", "今日词云", user="u1", message_id="wc-unprefixed-1")
        time.sleep(1.0)
        base.ok("wordcloud.unprefixed_blocked_by_global_prefix",
                len([m for m in base.outbox_items(mock_port, "g-wc") if "wordcloud.png" in m.get("content", "")]) == before_wc)
        base.send_event(mock_port, "g-wc", "!今日词云", user="u1", message_id="wc-legacy-1")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-wc") if "wordcloud.png" in m.get("content", "")]) >= 2, 20)
        base.ok("wordcloud.legacy_phrase_prefixed", bool(ok))
        base.send_event(mock_port, "g-wc", "!我的近7天词云", user="u2", message_id="wc-mine-1")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-wc") if "wordcloud.png" in m.get("content", "")]) >= 3, 20)
        base.ok("wordcloud.mine_cross_group", bool(ok))
        base.send_event(mock_port, "g-wc", "!跨群总词云", user="u1", message_id="wc-all-1")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-wc") if "wordcloud.png" in m.get("content", "")]) >= 4, 20)
        base.ok("wordcloud.cross_group", bool(ok))
        base.send_event(mock_port, "g-wc-empty", "!词云 本群 昨日", user="u1", message_id="wc-empty-1")
        base.ok("wordcloud.empty_state", bool(wait_outbox(mock_port, "g-wc-empty", lambda ts: any("没有聊天记录" in t for t in ts))), base.outbox_texts(mock_port, "g-wc-empty"))
        wc_log = (root / "logs/plugin-wordcloud.log").read_text(errors="replace") if (root / "logs/plugin-wordcloud.log").exists() else ""
        base.ok("wordcloud.top_words_logged", "top 人工智能" in wc_log and "模型" in wc_log and "学习" in wc_log, wc_log[-300:])
        # --- 回执对账失败、告警计数、失败页与重试恢复 ---
        base.mock_fault(mock_port, "code120", 1)
        base.send_event(mock_port, "g-rcpt", "!echo failed-rcpt", user="u1", message_id="rcpt-fail-1")
        def failed_receipt():
            rows = db_rows("SELECT receipt_id, status FROM receipts WHERE text='failed-rcpt'")
            return rows[0] if rows and rows[0][1] == "failed" else None
        failed = base.wait_until(failed_receipt, 15, 0.2)
        base.ok("receipts.failure_detected", bool(failed), db_rows("SELECT receipt_id,status,detail,reconcile_attempts FROM receipts WHERE text='failed-rcpt'"))
        audit_failed = db_rows("SELECT COUNT(*) FROM audit WHERE action='receipt.failed' AND detail LIKE ?", (f"%{failed[0]}%",))[0][0] if failed else 0
        base.ok("receipts.failed_audited", audit_failed >= 1, audit_failed)
        state_now = cget("/api/state")
        base.ok("receipts.failed_in_state", state_now.get("receipts_summary", {}).get("failed", 0) >= 1, state_now.get("receipts_summary"))
        code, listing = base.http_json(api + "/api/receipts?status=failed&limit=20&t=" + token)
        base.ok("receipts.failed_listed", code == 200 and any(r.get("receipt_id") == failed[0] for r in listing.get("receipts", [])), (code, listing))
        base.send_event(mock_port, "g-rcpt", "failed-rcpt", user="bot-1", message_id="rcpt-self-1")
        time.sleep(0.3)
        code, retried = cpost(f"/api/receipts/{failed[0]}/retry", {})
        base.ok("receipts.retry_recovers", code == 200 and retried.get("ok") and retried.get("receipt", {}).get("status") == "sent" and retried.get("receipt", {}).get("detail") == "reconciled", (code, retried))
        audit_reconciled = db_rows("SELECT COUNT(*) FROM audit WHERE action='receipt.reconciled' AND detail LIKE ?", (f"%{failed[0]}%",))[0][0]
        base.ok("receipts.retry_audited", audit_reconciled >= 1, audit_reconciled)
        state_after = cget("/api/state")
        base.ok("receipts.failed_count_drops", state_after.get("receipts_summary", {}).get("failed", 0) == 0, state_after.get("receipts_summary"))
        base.ok("receipts.retry_no_duplicate_outbox", "failed-rcpt" not in base.outbox_texts(mock_port, "g-rcpt"), base.outbox_texts(mock_port, "g-rcpt"))
        # --- 复读机：全媒体、同人闸、中断、延迟取消与延时发送 ---
        def set_repeater(**extra):
            cfg = {"enabled": True, "delay": {"mode": "off", "fixed_ms": 0, "min_ms": 0, "max_ms": 0},
                   "min_times": 2, "probability": 1.0, "cooldown_seconds": 0, "max_delay_ms": 3000,
                   "max_chars": 200, "allow_same_user": False, "ignore_commands": True, "allow_media": True,
                   "interrupt_probability": 0.0, "interrupt_texts": ["打断复读", "打断施法"], "remember_hours": 24}
            cfg.update(extra)
            cfg_plugin("repeater", cfg)
        set_repeater()
        base.send_event(mock_port, "g-rep-face", "", content='<face id="14"/>', user="fa", message_id="rep-f1")
        base.send_event(mock_port, "g-rep-face", "", content='<face id="14"/>', user="fb", message_id="rep-f2")
        base.ok("repeater.face_echo", bool(base.wait_until(lambda: any('<face id="14"/>' in m.get("content", "") for m in base.outbox_items(mock_port, "g-rep-face")), 8)), base.outbox_items(mock_port, "g-rep-face"))
        base.send_event(mock_port, "g-rep-mface", "", content='<mface emoji_id="e1" summary="[doge]"/>', user="ma", message_id="rep-m1")
        base.send_event(mock_port, "g-rep-mface", "", content='<mface emoji_id="e1" summary="[doge]"/>', user="mb", message_id="rep-m2")
        base.ok("repeater.mface_echo", bool(base.wait_until(lambda: any("<mface" in m.get("content", "") and 'emoji_id="e1"' in m.get("content", "") for m in base.outbox_items(mock_port, "g-rep-mface")), 8)), base.outbox_items(mock_port, "g-rep-mface"))
        base.send_event(mock_port, "g-rep-img", "", content='<img src="https://x.test/a.png?token=1"/>', user="ia", message_id="rep-i1")
        base.send_event(mock_port, "g-rep-img", "", content='<img src="https://x.test/a.png?token=2"/>', user="ib", message_id="rep-i2")
        base.ok("repeater.image_fingerprint_ignores_query", bool(base.wait_until(lambda: any("<img" in m.get("content", "") and "token=2" in m.get("content", "") for m in base.outbox_items(mock_port, "g-rep-img")), 8)), base.outbox_items(mock_port, "g-rep-img"))
        base.send_event(mock_port, "g-rep-same", "同人复读", user="sa", message_id="rep-s1")
        base.send_event(mock_port, "g-rep-same", "同人复读", user="sa", message_id="rep-s2")
        time.sleep(0.5)
        base.ok("repeater.same_user_blocked", not base.outbox_texts(mock_port, "g-rep-same"), base.outbox_texts(mock_port, "g-rep-same"))
        base.send_event(mock_port, "g-rep-same", "同人复读", user="sb", message_id="rep-s3")
        base.ok("repeater.other_user_completes", bool(wait_outbox(mock_port, "g-rep-same", lambda ts: "同人复读" in ts)), base.outbox_texts(mock_port, "g-rep-same"))
        set_repeater(probability=0.0, interrupt_probability=1.0)
        base.send_event(mock_port, "g-rep-int", "打断测试句", user="xa", message_id="rep-x1")
        base.send_event(mock_port, "g-rep-int", "打断测试句", user="xb", message_id="rep-x2")
        base.ok("repeater.interrupt_independent", bool(wait_outbox(mock_port, "g-rep-int", lambda ts: any("打断" in t for t in ts))), base.outbox_texts(mock_port, "g-rep-int"))
        set_repeater(delay={"mode": "fixed", "fixed_ms": 1200, "min_ms": 0, "max_ms": 0})
        base.send_event(mock_port, "g-rep-delay", "延迟复读内容", user="da", message_id="rep-d1")
        base.send_event(mock_port, "g-rep-delay", "延迟复读内容", user="db", message_id="rep-d2")
        time.sleep(0.25)
        base.send_event(mock_port, "g-rep-delay", "另一句话打断", user="dc", message_id="rep-d3")
        time.sleep(1.6)
        base.ok("repeater.delayed_repeat_canceled", not any("延迟复读内容" in t for t in base.outbox_texts(mock_port, "g-rep-delay")), base.outbox_texts(mock_port, "g-rep-delay"))
        set_repeater(delay={"mode": "fixed", "fixed_ms": 500, "min_ms": 0, "max_ms": 0})
        base.send_event(mock_port, "g-rep-ok", "延时成功", user="oa", message_id="rep-o1")
        base.send_event(mock_port, "g-rep-ok", "延时成功", user="ob", message_id="rep-o2")
        started = time.time()
        ok = wait_outbox(mock_port, "g-rep-ok", lambda ts: "延时成功" in ts, 5)
        elapsed = time.time() - started
        base.ok("repeater.delayed_repeat_delivers", bool(ok) and elapsed >= 0.3, (ok, round(elapsed, 2)))
        # --- 二维码 ---
        def newest_qr_files():
            files = list((root / "data/plugins/qr_scan/out").glob("*/qr.png"))
            files.sort(key=lambda p: p.stat().st_mtime_ns)
            return files
        before_qr_imgs = len([m for m in base.outbox_items(mock_port, "g-qr-gen") if "qr.png" in m.get("content", "")])
        base.send_event(mock_port, "g-qr-gen", "!生成二维码 https://example.test/path", user="u1", message_id="qr-gen-1")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-qr-gen") if "qr.png" in m.get("content", "")]) > before_qr_imgs, 10)
        qr_files = newest_qr_files()
        base.ok("qr.generate_image", bool(ok) and len(qr_files) >= 1 and qr_files[-1].stat().st_size > 300, [(f.name, f.stat().st_size) for f in qr_files[-2:]])
        SITE["qr"] = qr_files[-1].read_bytes()
        qr_url = f"{site}/qr.png"
        base.send_event(mock_port, "g-qr-scan", "", content=f'<img src="{qr_url}" name="qr.png"/>!扫码', user="u1", message_id="qr-scan-1")
        base.ok("qr.scan_single", bool(wait_outbox(mock_port, "g-qr-scan", lambda ts: "https://example.test/path" in ts)), base.outbox_texts(mock_port, "g-qr-scan"))
        base.send_event(mock_port, "g-qr-bare", "!生成二维码 github.com/araea", user="u1", message_id="qr-bare-1")
        ok = base.wait_until(lambda: any("已补全协议头" in t and "https://github.com/araea" in t for t in base.outbox_texts(mock_port, "g-qr-bare")), 10)
        base.ok("qr.generate_bare_domain", bool(ok), base.outbox_texts(mock_port, "g-qr-bare"))
        base.send_event(mock_port, "g-qr-long", "!生成二维码 " + "中" * 2500, user="u1", message_id="qr-long-1")
        base.ok("qr.generate_too_long", bool(wait_outbox(mock_port, "g-qr-long", lambda ts: any("内容太长" in t for t in ts))), base.outbox_texts(mock_port, "g-qr-long")[-1:])
        base.send_event(mock_port, "g-qr-empty", "!生成二维码", user="u1", message_id="qr-empty-1")
        base.ok("qr.generate_empty_hint", bool(wait_outbox(mock_port, "g-qr-empty", lambda ts: any("没有可以转成二维码的内容" in t for t in ts))))
        base.send_event(mock_port, "g-qr-quote", "QUOTED-CONTENT", user="u1", message_id="qr-text-1")
        before_q = len([m for m in base.outbox_items(mock_port, "g-qr-quote") if "qr.png" in m.get("content", "")])
        base.send_event(mock_port, "g-qr-quote", "", content='<quote id="qr-text-1"/>!生成二维码', user="u1", message_id="qr-quote-1")
        base.ok("qr.generate_from_quote", bool(base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-qr-quote") if "qr.png" in m.get("content", "")]) > before_q, 10)))
        before_img = len(newest_qr_files())
        base.send_event(mock_port, "g-qr-m1", "!生成二维码 ONE-CODE", user="u1", message_id="qr-m1")
        base.wait_until(lambda: len(newest_qr_files()) > before_img, 10)
        f1 = newest_qr_files()[-1].read_bytes()
        time.sleep(0.02)
        before_img = len(newest_qr_files())
        base.send_event(mock_port, "g-qr-m2", "!生成二维码 TWO-CODE", user="u1", message_id="qr-m2")
        base.wait_until(lambda: len(newest_qr_files()) > before_img, 10)
        f2 = newest_qr_files()[-1].read_bytes()
        p1 = WORK / "qr1.png"; p2 = WORK / "qr2.png"; pj = WORK / "qrmulti.png"
        p1.write_bytes(f1); p2.write_bytes(f2)
        subprocess.run(["ffmpeg", "-y", "-hide_banner", "-loglevel", "error", "-i", str(p1), "-i", str(p2), "-filter_complex", "hstack=inputs=2", str(pj)], check=True)
        SITE["qrmulti"] = pj.read_bytes()
        base.send_event(mock_port, "g-qr-multi", "", content=f'<img src="{site}/qrmulti.png" name="multi.png"/>!扫码', user="u1", message_id="qr-multi-1")
        ok = base.wait_until(lambda: any("识别到 2 个二维码" in t and "ONE-CODE" in t and "TWO-CODE" in t for t in base.outbox_texts(mock_port, "g-qr-multi")), 20)
        base.ok("qr.scan_multiple", bool(ok), base.outbox_texts(mock_port, "g-qr-multi"))
        base.wait_until(lambda: any("qr-mark-1.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-qr-multi")), 8)
        marks = [m for m in base.outbox_items(mock_port, "g-qr-multi") if "qr-mark-1.png" in m.get("content", "")]
        mark_files = list((root / "data/plugins/qr_scan/out").glob("*/qr-mark-1.png"))
        base.ok("qr.annotate_multi", len(marks) == 1 and len(mark_files) >= 1 and mark_files[-1].stat().st_size > 1000, (len(marks), [f.stat().st_size for f in mark_files]))
        base.send_event(mock_port, "g-qr-none", "", content=f'<img src="{site}/pic.png"/>!扫码', user="u1", message_id="qr-none-1")
        base.ok("qr.scan_no_code", bool(wait_outbox(mock_port, "g-qr-none", lambda ts: any("没有识别到二维码" in t for t in ts))))
        base.send_event(mock_port, "g-qr-qscan", "", content=f'<img src="{qr_url}" name="qr.png"/>', user="u1", message_id="qr-img-1")
        base.send_event(mock_port, "g-qr-qscan", "", content='<quote id="qr-img-1"/>!二维码', user="u1", message_id="qr-qscan-1")
        base.ok("qr.either_scans_quote", bool(wait_outbox(mock_port, "g-qr-qscan", lambda ts: any("https://example.test/path" in t for t in ts))), base.outbox_texts(mock_port, "g-qr-qscan"))
        # --- AI 资讯：卡片图推送与引用卡片序号提取 ---
        cfg_plugin("ai_news", {
            "enabled": True, "interval_seconds": 3600, "targets": ["group:g-card"], "feeds": [],
            "max_items": 5, "title": "卡片测试", "include_summary": True, "aihot_enabled": True,
            "aihot_base": site, "mode": "selected", "window": "24h", "category": "", "limit": 10,
            "dedupe_days": 14, "fold_same_event": True, "realtime_enabled": True, "poll_seconds": 3600,
            "quiet_start": "", "quiet_end": "", "resets_enabled": True, "schedule_enabled": True,
            "card_enabled": True, "card_max_items": 4, "card_theme": "light", "card_scale": 1.0,
        })
        news_manifest = json.loads((ROOT / "crates/plugins/ai-news/manifest.json").read_text(encoding="utf-8"))
        news_poll_confirm = next((a.get("confirm", "") for p in news_manifest.get("panels", []) if p.get("id") == "news_console" for a in p.get("actions", []) if a.get("id") == "poll_now"), "")
        code, data = cpost("/api/plugins/ai_news/panel/news_console/action/poll_now", {"confirm": news_poll_confirm, "params": {}})
        base.ok("news_card.poll_action", code == 200 and data.get("result", {}).get("ok"), (code, data))
        card_item = base.wait_until(lambda: next((m for m in base.outbox_items(mock_port, "g-card") if "ai-news.png" in m.get("content", "")), None), 20)
        card_files = list((root / "data/plugins/ai_news/out/cards").glob("card-*.png")) if (root / "data/plugins/ai_news/out/cards").exists() else []
        base.ok("news_card.image_sent", bool(card_item) and card_item.get("content", "").count("<img") == 1 and len(card_files) >= 1 and card_files[-1].stat().st_size > 5000, (bool(card_item), [f.stat().st_size for f in card_files]))
        cid = card_item["id"] if card_item else ""
        base.send_event(mock_port, "g-card", "", content=f'<quote id="{cid}"/>0', user="u1", message_id="extract-all-1")
        ok = base.wait_until(lambda: any("卡片头条测试" in t and "第二条资讯标题" in t and "https://aihot.example/items/card-1" in t and "https://aihot.example/items/card-2" in t for t in base.outbox_texts(mock_port, "g-card")), 10)
        base.ok("news_card.extract_all", bool(ok), base.outbox_texts(mock_port, "g-card")[-2:])
        base.send_event(mock_port, "g-card", "", content=f'<quote id="{cid}"/>2', user="u2", message_id="extract-one-1")
        ok = base.wait_until(lambda: any("第二条资讯标题" in t and "卡片头条测试" not in t and "https://aihot.example/items/card-2" in t for t in base.outbox_texts(mock_port, "g-card")), 10)
        base.ok("news_card.extract_single", bool(ok), base.outbox_texts(mock_port, "g-card")[-2:])
        before_miss = len(base.outbox_texts(mock_port, "g-card"))
        base.send_event(mock_port, "g-card", "", content='<quote id="not-a-card"/>1', user="u1", message_id="extract-miss")
        time.sleep(0.9)
        after_miss = base.outbox_texts(mock_port, "g-card")
        base.ok("news_card.extract_missing_card", len(after_miss) == before_miss and all("没有找到这张卡片" not in t for t in after_miss[before_miss:]), after_miss[-2:])
        kv_cards = db_rows("SELECT value FROM kv WHERE feature='ai_news' AND key='cards'")
        base.ok("news_card.mapping_persisted", bool(kv_cards) and cid in kv_cards[-1][0], bool(kv_cards))
        base.send_event(mock_port, "g-card", "!ai资讯", user="u1", message_id="news-cmd-1")
        base.ok("news_card.command_items", bool(wait_outbox(mock_port, "g-card", lambda ts: any("卡片头条测试" in t and "第二条资讯标题" in t for t in ts))), base.outbox_texts(mock_port, "g-card")[-2:])
        base.send_event(mock_port, "g-card", "!ai热点 1", user="u1", message_id="news-hot-1")
        base.ok("news_card.command_hot_detail", bool(base.wait_until(lambda: any("<img" in m.get("content", "") and "ai-news-doc.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-card")), 15)), base.outbox_texts(mock_port, "g-card")[-3:])
        base.send_event(mock_port, "g-card", "!ai日报", user="u1", message_id="doc-1")
        ok = base.wait_until(lambda: any("ai-news-doc.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-card")), 20)
        doc_files = list((root / "data/plugins/ai_news/out/cards").glob("doc-*.png")) if (root / "data/plugins/ai_news/out/cards").exists() else []
        base.ok("news_doc.daily_card", bool(ok) and len(doc_files) >= 1 and doc_files[-1].stat().st_size > 3000, (bool(ok), [f.stat().st_size for f in doc_files]))
        base.send_event(mock_port, "g-card", "!ai价格榜", user="u1", message_id="doc-2")
        ok = base.wait_until(lambda: sum(1 for m in base.outbox_items(mock_port, "g-card") if "ai-news-doc.png" in m.get("content", "")) >= 2, 20)
        doc_files = list((root / "data/plugins/ai_news/out/cards").glob("doc-*.png"))
        base.ok("news_doc.price_board_card", bool(ok) and len(doc_files) >= 2, len(doc_files))
        base.send_event(mock_port, "g-card", "!ai重置 Codex", user="u1", message_id="doc-3")
        ok = base.wait_until(lambda: sum(1 for m in base.outbox_items(mock_port, "g-card") if "ai-news-doc.png" in m.get("content", "")) >= 3, 20)
        base.ok("news_doc.resets_card", bool(ok), base.outbox_texts(mock_port, "g-card")[-2:])
        # --- Markdown 转图 ---
        cfg_plugin("markdown", {"enabled": True, "theme": "light", "width": 560, "font_size": 18,
                                "image_scale": 1.0, "page_height": 900, "max_pages": 3, "max_chars": 5000, "keep_line_breaks": True})
        md = "# 标题测试\n\n- 列表一\n- 列表二\n\n**粗体** 与 代码样式 和 [链接](https://example.com)\n\n| 列A | 列B |\n|---|---|\n| 1 | 2 |"
        base.send_event(mock_port, "g-md", "!md " + md, user="u1", message_id="md-1")
        ok = base.wait_until(lambda: any("page-1.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-md")), 15)
        md_files = list((root / "data/plugins/markdown/out/md").glob("*/page-1.png")) if (root / "data/plugins/markdown/out/md").exists() else []
        base.ok("markdown.render_image", bool(ok) and len(md_files) >= 1 and md_files[-1].stat().st_size > 5000, (bool(ok), [f.stat().st_size for f in md_files]))
        if md_files:
            raw = md_files[-1].read_bytes()
            w, h = struct.unpack(">II", raw[16:24])
            base.ok("markdown.png_dimensions", w == 560 and 300 <= h <= 900, (w, h))
        base.send_event(mock_port, "g-md-q", "# 引用标题\n\n引用段落内容", user="u1", message_id="md-src-1")
        base.send_event(mock_port, "g-md-q", "", content='<quote id="md-src-1"/>!md', user="u1", message_id="md-q-1")
        base.ok("markdown.quoted_source", bool(base.wait_until(lambda: any("page-1.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-md-q")), 15)))
        long_md = "\n\n".join(["## 第%d段\n\n这是一段用于分页测试的较长正文内容，包含中文与 English words 以便检查换行与分页估算。" % i for i in range(1, 41)])
        base.send_event(mock_port, "g-md-long", "!md " + long_md, user="u1", message_id="md-long-1")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-md-long") if "page-" in m.get("content", "")]) >= 3, 25)
        pages = [m for m in base.outbox_items(mock_port, "g-md-long") if "page-" in m.get("content", "")]
        base.ok("markdown.pagination_capped", bool(ok) and len(pages) == 3 and any("已渲染前 3 页" in t for t in base.outbox_texts(mock_port, "g-md-long")), (len(pages), base.outbox_texts(mock_port, "g-md-long")[-2:]))
        base.send_event(mock_port, "g-md-empty", "!md", user="u1", message_id="md-empty-1")
        base.ok("markdown.empty_usage", bool(wait_outbox(mock_port, "g-md-empty", lambda ts: any("把 Markdown 渲染成图" in t for t in ts))), base.outbox_texts(mock_port, "g-md-empty"))
        # --- GLES 打印包合并、速查与上次重发 ---
        base.send_event(mock_port, "g-gles-pre", "!排序打印 状态", user="u1", message_id="gles-pre-1")
        cfg_plugin("gles", {
            "enabled": True, "site_url": site, "access_token": SITE["gles_token"],
            "subscriptions": [{"name": "打印包", "recipients": [{"target": "red:group:g-gles", "name": "打印包", "enabled": True}]}],
            "reminders_enabled": False, "shift_report_enabled": False,
            "poll_seconds": 600, "command_scope": "any", "summary_image": False,
            "pdf_attachments": True, "print_pack": True, "print_pack_push": True,
            "print_copies": 2, "print_single_page_two": True, "pdf_keep_days": 14,
        })
        now_ts = int(time.time())
        SITE["report"] = {"report": {
            "orders": [
                {"head": {"id": "o1", "board": "B1", "outbound": "OB1", "created": now_ts, "status": "1", "pdf_supplier": "供A", "suppliers": ["供A"]},
                 "pdf_sources": [{"id": "p1", "name": "排序单1.pdf", "supplier": "供A", "board": "B1", "outbound": "OB1"}]},
                {"head": {"id": "o2", "board": "B2", "outbound": "OB2", "created": now_ts, "status": "1", "pdf_supplier": "供A", "suppliers": ["供A"]},
                 "pdf_sources": [{"id": "p2", "name": "排序单2.pdf", "supplier": "供A", "board": "B2", "outbound": "OB2"}]},
            ],
            "deliveries": [
                {"head": {"id": "d1", "shipped": False, "pdf_supplier": "供A"},
                 "pdf_sources": [{"id": "p3", "name": "配送单1.pdf", "supplier": "供A"}]},
            ],
        }}
        SITE["pdfs"] = {"p1": make_pdf("ORDER-ONE", 1), "p2": make_pdf("ORDER-TWO", 2), "p3": make_pdf("DELIVERY", 1)}
        SITE["guide"] = make_pdf("GUIDE", 1)
        base.send_event(mock_port, "g-gles", "!排序打印 状态", user="u1", message_id="gles-status-1")
        base.ok("gles.print_status", bool(wait_outbox(mock_port, "g-gles", lambda ts: any("待出库 3 份：排序单 2 · 配送单 1" in t for t in ts))), base.outbox_texts(mock_port, "g-gles"))
        base.send_event(mock_port, "g-gles", "!排序打印", user="u1", message_id="gles-print-1")
        ok = wait_outbox(mock_port, "g-gles", lambda ts: any("已按「新单」合并 3 份待出库纸单" in t for t in ts), 20)
        pack_dir = WORK / "download" / "知微纸单" / "打印包"
        pack_files = sorted(pack_dir.glob("知微打印包-*.pdf")) if pack_dir.exists() else []
        base.ok("gles.print_pack_merged", bool(ok) and len(pack_files) >= 1 and pack_files[-1].stat().st_size > 1000, (ok, [f.stat().st_size for f in pack_files], base.outbox_texts(mock_port, "g-gles")[-2:]))
        summary = [t for t in base.outbox_texts(mock_port, "g-gles") if "已按「新单」合并" in t][-1] if ok else ""
        base.ok("gles.print_pack_summary", "排序单每份 2 份，配送单固定 1 份" in summary and "包含：board 2 份、delivery 1 份" in summary and "排序速查" not in summary, summary)
        if pack_files:
            info = subprocess.check_output(["pdfinfo", str(pack_files[-1])], text=True)
            pages = next((int(line.split(":")[1]) for line in info.splitlines() if line.startswith("Pages:")), 0)
            base.ok("gles.print_pack_pages", pages == 7, (pages, info[:200]))
            raw = pack_files[-1].read_bytes()
            txt = subprocess.check_output(["pdftotext", str(pack_files[-1]), "-"], text=True)
            base.ok("gles.print_pack_contains_sources", all(x in txt for x in ["ORDER-ONE", "ORDER-TWO", "DELIVERY"]) and "GUIDE" not in txt, (len(raw), txt[:120]))
        pack_msgs = [m for m in base.outbox_items(mock_port, "g-gles") if "application/pdf" in str(m) or "知微打印包" in m.get("content", "")]
        file_msgs = [m for m in base.outbox_items(mock_port, "g-gles") if "<file" in m.get("content", "")]
        base.ok("gles.print_pack_sent_to_chat", len(file_msgs) >= 1, len(file_msgs))
        count_before_resend = len(base.outbox_items(mock_port, "g-gles"))
        base.send_event(mock_port, "g-gles", "!排序打印 上次", user="u1", message_id="gles-print-2")
        base.ok("gles.print_resend_last", bool(wait_outbox(mock_port, "g-gles", lambda ts: any("已重发最近的打印包" in t for t in ts))) and len(base.outbox_items(mock_port, "g-gles")) > count_before_resend, base.outbox_texts(mock_port, "g-gles")[-2:])
        base.send_event(mock_port, "g-gles", "!排序打印 新", user="u1", message_id="gles-print-3")
        base.ok("gles.print_unprinted_now_empty", bool(wait_outbox(mock_port, "g-gles", lambda ts: any("当前没有尚未合包的待出库" in t for t in ts))), base.outbox_texts(mock_port, "g-gles")[-2:])
        saved = {}
        now_ms_val = int(time.time() * 1000)
        paper_root = WORK / "download" / "知微纸单"
        for f in (paper_root / "2026-12").glob("*.pdf") if (paper_root / "2026-12").exists() else []:
            stt = f.stat()
            saved[f.name] = {"mtime": stt.st_mtime_ns // 1000000, "size": stt.st_size, "printed_at": now_ms_val,
                             "pinned_until": 0, "manual_unprinted": False, "source": "cv81", "sha256": ""}
        (paper_root / ".zhimei-print-state.json").write_text(json.dumps({"version": 1, "files": saved, "packs": {}}), encoding="utf-8")
        base.send_event(mock_port, "g-gles", "!排序打印 补打", user="u1", message_id="gles-print-4")
        base.ok("gles.print_reprint_packed", bool(wait_outbox(mock_port, "g-gles", lambda ts: any("已按「补打」合并 3 份待出库纸单" in t for t in ts))), base.outbox_texts(mock_port, "g-gles")[-2:])
        base.send_event(mock_port, "g-gles2", "!排序打印 全部 配送单", user="u1", message_id="gles-print-d1")
        base.send_event(mock_port, "g-gles2", "!排序打印 全部 配送单", user="u1", message_id="gles-print-d2")
        ok = base.wait_until(lambda: any("已按「全部」发送 1 份纸单（单份不合并）" in t for t in base.outbox_texts(mock_port, "g-gles2")), 15)
        base.ok("gles.print_filter_delivery", bool(ok), base.outbox_texts(mock_port, "g-gles2")[-2:])
        guide_files = list(pack_dir.glob("知微打印包-*.pdf")) if pack_dir.exists() else []
        base.ok("gles.print_files_pruned", len(guide_files) >= 1 and len(guide_files) <= 8, len(guide_files))
        import urllib.request
        req = urllib.request.Request(api + "/api/plugins/lurker/panel/lurker_page/page?t=" + token)
        with urllib.request.urlopen(req, timeout=10) as resp:
            page_html = resp.read().decode()
            page_csp = resp.headers.get("Content-Security-Policy", "")
        base.ok("lurker.resource_panel_served", "潜水清理工作台" in page_html and "confirm_kick" in page_html and "default-src 'none'" in page_csp and "connect-src 'self'" in page_csp, (len(page_html), page_csp[:80]))
        # --- 网页截图 ---
        cfg_plugin("webshot", {"enabled": True, "viewport_width": 480, "slice_height": 600, "max_height": 600,
                               "device_scale_factor": 1.0, "timeout_seconds": 20, "ignore_domains": ["ignore.test"],
                               "manual_channels": [], "dedup_window_seconds": 600, "block_walled_sites": True,
                               "skip_official_bots": True, "allow_private_hosts": True})
        base.send_event(mock_port, "g-web", f"!截图 {site}/page", user="u1", message_id="web-man-1")
        ok = base.wait_until(lambda: any("shot.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web")), 20)
        web_files = list((root / "data/plugins/webshot/out/shot").glob("shot-*.png")) if (root / "data/plugins/webshot/out/shot").exists() else []
        base.ok("webshot.manual_capture", bool(ok) and len(web_files) >= 1 and web_files[-1].stat().st_size > 2000, (bool(ok), [f.stat().st_size for f in web_files]))
        if web_files:
            raw = web_files[-1].read_bytes()
            w, h = struct.unpack(">II", raw[16:24])
            # 短页按正文实际高度出图（不再被旧视口下限撑到 600 留下底部空白）
            base.ok("webshot.manual_dimensions", w == 480 and 120 <= h < 420, (w, h))
        base.send_event(mock_port, "g-web-q", f"看看这个 {site}/page?q=1", user="u1", message_id="web-src-1")
        base.send_event(mock_port, "g-web-q", "", content='<quote id="web-src-1"/>!截图', user="u1", message_id="web-q-1")
        base.ok("webshot.manual_from_quote", bool(base.wait_until(lambda: any("shot.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-q")), 20)))
        base.send_event(mock_port, "g-web-empty", "!截图", user="u1", message_id="web-empty-1")
        base.ok("webshot.manual_usage", bool(wait_outbox(mock_port, "g-web-empty", lambda ts: any("用法：截图" in t for t in ts))), base.outbox_texts(mock_port, "g-web-empty"))
        base.send_event(mock_port, "g-web-auto", f"分享链接 {site}/page?auto=1", user="u1", message_id="web-auto-1")
        ok = base.wait_until(lambda: any("shot.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-auto")), 20)
        base.ok("webshot.auto_capture", bool(ok), base.outbox_items(mock_port, "g-web-auto"))
        base.send_event(mock_port, "g-web-auto", f"再发 {site}/page?auto=1", user="u1", message_id="web-auto-2")
        time.sleep(0.5)
        base.ok("webshot.dedupe_same_user", len([m for m in base.outbox_items(mock_port, "g-web-auto") if "shot.png" in m.get("content", "")]) == 1)
        base.send_event(mock_port, "g-web-auto", f"别人转发 {site}/page?auto=1", user="u2", message_id="web-auto-3")
        time.sleep(0.5)
        base.ok("webshot.dedupe_other_user_merge", len([m for m in base.outbox_items(mock_port, "g-web-auto") if "shot.png" in m.get("content", "")]) == 1)
        base.send_event(mock_port, "g-web-auto", f"新链接 {site}/page?auto=2", user="u1", message_id="web-auto-4")
        ok = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-web-auto") if "shot.png" in m.get("content", "")]) >= 2, 20)
        base.ok("webshot.distinct_url_captures", bool(ok))
        # code=120 带引用被拒 -> 去掉引用自动重试一次成功；连续两次被拒 -> 确定性失败发文字链接兜底
        base.mock_fault(mock_port, "code120", 1)
        base.send_event(mock_port, "g-web-reply", f"!截图 {site}/page?reply=1", user="u1", message_id="web-rep-1")
        ok_reply = base.wait_until(lambda: any("shot.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-reply")), 20)
        time.sleep(0.6)
        rep_items = base.outbox_items(mock_port, "g-web-reply")
        base.ok("webshot.reply_rejected_retries_without_reply", bool(ok_reply) and len([m for m in rep_items if "shot.png" in m.get("content", "")]) == 1 and not any("原链接" in m.get("content", "") for m in rep_items), [m.get("content", "")[:80] for m in rep_items])
        base.mock_fault(mock_port, "code120", 2)
        base.send_event(mock_port, "g-web-fail", f"!截图 {site}/page?fail=1", user="u1", message_id="web-fail-1")
        ok_fb = base.wait_until(lambda: any("原链接" in m.get("content", "") and "/page?fail=1" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-fail")), 20)
        fb_items = base.outbox_items(mock_port, "g-web-fail")
        base.ok("webshot.deterministic_failure_sends_link_text_fallback", bool(ok_fb) and not any("shot.png" in m.get("content", "") for m in fb_items), [m.get("content", "")[:120] for m in fb_items])
        base.send_event(mock_port, "g-web-ignore", "http://ignore.test/page", user="u1", message_id="web-ignore-1")
        time.sleep(0.5)
        base.ok("webshot.ignored_domain_skipped", not base.outbox_items(mock_port, "g-web-ignore"), base.outbox_items(mock_port, "g-web-ignore"))
        # 整页截图：CDP 量高 + 按 slice_height 切片，实际高度超出单屏
        def png_size(path):
            raw = Path(path).read_bytes()
            if raw[:4] == bytes([137, 80, 78, 71]) and raw[12:16] == b"IHDR":
                return struct.unpack(">II", raw[16:24])
            return (0, 0)
        shot_dir = root / "data/plugins/webshot/out/shot"
        cfg_plugin("webshot", {"enabled": True, "full_page": True, "viewport_width": 480, "slice_height": 1200,
                               "max_height": 30000, "max_image_kb": 2500, "quality": 80, "timeout_seconds": 30,
                               "ignore_domains": ["ignore.test"], "manual_channels": [], "dedup_window_seconds": 600,
                               "block_walled_sites": True, "skip_official_bots": True, "allow_private_hosts": True})
        before_tall = set(shot_dir.glob("shot-*")) if shot_dir.exists() else set()
        base.send_event(mock_port, "g-web-tall", f"!截图 {site}/page-tall", user="u1", message_id="web-tall-1")
        ok_tall = base.wait_until(lambda: any("p03.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-tall")), 30)
        new_tall = sorted(set(shot_dir.glob("shot-*")) - before_tall) if shot_dir.exists() else []
        dims_tall = [png_size(f) for f in new_tall]
        base.ok("webshot.fullpage_sliced", bool(ok_tall) and len(new_tall) == 3 and all(f.suffix == ".png" for f in new_tall), (bool(ok_tall), [f.name for f in new_tall]))
        base.ok("webshot.fullpage_dimensions", len(dims_tall) == 3 and all(w == 480 for w, _ in dims_tall)
                and sum(h for _, h in dims_tall) == 3520 and all(0 < h <= 1200 for _, h in dims_tall), dims_tall)
        # 100vh 首屏不再在放大视口后膨胀；短页不再被强制拉到 1800 高而留下底部空白
        before_vh = set(shot_dir.glob("shot-*")) if shot_dir.exists() else set()
        base.send_event(mock_port, "g-web-vh", f"!截图 {site}/page-vh", user="u1", message_id="web-vh-1")
        ok_vh = base.wait_until(lambda: any("p02.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-vh")), 30)
        new_vh = sorted(set(shot_dir.glob("shot-*")) - before_vh) if shot_dir.exists() else []
        dims_vh = [png_size(f) for f in new_vh]
        base.ok("webshot.vh_page_exact_height", bool(ok_vh) and len(new_vh) == 2 and all(w == 480 for w, _ in dims_vh)
                and sum(h for _, h in dims_vh) == 1900 and all(0 < h <= 1200 for _, h in dims_vh), dims_vh)
        before_short = set(shot_dir.glob("shot-*")) if shot_dir.exists() else set()
        base.send_event(mock_port, "g-web-short", f"!截图 {site}/page-short", user="u1", message_id="web-short-1")
        ok_short = base.wait_until(lambda: any("shot.png" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-short")), 30)
        new_short = sorted(set(shot_dir.glob("shot-*")) - before_short) if shot_dir.exists() else []
        dims_short = [png_size(f) for f in new_short]
        base.ok("webshot.short_page_no_blank", bool(ok_short) and len(new_short) == 1 and dims_short == [(480, 180)], dims_short)
        before_black = set(shot_dir.glob("shot-*")) if shot_dir.exists() else set()
        base.send_event(mock_port, "g-web-black", f"!截图 {site}/page-black", user="u1", message_id="web-black-1")
        ok_black = base.wait_until(lambda: any("截图跳过：页面没有可显示内容" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-black")), 30)
        new_black = sorted(set(shot_dir.glob("shot-*")) - before_black) if shot_dir.exists() else []
        base.ok("webshot.blank_black_page_skipped", bool(ok_black) and not new_black and not any("<img" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-black")), (base.outbox_texts(mock_port, "g-web-black"), [f.name for f in new_black]))
        # 普通网页分享卡（XML 实体转义）自动截图；预览图不顶上；合并转发卡片跳过
        card_web = f'<satori-qq:json data="{{&quot;app&quot;:&quot;com.tencent.tuwen.lua&quot;,&quot;meta&quot;:{{&quot;news&quot;:{{&quot;preview&quot;:&quot;https://img.example/preview.png&quot;,&quot;jumpUrl&quot;:&quot;{site}/page?card=1&quot;,&quot;title&quot;:&quot;普通网页卡&quot;}}}}}}"/>'
        base.send_event(mock_port, "g-web-card", "", content=card_web, user="u1", message_id="web-card-1")
        ok_card = base.wait_until(lambda: any("<img" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-card")), 30)
        base.ok("webshot.ordinary_card_screenshot", bool(ok_card), base.outbox_items(mock_port, "g-web-card"))
        base.send_event(mock_port, "g-web-fwd", "", content='<message forward id="fwd-skip-1"/>', user="u1", message_id="web-fwd-1")
        time.sleep(1.0)
        base.ok("webshot.forward_card_skipped", not base.outbox_items(mock_port, "g-web-fwd"), base.outbox_items(mock_port, "g-web-fwd"))
        # 压缩降质：PNG 超预算时自动转 JPEG 压到 max_image_kb 内
        cfg_plugin("webshot", {"enabled": True, "full_page": True, "viewport_width": 480, "slice_height": 1400,
                               "max_height": 30000, "max_image_kb": 60, "quality": 80, "timeout_seconds": 30,
                               "ignore_domains": ["ignore.test"], "manual_channels": [], "dedup_window_seconds": 600,
                               "block_walled_sites": True, "skip_official_bots": True, "allow_private_hosts": True})
        before_noise = set(shot_dir.glob("shot-*")) if shot_dir.exists() else set()
        base.send_event(mock_port, "g-web-noise", f"!截图 {site}/page-noise", user="u1", message_id="web-noise-1")
        ok_noise = base.wait_until(lambda: any(".jpg" in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-noise")), 30)
        new_noise = sorted(set(shot_dir.glob("shot-*")) - before_noise) if shot_dir.exists() else []
        base.ok("webshot.fullpage_compress_jpeg", bool(ok_noise) and len(new_noise) >= 1 and all(f.suffix == ".jpg" for f in new_noise),
                (bool(ok_noise), [(f.name, f.stat().st_size) for f in new_noise]))
        base.ok("webshot.fullpage_compress_budget", bool(new_noise) and all(f.stat().st_size <= 60 * 1024 for f in new_noise),
                [(f.name, f.stat().st_size) for f in new_noise])
        # webshot 1.1.2：fold_images 多图折叠阈值
        cfg_plugin("webshot", {"enabled": True, "full_page": True, "viewport_width": 480, "slice_height": 1200,
                               "max_height": 30000, "max_image_kb": 2500, "quality": 80, "timeout_seconds": 30,
                               "fold_images": 2, "ignore_domains": ["ignore.test"], "manual_channels": [],
                               "dedup_window_seconds": 600, "block_walled_sites": True, "skip_official_bots": True})
        base.send_event(mock_port, "g-web-fold", f"!截图 {site}/page-tall?fold=1", user="u1", message_id="web-fold-1")
        ok_fold = base.wait_until(lambda: any('<message forward="true">' in m.get("content", "") for m in base.outbox_items(mock_port, "g-web-fold")), 30)
        fwd_msgs = [m for m in base.outbox_items(mock_port, "g-web-fold") if '<message forward="true">' in m.get("content", "")]
        plain_imgs = [m for m in base.outbox_items(mock_port, "g-web-fold") if "<img" in m.get("content", "") and '<message forward' not in m.get("content", "")]
        base.ok("webshot.fold_images_folds_over_threshold", bool(ok_fold) and len(fwd_msgs) == 1 and fwd_msgs[0].get("content", "").count("<img") >= 2 and not plain_imgs, [m.get("content", "")[:120] for m in base.outbox_items(mock_port, "g-web-fold")])
        cfg_plugin("webshot", {"fold_images": 10})
        base.send_event(mock_port, "g-web-nofold", f"!截图 {site}/page-tall?fold=0", user="u1", message_id="web-nofold-1")
        ok_nofold = base.wait_until(lambda: len([m for m in base.outbox_items(mock_port, "g-web-nofold") if "<img" in m.get("content", "")]) >= 2, 30)
        nf_fwd = [m for m in base.outbox_items(mock_port, "g-web-nofold") if '<message forward' in m.get("content", "")]
        base.ok("webshot.fold_images_below_threshold_stays_plain", bool(ok_nofold) and not nf_fwd, [m.get("content", "")[:120] for m in base.outbox_items(mock_port, "g-web-nofold")])
        # --- video_parse / song / oai / ambient ---
        cfg_plugin("song", {
            "enabled": True, "model": "mock/mock-chat", "candidates": 5, "max_seconds": 600,
            "timeout_seconds": 10, "llm_api_base": site + "/llm", "llm_api_key": "sk-song-test",
            "search_api": site + "/song/search", "spi_api": site + "/song/spi",
            "sources": ["bilibili"],
        })
        before_song_lines = len(ytdlp_log.read_text().splitlines()) if ytdlp_log.exists() else 0
        base.send_event(mock_port, "g-song", "!点歌 晴天", user="u1", message_id="song-1")
        ok = base.wait_until(lambda: any("<video" in m.get("content", "") for m in base.outbox_items(mock_port, "g-song")), 20)
        song_lines = ytdlp_log.read_text().splitlines()[before_song_lines:] if ytdlp_log.exists() else []
        base.ok("song.pick_and_deliver", bool(ok) and any("BV1TEST00002" in l for l in song_lines) and not any("BV1TEST00001" in l for l in song_lines), song_lines[-2:])
        os.makedirs(root / "data/plugins/song/out", exist_ok=True)
        base.send_event(mock_port, "g-song-ex", "", content=f'<video src="{site}/song-video.mp4" name="我的歌.mp4"/>', user="u1", message_id="song-v1")
        base.send_event(mock_port, "g-song-ex", "", content='<quote id="song-v1"/>!导出音频', user="u1", message_id="song-ex-1")
        ok = base.wait_until(lambda: any("<file" in m.get("content", "") and "我的歌.m4a" in m.get("content", "") for m in base.outbox_items(mock_port, "g-song-ex")), 25)
        base.wait_until(lambda: not (root / "data/plugins/song/out").exists() or not list((root / "data/plugins/song/out").glob("export-*")), 5)
        leftovers = list((root / "data/plugins/song/out").glob("export-*")) if (root / "data/plugins/song/out").exists() else []
        base.ok("song.export_audio_file", bool(ok) and len(leftovers) == 0, (base.outbox_texts(mock_port, "g-song-ex"), leftovers))
        base.send_event(mock_port, "g-song-no", "普通文字", user="u1", message_id="song-v2")
        base.send_event(mock_port, "g-song-no", "", content='<quote id="song-v2"/>!导出音频', user="u1", message_id="song-ex-2")
        base.ok("song.export_requires_video", bool(wait_outbox(mock_port, "g-song-no", lambda ts: any("引用的消息里没有视频" in t for t in ts))), base.outbox_texts(mock_port, "g-song-no"))
        base.send_event(mock_port, "g-song-no", "!导出音频", user="u1", message_id="song-ex-3")
        base.ok("song.export_requires_quote", bool(wait_outbox(mock_port, "g-song-no", lambda ts: any("没有引用消息" in t for t in ts))), base.outbox_texts(mock_port, "g-song-no"))

        # song 1.1：多音源（网易云直链/回退）与登录 Cookie
        cfg_plugin("song", {
            "enabled": True, "candidates": 5, "max_seconds": 600, "timeout_seconds": 10,
            "llm_api_base": "", "sources": ["bilibili", "netease"],
            "search_api": site + "/song/search", "spi_api": site + "/song/spi",
            "netease_api": site + "/netease/search", "netease_media_api": site + "/netease/outer?id=",
            "bilibili_cookie": "SESSDATA=test", "netease_cookie": "MUSIC_U=test",
        })
        base.send_event(mock_port, "g-song-login", "!点歌 登录", user="u1", message_id="song-login-1")
        login_ok = base.wait_until(lambda: any("点歌音源" in t and "B站（已登录）" in t and "网易云（已登录）" in t and "SESSDATA" not in t and "MUSIC_U" not in t for t in base.outbox_texts(mock_port, "g-song-login")), 12)
        base.ok("song.login_status_without_cookie_leak", bool(login_ok), base.outbox_texts(mock_port, "g-song-login"))
        base.send_event(mock_port, "g-song-net", "!点歌 晴天", user="u1", message_id="song-net-1")
        net_ok = base.wait_until(lambda: any("<file" in m.get("content", "") and "晴天 - 周杰伦.mp3" in m.get("content", "") for m in base.outbox_items(mock_port, "g-song-net")), 20)
        base.ok("song.netease_direct_audio", bool(net_ok), base.outbox_texts(mock_port, "g-song-net"))
        base.send_event(mock_port, "g-song-netlink", "!点歌 https://music.163.com/song?id=42", user="u1", message_id="song-net-2")
        link_ok = base.wait_until(lambda: any("<file" in m.get("content", "") and "网易云-42.mp3" in m.get("content", "") for m in base.outbox_items(mock_port, "g-song-netlink")), 20)
        base.ok("song.netease_direct_link", bool(link_ok), base.outbox_texts(mock_port, "g-song-netlink"))
        # 网易云返回非音频 → 回退 B 站取片
        base.send_event(mock_port, "g-song-netfb", "!点歌 坏歌", user="u1", message_id="song-net-3")
        fb_ok = base.wait_until(lambda: any("<video" in m.get("content", "") for m in base.outbox_items(mock_port, "g-song-netfb")), 30)
        fb_texts = base.outbox_texts(mock_port, "g-song-netfb")
        base.ok("song.netease_bad_audio_falls_back_to_bilibili", bool(fb_ok) and not any(".mp3" in t for t in fb_texts), fb_texts)
        # B 站登录 Cookie 传给搜索接口
        cfg_plugin("song", {
            "enabled": True, "candidates": 5, "max_seconds": 600, "timeout_seconds": 10,
            "llm_api_base": site + "/llm", "llm_api_key": "sk-song-test", "sources": ["bilibili"],
            "search_api": site + "/song/search-auth", "spi_api": site + "/song/spi",
            "bilibili_cookie": "SESSDATA=test",
        })
        base.send_event(mock_port, "g-song-auth", "!点歌 晴天", user="u1", message_id="song-auth-1")
        auth_ok = base.wait_until(lambda: any("<video" in m.get("content", "") for m in base.outbox_items(mock_port, "g-song-auth")), 30)
        base.ok("song.bilibili_login_cookie_sent", bool(auth_ok), base.outbox_texts(mock_port, "g-song-auth"))


        cfg_plugin("oai", {
            "enabled": True, "agent_default_model": "mock/mock-chat", "agent_default_thinking": "max",
            "agent_owner_only": False, "request_timeout_seconds": 60, "plain_text_max_chars": 120,
            "image_enabled": True, "image_scale": 2.0, "show_trace_footer": True, "admins": [],
            "providers": {"mock": {"api_base": site + "/v1", "api_key": "sk-config-key", "models": ["mock-chat"]}},
        })
        def oai_card_msgs(channel, label_part, since=0):
            return [m.get("content", "") for m in base.outbox_items(mock_port, channel)[since:] if "<img" in m.get("content", "") and label_part in m.get("content", "")]

        since_help = len(base.outbox_items(mock_port, "g-oai"))
        base.send_event(mock_port, "g-oai", "oai", user="u1", message_id="oai-help-1")
        help_cards = base.wait_until(lambda: oai_card_msgs("g-oai", "AI房间速查.png", since_help) or None, 25)
        time.sleep(0.5)
        help_after = [m.get("content", "") for m in base.outbox_items(mock_port, "g-oai")[since_help:]]
        base.ok("oai.help", bool(help_cards) and not any("知微 AI 房间" in t for t in help_after), help_after[-3:])
        legacy_saved = json.loads((oai_dir / "config.json").read_text())
        room_names = {a.get("name") for a in legacy_saved.get("agents", [])}
        base.ok("oai.legacy_config_preserved", "旧房间" in room_names and "管家大人" in room_names and legacy_saved.get("default_model") == "deepseek/deepseek-flash", (room_names, legacy_saved.get("default_model")))
        base.send_event(mock_port, "g-oai", f"oai mock {site}/v1 sk-oai-test-123456789", user="u1", message_id="oai-connect-1")
        base.ok("oai.connect_provider", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已接上供应商 mock" in t for t in ts))), base.outbox_texts(mock_port, "g-oai"))
        saved = json.loads((oai_dir / "config.json").read_text())
        base.ok("oai.connect_persisted_private", saved.get("local_providers", {}).get("mock", {}).get("api_key") == "sk-oai-test-123456789" and ((oai_dir / "config.json").stat().st_mode & 0o777) == 0o600, oct((oai_dir / "config.json").stat().st_mode & 0o777))
        since_models = len(base.outbox_items(mock_port, "g-oai"))
        base.send_event(mock_port, "g-oai", "/%", user="u1", message_id="oai-models-1")
        models_cards = base.wait_until(lambda: oai_card_msgs("g-oai", "可用模型.png", since_models) or None, 25)
        base.ok("oai.models_list", bool(models_cards), base.outbox_texts(mock_port, "g-oai")[-2:])
        since_rooms = len(base.outbox_items(mock_port, "g-oai"))
        base.send_event(mock_port, "g-oai", "/#", user="u1", message_id="oai-list-1")
        room_cards = base.wait_until(lambda: oai_card_msgs("g-oai", "房间列表.png", since_rooms) or None, 25)
        base.ok("oai.room_list", bool(room_cards), base.outbox_texts(mock_port, "g-oai")[-2:])
        since_single = len(base.outbox_items(mock_port, "g-oai"))
        for idx, sym in enumerate(("#", "＃", "%", "％")):
            base.send_event(mock_port, "g-oai", sym, user="u1", message_id=f"oai-single-sym-{idx}")
        time.sleep(1.0)
        single_msgs = base.outbox_items(mock_port, "g-oai")[since_single:]
        base.ok("oai.single_symbol_not_triggered", not single_msgs, single_msgs)
        base.send_event(mock_port, "g-oai", "##测试 默认 你是测试助手", user="u1", message_id="oai-create-1")
        base.ok("oai.create_room", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已创建房间 测试" in t for t in ts))), base.outbox_texts(mock_port, "g-oai")[-2:])
        base.send_event(mock_port, "g-oai", "测试 你好世界", user="u1", message_id="oai-chat-1")
        base.ok("oai.chat_reply", bool(base.wait_until(lambda: any("回答：你好世界" in t for t in base.outbox_texts(mock_port, "g-oai")), 10)), base.outbox_texts(mock_port, "g-oai")[-2:])
        saved = json.loads((oai_dir / "config.json").read_text())
        test_room = next((a for a in saved.get("agents", []) if a.get("name") == "测试"), {})
        hist = test_room.get("public_history", [])
        base.ok("oai.chat_history_persisted", len(hist) >= 2 and hist[-1].get("content") == "回答：你好世界", hist[-2:])
        base.send_event(mock_port, "g-oai", "测试%思考 high", user="u1", message_id="oai-think-1")
        base.ok("oai.set_thinking", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("思考强度已设为：high" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "测试%思考", user="u1", message_id="oai-think-2")
        base.ok("oai.view_thinking", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("当前思考强度：high" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "测试%模型 mock/mock-reasoner", user="u1", message_id="oai-model-1")
        base.ok("oai.set_model", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("模型已设为：mock/mock-reasoner" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "测试%模型 默认", user="u1", message_id="oai-model-2")
        base.ok("oai.reset_model", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已改回跟随默认模型" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "测试$ 这是新提示", user="u1", message_id="oai-prompt-1")
        base.ok("oai.set_prompt", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("系统提示词已更新" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "测试/$", user="u1", message_id="oai-prompt-2")
        base.ok("oai.view_prompt", bool(wait_outbox(mock_port, "g-oai", lambda ts: any(t == "这是新提示" for t in ts))), base.outbox_texts(mock_port, "g-oai")[-2:])
        base.send_event(mock_port, "g-oai", "测试/*", user="u1", message_id="oai-hist-1")
        base.ok("oai.view_history", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("1. [用户]" in t and "你好世界" in t for t in ts))), base.outbox_texts(mock_port, "g-oai")[-2:])
        base.send_event(mock_port, "g-oai", "测试'1 改写的问题", user="u1", message_id="oai-edit-1")
        base.ok("oai.edit_history", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已修改 1 条历史内容" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "测试/1", user="u1", message_id="oai-hist-2")
        base.ok("oai.view_history_entry", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("改写的问题" in t for t in ts))))
        before_regen = cnt_text(mock_port, "g-oai", "回答：")
        base.send_event(mock_port, "g-oai", "测试~", user="u1", message_id="oai-regen-1")
        base.ok("oai.regenerate", bool(base.wait_until(lambda: cnt_text(mock_port, "g-oai", "回答：") > before_regen, 8)), (before_regen, base.outbox_texts(mock_port, "g-oai")[-2:]))
        base.send_event(mock_port, "g-oai", "测试-1", user="u1", message_id="oai-del-1")
        base.ok("oai.delete_history_entry", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已删除 1 条历史" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "旧房间/*", user="u1", message_id="oai-legacy-1")
        base.ok("oai.legacy_history_view", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("旧历史问题" in t and "旧历史回答" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "旧房间 新问题", user="u1", message_id="oai-legacy-2")
        ok = base.wait_until(lambda: any("回答：新问题" in t for t in base.outbox_texts(mock_port, "g-oai")), 10)
        oai_reqs = [r for r in SITE.get("llm_requests", []) if r.get("path") == "/v1/chat/completions"]
        last_req = oai_reqs[-1]["body"] if oai_reqs else {}
        ctx_texts = " ".join(str(m.get("content", "")) for m in last_req.get("messages", []))
        base.ok("oai.legacy_history_used_in_context", bool(ok) and "旧历史问题" in ctx_texts and "旧历史回答" in ctx_texts, ctx_texts[:200])
        base.send_event(mock_port, "g-oai", "测试-*", user="u1", message_id="oai-clear-1")
        base.ok("oai.clear_history", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已清空 测试 的公共历史" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "-#测试", user="u1", message_id="oai-rm-1")
        base.ok("oai.delete_room", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("已删除房间 测试" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "oai 用 mock/mock-reasoner", user="u1", message_id="oai-use-1")
        base.ok("oai.use_model", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("默认模型已切换为：mock/mock-reasoner" in t for t in ts))))
        base.send_event(mock_port, "g-oai", "oai 用 默认", user="u1", message_id="oai-use-2")
        base.ok("oai.use_default_model", bool(wait_outbox(mock_port, "g-oai", lambda ts: any("默认模型已切换为：mock/mock-chat" in t for t in ts))))

        def manual_self_event(channel, text, mid):
            code, data = base.http_json(f"http://127.0.0.1:{mock_port}/mock/event", {
                "group_id": channel, "channel_id": channel, "user_id": "bot-1",
                "manual_self": True, "text": text, "message_id": mid,
            })
            if code != 200:
                raise AssertionError(f"manual_self event failed: {code} {data}")
            return data

        manual_self_event("g-oai-self", "oai", "oai-ms-help")
        base.ok("oai.manual_self_help", bool(base.wait_until(lambda: oai_card_msgs("g-oai-self", "AI房间速查.png") or None, 25)), base.outbox_texts(mock_port, "g-oai-self"))
        manual_self_event("g-oai-self", "!#", "oai-ms-list")
        base.ok("oai.manual_self_prefix_list", bool(base.wait_until(lambda: oai_card_msgs("g-oai-self", "房间列表.png") or None, 25)), base.outbox_texts(mock_port, "g-oai-self"))
        manual_self_event("g-oai-self-models", "!%", "oai-ms-models")
        base.ok("oai.manual_self_prefix_models", bool(base.wait_until(lambda: oai_card_msgs("g-oai-self-models", "可用模型.png") or None, 25)), base.outbox_texts(mock_port, "g-oai-self-models"))
        manual_self_event("g-oai-self", "oai 用mock/mock-reasoner", "oai-ms-use")
        base.ok("oai.manual_self_use_no_space", bool(wait_outbox(mock_port, "g-oai-self", lambda ts: any("默认模型已切换为：mock/mock-reasoner" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-self"))
        manual_self_event("g-oai-self", "oai 用 默认", "oai-ms-use-reset")
        base.ok("oai.manual_self_use_reset", bool(wait_outbox(mock_port, "g-oai-self", lambda ts: any("默认模型已切换为：mock/mock-chat" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-self"))
        manual_self_event("g-oai-self-bad", "oai 胡言乱语", "oai-ms-unknown")
        base.ok("oai.unknown_input_guides", bool(wait_outbox(mock_port, "g-oai-self-bad", lambda ts: any("没看懂 oai 指令" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-self-bad"))
        base.send_event(mock_port, "g-oai-cmd", "##前缀（全角描述） 默认 提示", user="u1", message_id="oai-prefix-create")
        base.ok("oai.create_fullwidth_parens_prefix", bool(wait_outbox(mock_port, "g-oai-cmd", lambda ts: any("已创建房间 前缀" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-cmd"))
        base.send_event(mock_port, "g-oai-cmd", "!前缀 你好", user="u1", message_id="oai-prefix-chat")
        base.ok("oai.prefixed_room_chat", bool(wait_outbox(mock_port, "g-oai-cmd", lambda ts: any("回答：你好" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-cmd"))
        base.send_event(mock_port, "g-oai-cmd", "-#不存在房", user="u1", message_id="oai-prefix-missing")
        base.ok("oai.delete_missing_guides", bool(wait_outbox(mock_port, "g-oai-cmd", lambda ts: any("没有找到房间「不存在房」" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-cmd"))
        base.send_event(mock_port, "g-oai-cmd", "!-#前缀", user="u1", message_id="oai-prefix-delete")
        base.ok("oai.prefixed_delete_room", bool(wait_outbox(mock_port, "g-oai-cmd", lambda ts: any("已删除房间 前缀" in t for t in ts), 10)), base.outbox_texts(mock_port, "g-oai-cmd"))

        cfg_plugin("ambient", {
            "enabled": True, "groups": ["g-amb"], "private": False, "private_users": [], "talk": "normal",
            "gate_model": "mock/mock-chat", "gate_fast": True, "reply_model": "mock/mock-chat",
            "thinking": "off", "temperature": 0.7, "score_threshold": 55, "context_turns": 10,
            "cooldown_seconds": 0, "max_per_hour": 100, "aliases": ["阿微"], "preferred_name": "小微",
            "summon_command": "/搭话", "memory_enabled": True,
        })
        base.ok("ambient.persona_preserved", (amb_dir / "persona.md").exists() and "测试人格" in (amb_dir / "persona.md").read_text() and (amb_dir / "rules.md").exists(), sorted(p.name for p in amb_dir.iterdir()))
        base.send_event(mock_port, "g-amb", "今天天气不错", user="u1", message_id="amb-1")
        ok = base.wait_until(lambda: any("回答：" in t for t in base.outbox_texts(mock_port, "g-amb")), 12)
        amb_state = json.loads((amb_dir / "state.json").read_text()) if (amb_dir / "state.json").exists() else {}
        recent = amb_state.get("chats", {}).get("g:g-amb", {}).get("recent", [])
        base.ok("ambient.gate_reply", bool(ok), base.outbox_texts(mock_port, "g-amb"))
        base.ok("ambient.window_persisted", len(recent) >= 2 and any(r.get("text") == "今天天气不错" for r in recent) and any(r.get("role") == "assistant" for r in recent), recent)
        amb_reqs = [r for r in SITE.get("llm_requests", []) if r.get("path") == "/v1/chat/completions"]
        persona_used = any("测试人格" in " ".join(str(m.get("content", "")) for m in r.get("body", {}).get("messages", []) if m.get("role") == "system") for r in amb_reqs)
        base.ok("ambient.persona_read_from_data", persona_used)
        before = cnt_text(mock_port, "g-amb", "回答：")
        base.send_event(mock_port, "g-amb", "安静一点", user="u1", message_id="amb-2")
        time.sleep(1.0)
        base.ok("ambient.gate_below_threshold_silent", cnt_text(mock_port, "g-amb", "回答：") == before, base.outbox_texts(mock_port, "g-amb"))
        base.send_event(mock_port, "g-amb", "", content='<at id="bot-1"/>你好', user="u1", message_id="amb-at-1")
        base.ok("ambient.explicit_at_reply", bool(base.wait_until(lambda: cnt_text(mock_port, "g-amb", "回答：") > before, 10)))
        before = cnt_text(mock_port, "g-amb", "回答：")
        base.send_event(mock_port, "g-amb", "阿微 在吗", user="u1", message_id="amb-alias-1")
        base.ok("ambient.alias_reply", bool(base.wait_until(lambda: cnt_text(mock_port, "g-amb", "回答：") > before, 10)))
        before = cnt_text(mock_port, "g-amb", "回答：")
        base.send_event(mock_port, "g-amb", "!搭话 说说看", user="u1", message_id="amb-cmd-1")
        base.ok("ambient.summon_command_reply", bool(base.wait_until(lambda: cnt_text(mock_port, "g-amb", "回答：") > before, 10)))
        base.send_event(mock_port, "g-amb-other", "别群说话", user="u1", message_id="amb-other-1")
        time.sleep(0.8)
        base.ok("ambient.other_group_silent", not base.outbox_items(mock_port, "g-amb-other"), base.outbox_items(mock_port, "g-amb-other"))


        # --- keyword_guard 1.0.1 接通键回归 ---
        def mock_actions_state():
            return base.http_json(f"http://127.0.0.1:{mock_port}/mock/actions")[1]
        cfg_plugin("keyword_guard", {
            "enabled": True, "rules": [{"match": "kg默认禁词"}], "default_action": "mute", "mute_seconds": 180,
            "notice": "命中提示 {keyword} {action}", "notice_seconds": 0, "repeat_seconds": 60,
            "exempt_staff": True, "exempt_users": [], "ignore_users": [], "managers": "staff", "admins": [],
        })
        base.send_event(mock_port, "g-kg-a", "这里有 kg默认禁词", user="u2", message_id="kg-a-1")
        muted_list = base.wait_until(lambda: [m for m in mock_actions_state().get("muted", []) if m.get("user_id") == "u2"], 8)
        base.ok("keyword.default_action_and_mute_seconds", bool(muted_list) and muted_list[0].get("duration") == 180000, muted_list)
        base.ok("keyword.notice_template_and_action_label", bool(wait_outbox(mock_port, "g-kg-a", lambda ts: any("命中提示 kg默认禁词 禁言" in t for t in ts))), base.outbox_texts(mock_port, "g-kg-a"))
        mutes_before_owner = len(mock_actions_state().get("muted", []))
        base.send_event(mock_port, "g-kg-staff", "这里有 kg默认禁词", user="u-owner", message_id="kg-a-owner1")
        time.sleep(0.6)
        base.ok("keyword.exempt_staff_true_skips_owner", len(mock_actions_state().get("muted", [])) == mutes_before_owner, mock_actions_state().get("muted"))
        cfg_plugin("keyword_guard", {"exempt_staff": False, "ignore_users": ["u-ign"]})
        base.send_event(mock_port, "g-kg-staff", "这里有 kg默认禁词", user="u-owner", message_id="kg-a-owner2")
        base.ok("keyword.exempt_staff_false_mutes_owner", bool(base.wait_until(lambda: any(m.get("user_id") == "u-owner" and m.get("duration") == 180000 for m in mock_actions_state().get("muted", [])), 8)), mock_actions_state().get("muted"))
        base.send_event(mock_port, "g-kg-ign", "这里有 kg默认禁词", user="u-ign", message_id="kg-a-ign")
        time.sleep(0.6)
        base.ok("keyword.ignore_users_skips", not any(m.get("user_id") == "u-ign" for m in mock_actions_state().get("muted", [])), mock_actions_state().get("muted"))

        # 管理指令权限 managers=admin
        cfg_plugin("keyword_guard", {"managers": "admin", "admins": ["u-boss"]})
        before_mgr = len(base.outbox_texts(mock_port, "g-kg-mgr"))
        base.send_event(mock_port, "g-kg-mgr", "!违禁词 添加 kg指令新词 recall", user="u-owner", message_id="kg-cmd-denied2")
        base.ok("keyword.managers_admin_denies_staff", bool(base.wait_until(lambda: len(base.outbox_texts(mock_port, "g-kg-mgr")) > before_mgr, 6)) and any("管理员名单" in t for t in base.outbox_texts(mock_port, "g-kg-mgr")), base.outbox_texts(mock_port, "g-kg-mgr"))
        base.send_event(mock_port, "g-kg-mgr", "!违禁词 添加 kg指令新词 recall", user="u-boss", message_id="kg-cmd-ok")
        base.ok("keyword.admins_can_add_rule", bool(wait_outbox(mock_port, "g-kg-mgr", lambda ts: any("已添加规则：kg指令新词" in t for t in ts))), base.outbox_texts(mock_port, "g-kg-mgr"))

        # notice_seconds 定时撤回 + repeat_seconds 窗口
        cfg_plugin("keyword_guard", {
            "rules": [{"match": "kg定时撤回词", "action": "remind", "message": "临时提示 {keyword}"}, {"match": "kg抑制词", "action": "remind", "message": "抑制提示句"}],
            "notice_seconds": 1, "repeat_seconds": 2, "ignore_users": [],
        })
        base.send_event(mock_port, "g-kg-b", "kg定时撤回词", user="u3", message_id="kg-b-1")
        notice_item = base.wait_until(lambda: next((m for m in base.outbox_items(mock_port, "g-kg-b") if "临时提示 kg定时撤回词" in m.get("content", "")), None), 8)
        base.ok("keyword.timed_notice_sent", bool(notice_item and notice_item.get("id")), notice_item)
        base.ok("keyword.notice_auto_recalled", bool(notice_item and base.wait_until(lambda: notice_item["id"] in base.mock_state(mock_port)["deleted"], 8)), base.mock_state(mock_port).get("deleted"))
        base.send_event(mock_port, "g-kg-c", "kg抑制词", user="u4", message_id="kg-c-1")
        base.ok("keyword.repeat_first_hits", bool(wait_outbox(mock_port, "g-kg-c", lambda ts: cnt_text(mock_port, "g-kg-c", "抑制提示句") >= 1)))
        base.send_event(mock_port, "g-kg-c", "kg抑制词", user="u4", message_id="kg-c-2")
        time.sleep(0.6)
        base.ok("keyword.repeat_within_window_suppressed", cnt_text(mock_port, "g-kg-c", "抑制提示句") == 1, base.outbox_texts(mock_port, "g-kg-c"))
        time.sleep(1.8)
        base.send_event(mock_port, "g-kg-c", "kg抑制词", user="u4", message_id="kg-c-3")
        base.ok("keyword.repeat_after_window_fires", bool(base.wait_until(lambda: cnt_text(mock_port, "g-kg-c", "抑制提示句") >= 2, 6)), base.outbox_texts(mock_port, "g-kg-c"))

        # --- welcome 1.1.0 图库发图 / KV 隔离 / phrases / groups ---
        import urllib.request
        png_payload = make_png(48, 48)
        req = urllib.request.Request(api + "/api/plugins/welcome/asset?name=hello.png&t=" + token, data=png_payload, method="POST", headers={"Content-Type": "image/png"})
        with urllib.request.urlopen(req, timeout=10) as resp:
            gal = json.loads(resp.read().decode())
        gal_name = gal.get("name") or ""
        base.ok("welcome.gallery_upload_saved", bool(gal_name) and (root / "data/plugins/welcome" / gal_name).is_file(), gal)
        cfg_plugin("welcome", {
            "enabled": True, "welcome_text": "图文欢迎 {name}", "farewell_text": "送别 {name}", "phrases": [],
            "join": {"images": [gal_name], "image_enabled": True}, "verify_enabled": False, "verify_question": "", "verify_answer": "",
            "groups": {"g-wel-only-text": {"text": "纯文本群 {name}", "image": False}, "g-wel-off": {"enabled": False}},
        })
        # 在 on_init 之后直接写入旧 KV settings 残留，验证它绝不盖掉 config.toml
        db_exec("INSERT OR REPLACE INTO kv(feature, plugin_id, key, value, updated_at) VALUES('welcome', 'welcome', 'settings', ?, 0)",
                (json.dumps({"welcome_text": "KV旧文案 {name}"}, ensure_ascii=False),))
        base.send_event(mock_port, "g-wel-a", "", user="u-join1", etype="guild-member-added")
        base.ok("welcome.text_uses_config_not_kv", bool(wait_outbox(mock_port, "g-wel-a", lambda ts: any("图文欢迎 u-join1" in t for t in ts))) and all("KV旧文案" not in t for t in base.outbox_texts(mock_port, "g-wel-a")), base.outbox_texts(mock_port, "g-wel-a"))
        base.ok("welcome.gallery_image_actually_sent", bool(wait_outbox(mock_port, "g-wel-a", lambda ts: any("<img" in m.get("content", "") for m in base.outbox_items(mock_port, "g-wel-a")))), base.outbox_items(mock_port, "g-wel-a"))

        base.send_event(mock_port, "g-wel-cmd", "!欢迎 设置欢迎语 命令新文案 {name}", user="u-admin")
        base.ok("welcome.cmd_save_writes_config_toml", bool(wait_outbox(mock_port, "g-wel-cmd", lambda ts: "已更新欢迎语" in ts)) and "命令新文案 {name}" in (root / "config.toml").read_text(encoding="utf-8"), "welcome_text not persisted in config.toml")
        cfg_plugin("welcome", {
            "welcome_text": "图文欢迎 {name}", "phrases": ["候选文案 {name}"],
            "join": {"images": [gal_name], "image_enabled": True},
            "groups": {"g-wel-only-text": {"text": "纯文本群 {name}", "image": False}, "g-wel-off": {"enabled": False}},
        })
        base.send_event(mock_port, "g-wel-phr", "", user="u-p1", etype="guild-member-added")
        base.ok("welcome.phrases_candidate_used", bool(wait_outbox(mock_port, "g-wel-phr", lambda ts: any("候选文案 u-p1" in t for t in ts))), base.outbox_texts(mock_port, "g-wel-phr"))
        base.send_event(mock_port, "g-wel-only-text", "", user="u-p2", etype="guild-member-added")
        base.ok("welcome.groups_text_override_no_image", bool(wait_outbox(mock_port, "g-wel-only-text", lambda ts: any("纯文本群 u-p2" in t for t in ts))) and not any("<img" in m.get("content", "") for m in base.outbox_items(mock_port, "g-wel-only-text")), base.outbox_items(mock_port, "g-wel-only-text"))
        base.send_event(mock_port, "g-wel-off", "", user="u-p3", etype="guild-member-added")
        time.sleep(0.8)
        base.ok("welcome.groups_enabled_false_silent", not base.outbox_texts(mock_port, "g-wel-off"), base.outbox_texts(mock_port, "g-wel-off"))
        base.send_event(mock_port, "g-wel-a", "", user="u-leave1", etype="guild-member-removed")
        base.ok("welcome.farewell_on_leave", bool(wait_outbox(mock_port, "g-wel-a", lambda ts: any("送别 u-leave1" in t for t in ts))), base.outbox_texts(mock_port, "g-wel-a"))
    finally:
        base.cleanup_procs()
        if site_server is not None:
            try: site_server.shutdown(); site_server.server_close()
            except Exception: pass

    passed = sum(1 for _, good, _ in base.RESULTS if good)
    print(f"\nSUMMARY {passed}/{len(base.RESULTS)} passed")
    return 0 if passed == len(base.RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
