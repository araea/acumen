#!/usr/bin/env python3
"""video_parse 全量恢复端到端：生产配置兼容、B 站原生/番剧/分 P/短链/镜像/画质选流、
抖音/快手原生、yt-dlp 沙箱与回退、卡片隐藏链接、webshot 交接、去重/发送模式/隐私。"""
import base64, json, os, shutil, signal, socket, subprocess, sys, threading, time, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-video"
RESULTS = []
PROCS = []
STATE = {"hits": {}, "cookies": [], "procs": {}}
MEDIA = {}
PORT = 0
COOKIE = "SESSDATA=testsecretcookie; buvid3=bvtest"


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:1000])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, timeout=10):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.status, json.loads(r.read().decode())


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def hit(path):
    STATE["hits"][path] = STATE["hits"].get(path, 0) + 1


VIEW = {
    "BV1DASH00001": {"bvid": "BV1DASH00001", "title": "DASH测试", "cid": 101, "duration": 10, "pages": [{"cid": 101, "duration": 10, "part": "P1"}]},
    "BV1DIRECT001": {"bvid": "BV1DIRECT001", "title": "直链测试", "cid": 102, "duration": 10, "pages": [{"cid": 102, "duration": 10, "part": "P1"}, {"cid": 202, "duration": 5, "part": "P2"}]},
    "BV1PAID00001": {"bvid": "BV1PAID00001", "title": "付费视频", "cid": 103, "duration": 1, "pages": [{"cid": 103, "duration": 1, "part": "P1"}], "is_upower_exclusive": True},
    "BV1LONG00001": {"bvid": "BV1LONG00001", "title": "超长视频", "cid": 104, "duration": 999, "pages": [{"cid": 104, "duration": 999, "part": "P1"}]},
    "BV1CARD00001": {"bvid": "BV1CARD00001", "title": "卡片测试", "cid": 105, "duration": 1, "pages": [{"cid": 105, "duration": 1, "part": "P1"}]},
    "BV1CACHE0001": {"bvid": "BV1CACHE0001", "title": "短链缓存", "cid": 106, "duration": 1, "pages": [{"cid": 106, "duration": 1, "part": "P1"}]},
    "BV1SEND00001": {"bvid": "BV1SEND00001", "title": "发送一", "cid": 107, "duration": 1, "pages": [{"cid": 107, "duration": 1, "part": "P1"}]},
    "BV1SEND00002": {"bvid": "BV1SEND00002", "title": "发送二", "cid": 108, "duration": 1, "pages": [{"cid": 108, "duration": 1, "part": "P1"}]},
    "BV1SEND00003": {"bvid": "BV1SEND00003", "title": "发送三", "cid": 109, "duration": 1, "pages": [{"cid": 109, "duration": 1, "part": "P1"}]},
    "BV1ALIAS0001": {"bvid": "BV1ALIAS0001", "title": "别名归一", "cid": 110, "duration": 1, "pages": [{"cid": 110, "duration": 1, "part": "P1"}]},
    "BV1HUGE00001": {"bvid": "BV1HUGE00001", "title": "超大视频", "cid": 111, "duration": 100, "pages": [{"cid": 111, "duration": 100, "part": "P1"}]},
    "BV1ANON00001": {"bvid": "BV1ANON00001", "title": "匿名指纹", "cid": 112, "duration": 1, "pages": [{"cid": 112, "duration": 1, "part": "P1"}]},
    "BV1CARD00002": {"bvid": "BV1CARD00002", "title": "小程序卡片测试", "cid": 113, "duration": 1, "pages": [{"cid": 113, "duration": 1, "part": "P1"}]},
    "BV1NEWS00001": {"bvid": "BV1NEWS00001", "title": "分享卡新闻测试", "cid": 114, "duration": 1, "pages": [{"cid": 114, "duration": 1, "part": "P1"}]},
    "BV1BARE00001": {"bvid": "BV1BARE00001", "title": "裸域名短链测试", "cid": 115, "duration": 1, "pages": [{"cid": 115, "duration": 1, "part": "P1"}]},
    "BV1MULTI0001": {"bvid": "BV1MULTI0001", "title": "多链接一", "cid": 116, "duration": 1, "pages": [{"cid": 116, "duration": 1, "part": "P1"}]},
    "BV1MULTI0002": {"bvid": "BV1MULTI0002", "title": "多链接二", "cid": 117, "duration": 1, "pages": [{"cid": 117, "duration": 1, "part": "P1"}]},
    "BV1QUOT00001": {"bvid": "BV1QUOT00001", "title": "引用卡片测试", "cid": 118, "duration": 1, "pages": [{"cid": 118, "duration": 1, "part": "P1"}]},
    "BV1FORW00001": {"bvid": "BV1FORW00001", "title": "转发内核测试", "cid": 119, "duration": 1, "pages": [{"cid": 119, "duration": 1, "part": "P1"}]},
    "BV1FORW00002": {"bvid": "BV1FORW00002", "title": "转发兜底测试", "cid": 120, "duration": 1, "pages": [{"cid": 120, "duration": 1, "part": "P1"}]},
}


class MockHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def _send(self, code, body=b"", ctype="application/json", headers=None):
        if isinstance(body, (dict, list)):
            body = json.dumps(body, ensure_ascii=False).encode()
        elif isinstance(body, str):
            body = body.encode()
        self.send_response(code)
        self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)

    def do_GET(self):
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path
        q = {k: v[0] for k, v in urllib.parse.parse_qs(parsed.query).items()}
        hit(path)
        if path == "/x/web-interface/view":
            STATE["cookies"].append(self.headers.get("cookie", ""))
            bvid = q.get("bvid", "")
            if not bvid and q.get("aid") == "80433022":
                bvid = "BV1ALIAS0001"
            if bvid == "BV1FALLBACK1":
                self._send(412, {"code": -352, "message": "风控"}, "text/html")
                return
            data = VIEW.get(bvid)
            if not data:
                self._send(200, {"code": -404, "message": "啥都木有"}); return
            self._send(200, {"code": 0, "message": "0", "data": data}); return
        if path in ("/pgc/view/web/season",):
            self._send(200, {"code": 0, "message": "0", "result": {
                "title": "测试番剧",
                "episodes": [{"ep_id": 323085, "id": 323085, "cid": 303, "bvid": "", "title": "1", "long_title": "第一集", "duration": 90000}],
            }}); return
        if path in ("/x/player/playurl", "/pgc/player/web/playurl"):
            bvid = q.get("bvid", "")
            qn = int(q.get("qn", "64"))
            fnval = int(q.get("fnval", "1"))
            if path.startswith("/pgc/"):
                bvid = "BV1PGC000001"
            if bvid == "BV1DASH00001":
                if fnval == 1:
                    self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [64, 32], "durl": []}}); return
                base = f"http://127.0.0.1:{PORT}"
                self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [64, 32], "dash": {
                    "duration": 10,
                    "video": [
                        {"id": 64, "codecid": 7, "codecs": "avc1.640033", "width": 640, "height": 360, "bandwidth": 60_000_000, "baseUrl": base + "/bili64.m4s", "backupUrl": []},
                        {"id": 32, "codecid": 7, "codecs": "avc1.64001F", "width": 640, "height": 360, "bandwidth": 1_000_000, "baseUrl": base + "/bili32.m4s", "backupUrl": [base + "/bili32b.m4s"]},
                    ],
                    "audio": [{"id": 30216, "codecs": "mp4a.40.2", "bandwidth": 64_000, "baseUrl": base + "/bili-audio.m4s", "backupUrl": []}],
                }}}); return
            if bvid == "BV1DIRECT001":
                base = f"http://127.0.0.1:{PORT}"
                # 两个分片 + 第一条 CDN 500 时换备用镜像
                self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [80, 64, 32, 16],
                    "durl": [
                        {"size": len(MEDIA["real_part1"]), "url": base + "/seg1-fail.bin", "backup_url": [base + "/seg1.bin"]},
                        {"size": len(MEDIA["real_part2"]), "url": base + "/seg2.bin"},
                    ]}}); return
            if bvid == "BV1HUGE00001":
                if qn == 64:
                    base = f"http://127.0.0.1:{PORT}"
                    self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [64], "durl": [{"size": 100 * 1024 * 1024, "url": base + "/real.mp4"}]}}); return
                self._send(200, {"code": 0, "data": {"quality": 32, "accept_quality": [64, 32], "durl": []}}); return
            if bvid == "BV1LONG00001":
                base = f"http://127.0.0.1:{PORT}"
                self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [64], "durl": [{"size": len(MEDIA["real"]), "url": base + "/real.mp4"}]}}); return
            base = f"http://127.0.0.1:{PORT}"
            self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [64], "durl": [{"size": len(MEDIA["real"]), "url": base + "/real.mp4"}]}}); return
        if path == "/x/frontend/finger/spi":
            self._send(200, {"code": 0, "data": {"b_3": "anon3", "b_4": "anon4"}}); return
        if path == "/6VRU27s":
            self._send(302, b"", headers={"location": "/video/BV1CACHE0001"}); return
        if path == "/bare1":
            self._send(302, b"", headers={"location": "/video/BV1BARE00001"}); return
        if path in ("/abc", "/abc/"):
            self._send(302, b"", headers={"location": "/video/123456789"}); return
        if path in ("/is/toutiao1", "/is/toutiao1/"):
            self._send(302, b"", headers={"location": "/video/7697204038022136364/"}); return
        if path in ("/video/7697204038022136364", "/video/7697204038022136364/"):
            token_raw = json.dumps({"GetPlayInfoToken": "Action=GetPlayInfo&Version=2019-03-15&video_id=vtt1", "Version": "v1"})
            token = base64.b64encode(token_raw.encode()).decode()
            root = {"articleInfo": {"gid": "7697204038022136364", "title": "今日头条视频", "videoDuration": 46, "playAuthTokenV2": token}}
            encoded = urllib.parse.quote(json.dumps(root, ensure_ascii=False), safe="")
            self._send(200, f'<html><head><script id="RENDER_DATA" type="application/json">{encoded}</script></head><body><div class="video-page-container"></div></body></html>', "text/html"); return
        if path in ("/video/7697204038022136366", "/video/7697204038022136366/"):
            self._send(200, "<html><body>今日头条无数据页</body></html>", "text/html"); return
        if path == "/" and q.get("Action") == "GetPlayInfo":
            base = f"http://127.0.0.1:{PORT}"
            self._send(200, {"Result": {"Data": {"PlayInfoList": [
                {"Definition": "480p", "Height": 480, "Bitrate": 900, "Format": "mp4", "MainPlayUrl": base + "/tt480.mp4", "BackupPlayUrl": ""},
                {"Definition": "720p", "Height": 720, "Bitrate": 1900, "Format": "mp4", "MainPlayUrl": base + "/tt-missing.mp4", "BackupPlayUrl": base + "/tt720.mp4"},
            ]}}}); return
        if path in ("/video/123456789", "/video/987654321"):
            if path.endswith("123456789"):
                router = {"loaderData": {"page": {"videoInfoRes": {"item_list": [{"desc": "抖音短视频", "duration": 1000,
                    "video": {"play_addr": {"url_list": [f"http://127.0.0.1:{PORT}/dy.mp4"]}}}]}}}}
                self._send(200, f"<html><script>window._ROUTER_DATA = {json.dumps(router, ensure_ascii=False)};</script></html>", "text/html"); return
            self._send(200, "<html><body>无数据</body></html>", "text/html"); return
        if path == "/short-video/3xabc":
            state = {"photo": {"result": 1, "photo": {"caption": "快手视频", "duration": 2000, "mainMvUrls": [{"url": f"http://127.0.0.1:{PORT}/ks.mp4"}]}}}
            self._send(200, f"<script>window.INIT_STATE = {json.dumps(state, ensure_ascii=False)};</script>", "text/html"); return
        if path == "/seg1-fail.bin":
            self._send(500, b"fail", "text/plain"); return
        if path == "/seg1.bin":
            self._send(200, MEDIA["real_part1"], "application/octet-stream"); return
        if path == "/seg2.bin":
            self._send(200, MEDIA["real_part2"], "application/octet-stream"); return
        if path == "/real.mp4":
            self._send(200, MEDIA["real"], "video/mp4"); return
        if path in ("/bili32.m4s", "/bili32b.m4s"):
            self._send(200, MEDIA["v"], "video/mp4"); return
        if path == "/bili-audio.m4s":
            self._send(200, MEDIA["a"], "audio/mp4"); return
        if path == "/dy.mp4":
            self._send(200, MEDIA["real"], "video/mp4"); return
        if path == "/ks.mp4":
            self._send(200, MEDIA["real"], "video/mp4"); return
        if path == "/tt720.mp4":
            self._send(200, MEDIA["real"], "video/mp4"); return
        self._send(404, {"error": "not found", "path": path})


def make_media():
    ff = shutil.which("ffmpeg")
    if not ff:
        raise SystemExit("missing ffmpeg")
    subprocess.run([ff, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=1:r=10", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-an", "-movflags", "+faststart", str(WORK / "v.mp4")], check=True)
    subprocess.run([ff, "-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:a", "aac", "-vn", "-movflags", "+faststart", str(WORK / "a.mp4")], check=True)
    subprocess.run([ff, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=green:s=64x64:d=1:r=10", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest", "-movflags", "+faststart", str(WORK / "real.mp4")], check=True)
    MEDIA["v"] = (WORK / "v.mp4").read_bytes()
    MEDIA["a"] = (WORK / "a.mp4").read_bytes()
    MEDIA["real"] = (WORK / "real.mp4").read_bytes()
    half = len(MEDIA["real"]) // 2
    MEDIA["real_part1"] = MEDIA["real"][:half]
    MEDIA["real_part2"] = MEDIA["real"][half:]


def main():
    global PORT
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-video-parse", "acumen-webshot", "acumen-song", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    make_media()
    PORT = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", PORT), MockHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("site", server, None))

    ytdlp = WORK / "fake-ytdlp.py"
    ytdlp_log = WORK / "ytdlp.log"
    nl = chr(10)
    ytdlp.write_text(
        "#!" + sys.executable + nl +
        "import os, shutil, sys" + nl +
        "rec = {'argv': sys.argv[1:], 'leak': [k for k in os.environ if k.startswith('ACUMEN_') or k in ('SESSDATA','GH_TOKEN')]}" + nl +
        "open(%r, 'a').write(__import__('json').dumps(rec, ensure_ascii=False) + chr(10))" % str(ytdlp_log) + nl +
        "url = sys.argv[-1]" + nl +
        "if 'TOOBIG' in url:" + nl +
        "    open('video.mp4', 'wb').write(bytes([0,0,0,24]) + b'ftypmp42' + b'0' * (2 * 1024 * 1024))" + nl +
        "else:" + nl +
        "    shutil.copyfile(%r, 'video.mp4')" % str(WORK / "real.mp4") + nl +
        "sys.stdout.write(chr(34) + '测试视频' + chr(34) + chr(10))" + nl,
        encoding="utf-8")
    os.chmod(ytdlp, 0o755)

    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"

    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    import platform as pf
    termux = bool(os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""))
    for folder, manifest_rel, binary in [
        ("video_parse", "crates/plugins/video-parse/manifest.json", "acumen-video-parse"),
        ("webshot", "crates/plugins/webshot/manifest.json", "acumen-webshot"),
        ("song", "crates/plugins/song/manifest.json", "acumen-song"),
    ]:
        m = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8"))
        if termux:
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
        else:
            m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
        mf = WORK / f"{folder}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{folder}.apkg"
        subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(mf), "--binary", str(BIN / binary), "--out", str(pkg)], cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)

    platforms = ["bilibili", "douyin", "kuaishou", "toutiao", "xiaohongshu", "weibo", "xigua", "acfun", "youtube", "tiktok", "instagram", "twitter", "facebook", "vimeo", "dailymotion", "reddit", "bluesky", "twitch", "niconico", "streamable", "loom", "snapchat"]
    cfg_toml = f"""command_prefix = ["!"]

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

[plugins.video_parse]
enabled = true
max_size_mb = 80
prefer_quality = 64
send = "bubble"
max_videos_per_message = 3
interval_min_seconds = 0
interval_max_seconds = 0
timeout_seconds = 60
max_duration_seconds = 0
allow_fake_ip_dns = true
cookie = "{COOKIE}"
platforms = {json.dumps(platforms)}

[plugins.webshot]
enabled = true
[plugins.song]
enabled = false
"""
    (root / "config.toml").write_text(cfg_toml, encoding="utf-8")
    log_path = WORK / "host.log"; f = open(log_path, "wb")
    host_env = os.environ.copy()
    host_env.update({
        "ACUMEN_ALLOW_PRIVATE_HTTP": "1",
        "ACUMEN_IDLE_TTL_MS": "120000",
        "ACUMEN_BILI_API_BASE": f"http://127.0.0.1:{PORT}",
        "ACUMEN_BILI_SHORT_BASE": f"http://127.0.0.1:{PORT}",
        "ACUMEN_DOUYIN_BASE": f"http://127.0.0.1:{PORT}",
        "ACUMEN_KUAISHOU_BASE": f"http://127.0.0.1:{PORT}",
        "ACUMEN_TOUTIAO_BASE": f"http://127.0.0.1:{PORT}",
        "ACUMEN_TOUTIAO_VOD_BASE": f"http://127.0.0.1:{PORT}",
        "ACUMEN_YTDLP_BIN": str(ytdlp),
    })
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=host_env, stdout=f, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, f))

    def api(path, body=None):
        sep = "&" if "?" in path else "?"
        return http_json(f"http://127.0.0.1:{console_port}{path}{sep}t={token}", body)

    def outbox(group):
        return http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}")[1].get("outbox", [])

    def send_event(group, text="", user="u1", mid=None, content=None):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        if mid:
            body["message_id"] = mid
        if content is not None:
            body["content"] = content
        http_json(f"http://127.0.0.1:{mock_port}/mock/event", body)

    def wait_outbox(group, needle, timeout=20):
        return wait_until(lambda: next((m for m in outbox(group) if needle in m.get("content", "")), None), timeout)

    def wait_jobs_idle(timeout=25):
        return wait_until(lambda: not [j for j in api("/api/jobs")[1].get("jobs", []) if j.get("feature") == "video_parse" and j.get("status") in ("queued", "running")], timeout)

    def set_video_cfg(patch):
        cfg = {
            "enabled": True, "max_size_mb": 80, "prefer_quality": 64, "send": "bubble",
            "max_videos_per_message": 3, "interval_min_seconds": 0, "interval_max_seconds": 0,
            "timeout_seconds": 60, "max_duration_seconds": 0, "allow_fake_ip_dns": True,
            "cookie": COOKIE, "platforms": platforms,
        }
        cfg.update(patch)
        code, res = api("/api/plugins/video_parse/config", {"config": cfg})
        assert code == 200, res
        time.sleep(0.3)

    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        token = (root / "state/console-token").read_text().strip()
        assert wait_until(lambda: http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")[1].get("satori", {}).get("connections") and all(c.get("events_live") for c in http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")[1]["satori"]["connections"]), 20), "satori not live"

        state = api("/api/state")[1]
        vp = next(p for p in state["plugins"] if p["id"] == "video_parse")
        feat = vp["features"][0]
        ok("config.production_schema_valid", feat.get("config_errors") == [] and feat.get("enabled") is True, {"errors": feat.get("config_errors"), "enabled": feat.get("enabled"), "max_size_mb": feat.get("config", {}).get("max_size_mb")})
        ok("config.secret_redacted", feat["config"].get("cookie") == "********" and "testsecretcookie" not in json.dumps(state, ensure_ascii=False), feat["config"].get("cookie"))
        schema = {c["key"]: c for c in vp["config_schema"]}
        ok("config.v1_keys_present", all(k in schema for k in ["max_size_mb", "allow_fake_ip_dns", "prefer_quality", "send", "max_videos_per_message", "interval_min_seconds", "interval_max_seconds", "timeout_seconds", "max_duration_seconds", "cookie", "platforms"]), sorted(schema))
        ok("config.max_size_schema_accepts_v1", schema["max_size_mb"].get("max") == 2048 and schema["max_size_mb"].get("default") == 80, schema["max_size_mb"])

        # 1. B 站 DASH 选流（高码率 1080P 超体积 → 降 480P）、Cookie 带入、发送气泡
        send_event("g-dash", "看这个 https://www.bilibili.com/video/BV1DASH00001", "u1", "dash-1")
        m = wait_outbox("g-dash", "DASH测试.mp4")
        ok("bili.dash_delivers", bool(m) and "<video" in m.get("content", ""), m)
        ok("bili.dash_picks_fitting_stream", STATE["hits"].get("/bili32.m4s", 0) >= 1 and STATE["hits"].get("/bili64.m4s", 0) == 0 and STATE["hits"].get("/bili-audio.m4s", 0) >= 1, {k: v for k, v in STATE["hits"].items() if "bili" in k})
        ok("bili.cookie_sent_to_api", any("testsecretcookie" in c for c in STATE["cookies"]), STATE["cookies"][:2])
        ok("bili.dash_jobs_done", bool(wait_jobs_idle()), api("/api/jobs")[1])

        # 2. B 站 durl 多分片 + 镜像回退 + P2 cid 选择 + 直链合并不走 FFmpeg
        send_event("g-direct", "https://www.bilibili.com/video/BV1DIRECT001?p=2", "u2", "dir-1")
        m = wait_outbox("g-direct", "直链测试.mp4")
        ok("bili.direct_segments_deliver", bool(m), m)
        ok("bili.direct_mirror_fallback", STATE["hits"].get("/seg1-fail.bin", 0) >= 1 and STATE["hits"].get("/seg1.bin", 0) >= 1 and STATE["hits"].get("/seg2.bin", 0) >= 1, STATE["hits"])
        ok("bili.page2_uses_second_cid", any(t.get("video", "").endswith(":202") for t in json.loads((root / "data/plugins/video_parse/state.json").read_text(encoding="utf-8")).get("takes", [])), (root / "data/plugins/video_parse/state.json").read_text(encoding="utf-8")[:400])

        # 3. 番剧单集 ep 与整季 ss（pgc 接口）
        send_event("g-ep", "https://www.bilibili.com/bangumi/play/ep323085", "u3", "ep-1")
        ok("bili.bangumi_ep_delivers", bool(wait_outbox("g-ep", "测试番剧 第1话 第一集.mp4")), outbox("g-ep"))
        send_event("g-ss", "https://www.bilibili.com/bangumi/play/ss33415", "u4", "ss-1")
        ok("bili.bangumi_season_delivers", bool(wait_outbox("g-ss", "测试番剧 第1话 第一集.mp4")), outbox("g-ss"))

        # 4. 付费视频不解析也不回退 yt-dlp；超大视频提示大小上限
        before_yt = len(ytdlp_log.read_text(encoding="utf-8").splitlines()) if ytdlp_log.exists() else 0
        send_event("g-paid", "https://www.bilibili.com/video/BV1PAID00001", "u5", "paid-1")
        assert wait_until(lambda: "付费" in ((root / "logs/plugin-video_parse.log").read_text(encoding="utf-8", errors="ignore") if (root / "logs/plugin-video_parse.log").exists() else ""), 10)
        send_event("g-huge", "https://www.bilibili.com/video/BV1HUGE00001", "u5", "huge-1")
        assert wait_until(lambda: "大小上限" in ((root / "logs/plugin-video_parse.log").read_text(encoding="utf-8", errors="ignore")), 10)
        time.sleep(0.5)
        lines_after = len(ytdlp_log.read_text(encoding="utf-8").splitlines()) if ytdlp_log.exists() else 0
        ok("bili.paid_and_huge_rejected_without_ytdlp", not outbox("g-paid") and not outbox("g-huge") and lines_after == before_yt, {"paid": outbox("g-paid"), "huge": outbox("g-huge"), "yt": (before_yt, lines_after)})

        # 5. B 站接口 412 风控回退 yt-dlp，且带本地出网闸/无 Cookie/环境隔离
        send_event("g-fallback", "https://www.bilibili.com/video/BV1FALLBACK1", "u6", "fb-1")
        m = wait_outbox("g-fallback", "测试视频.mp4")
        recs = [json.loads(l) for l in ytdlp_log.read_text(encoding="utf-8").splitlines()] if ytdlp_log.exists() else []
        ok("bili.412_falls_back_to_ytdlp", bool(m) and any("BV1FALLBACK1" in " ".join(r["argv"]) for r in recs), recs[-1:] if recs else [])
        last = recs[-1] if recs else {"argv": [], "leak": []}
        argv = " ".join(last["argv"])
        ok("ytdlp.local_proxy_and_extractor", "--proxy" in last["argv"] and any(a.startswith("http://video:") for a in last["argv"]) and "--use-extractors" in last["argv"] and "Bilibili" in last["argv"], last["argv"][:12])
        ok("ytdlp.no_cookie_or_env_leak", "Cookie" not in argv and "testsecretcookie" not in argv and last["leak"] == [], last)

        # 6. 抖音原生短链（302 落地）/ 原生失败回退 yt-dlp
        send_event("g-dy", "https://v.douyin.com/abc/", "u7", "dy-1")
        ok("douyin.short_native_delivers", bool(wait_outbox("g-dy", "抖音短视频.mp4")), outbox("g-dy"))
        send_event("g-dy2", "https://www.douyin.com/video/987654321", "u7", "dy-2")
        m = wait_outbox("g-dy2", "测试视频.mp4")
        recs = [json.loads(l) for l in ytdlp_log.read_text(encoding="utf-8").splitlines()] if ytdlp_log.exists() else []
        ok("douyin.fallback_ytdlp", bool(m) and any("douyin.com/video/987654321" in " ".join(r["argv"]) for r in recs), outbox("g-dy2"))

        # 7. 快手原生（INIT_STATE mainMvUrls）
        send_event("g-ks", "https://www.kuaishou.com/short-video/3xabc", "u8", "ks-1")
        ok("kuaishou.native_delivers", bool(wait_outbox("g-ks", "快手视频.mp4")), outbox("g-ks"))

        # 7b. 今日头条：短链 → 移动端 SSR RENDER_DATA → VOD GetPlayInfo（主镜像 404 时切备镜像）；失败回退 yt-dlp
        send_event("g-tt", "看这个 https://m.toutiao.com/is/toutiao1/", "u7", "tt-1")
        ok("toutiao.short_native_delivers", bool(wait_outbox("g-tt", "今日头条视频.mp4")), outbox("g-tt"))
        ok("toutiao.native_ssr_and_vod", STATE["hits"].get("/is/toutiao1", 0) + STATE["hits"].get("/is/toutiao1/", 0) >= 1 and STATE["hits"].get("/video/7697204038022136364", 0) + STATE["hits"].get("/video/7697204038022136364/", 0) >= 1 and STATE["hits"].get("/", 0) >= 1 and STATE["hits"].get("/tt720.mp4", 0) >= 1, {k: v for k, v in STATE["hits"].items() if "toutiao" in k or "tt" in k or k == "/"})
        time.sleep(0.6)
        tt_imgs = [x for x in outbox("g-tt") if "<img" in x.get("content", "")]
        ok("toutiao.video_not_screenshotted", not tt_imgs, tt_imgs)
        send_event("g-tt2", "https://www.toutiao.com/video/7697204038022136366/", "u7", "tt-2")
        m = wait_outbox("g-tt2", "测试视频.mp4")
        recs = [json.loads(l) for l in ytdlp_log.read_text(encoding="utf-8").splitlines()] if ytdlp_log.exists() else []
        ok("toutiao.fallback_ytdlp", bool(m) and any("toutiao.com/video/7697204038022136366" in " ".join(r["argv"]) and "Toutiao" in r["argv"] for r in recs), recs[-1:] if recs else [])

        # 8. 通用平台 yt-dlp（YouTube）
        send_event("g-yt", "https://youtu.be/dQw4w9WgXcQ", "u9", "yt-1")
        ok("ytdlp.youtube_delivers", bool(wait_outbox("g-yt", "测试视频.mp4")), outbox("g-yt"))

        # 9. 卡片隐藏链接（qqdocurl 转义斜杠）被派发并取片；webshot 不截 B 站
        card = """<satori-qq:json data='{"app":"com.tencent.miniapp_01","meta":{"detail_1":{"title":"哔哩哔哩","qqdocurl":"https:\\/\\/www.bilibili.com\\/video\\/BV1CARD00001"}}}'/>"""
        send_event("g-card", "", "u10", "card-1", content=card)
        ok("card.hidden_video_link_delivers", bool(wait_outbox("g-card", "卡片测试.mp4")), outbox("g-card"))
        # 9b. 生产真实形状：QQ 小程序卡 data 属性 XML 转义（&quot;）、预览图与壳页在前，qqdocurl 仍须取片
        mini = r"""<satori-qq:json data="{&quot;ver&quot;:&quot;1.0.0.19&quot;,&quot;prompt&quot;:&quot;[QQ小程序]测试&quot;,&quot;app&quot;:&quot;com.tencent.miniapp_01&quot;,&quot;meta&quot;:{&quot;detail_1&quot;:{&quot;preview&quot;:&quot;https:\/\/qq.ugcimg.cn\/v1\/preview.jpg&quot;,&quot;title&quot;:&quot;哔哩哔哩&quot;,&quot;url&quot;:&quot;m.q.qq.com\/a\/s\/abc&quot;,&quot;qqdocurl&quot;:&quot;https:\/\/www.bilibili.com\/video\/BV1CARD00002?share_medium=android&amp;share_source=qq&amp;bbid=ABC&quot;}}}"/>"""
        send_event("g-card-mini", "", "u10", "card-mini-1", content=mini)
        ok("card.miniapp_xml_escaped_delivers", bool(wait_outbox("g-card-mini", "小程序卡片测试.mp4")), outbox("g-card-mini"))
        time.sleep(0.6)
        mini_imgs = [x for x in outbox("g-card-mini") if "<img" in x.get("content", "")]
        ok("card.miniapp_not_screenshotted", not mini_imgs, mini_imgs)
        # 9c. 新闻分享卡 jumpUrl（预览图在前）
        news = r"""<satori-qq:json data="{&quot;app&quot;:&quot;com.tencent.tuwen.lua&quot;,&quot;meta&quot;:{&quot;news&quot;:{&quot;preview&quot;:&quot;https:\/\/qq.ugcimg.cn\/v1\/mtla.jpg&quot;,&quot;jumpUrl&quot;:&quot;https:\/\/www.bilibili.com\/video\/BV1NEWS00001&quot;,&quot;tag&quot;:&quot;哔哩哔哩&quot;,&quot;title&quot;:&quot;分享卡新闻测试&quot;}}}"/>"""
        send_event("g-card-news", "", "u10", "card-news-1", content=news)
        ok("card.news_jump_url_delivers", bool(wait_outbox("g-card-news", "分享卡新闻测试.mp4")), outbox("g-card-news"))
        # 9d. 省略协议的裸短链也要路由到取片
        send_event("g-bare", "看看 b23.tv/bare1 这个", "u10", "bare-1")
        ok("links.bare_short_link_delivers", bool(wait_outbox("g-bare", "裸域名短链测试.mp4")), outbox("g-bare"))
        # 9e. 同条消息多链接全部取回
        send_event("g-multi", "两个视频 https://www.bilibili.com/video/BV1MULTI0001 和 https://www.bilibili.com/video/BV1MULTI0002", "u10", "multi-1")
        ok("links.multiple_in_one_message", bool(wait_outbox("g-multi", "多链接一.mp4")) and bool(wait_outbox("g-multi", "多链接二.mp4")), outbox("g-multi"))
        # 9f. 手动取片引用含卡片/链接的旧消息
        send_event("g-quote-src", "https://www.bilibili.com/video/BV1QUOT00001", "u10", "quote-src")
        assert wait_until(lambda: bool(outbox("g-quote-src")), 10)
        send_event("g-quote", "", "u10", "quote-cmd", content='<quote id="quote-src"/>!取片')
        ok("links.quoted_message_delivers", bool(wait_outbox("g-quote", "引用卡片测试.mp4")), outbox("g-quote"))
        # 9g. 合并转发：优先内核 native:<父消息ID>，失败回退 resId
        http_json(f"http://127.0.0.1:{mock_port}/mock/forwards", {
            "id": "native:forward-msg-1",
            "data": [{"id": "inner-1", "created_at": 1, "user": {"id": "200", "name": "甲"},
                      "content": '<message><author id="200" name="甲"/>转发里的视频 https://www.bilibili.com/video/BV1FORW00001</message>'}],
        })
        send_event("g-forward", "", "u11", "forward-msg-1", content='<message forward id="fwd-res-1"/>')
        ok("forward.native_delivers", bool(wait_outbox("g-forward", "转发内核测试.mp4")), outbox("g-forward"))
        http_json(f"http://127.0.0.1:{mock_port}/mock/forwards", {
            "id": "fwd-res-2",
            "data": [{"id": "", "created_at": 2, "user": {"id": "201", "name": "乙"},
                      "content": '<message><author id="201" name="乙"/>备用路径 https://www.bilibili.com/video/BV1FORW00002</message>'}],
        })
        send_event("g-forward2", "", "u11", "forward-msg-2", content='<message forward id="fwd-res-2"/>')
        ok("forward.resid_fallback_delivers", bool(wait_outbox("g-forward2", "转发兜底测试.mp4")), outbox("g-forward2"))
        send_event("g-bili-web", "看 https://www.bilibili.com/video/BV1SEND00001", "u10", "web-bili-1")
        assert wait_outbox("g-bili-web", "发送一.mp4")
        time.sleep(1.0)
        web_imgs = [x for x in outbox("g-bili-web") if "<img" in x.get("content", "")]
        web_log = (root / "logs/plugin-webshot.log").read_text(encoding="utf-8", errors="ignore") if (root / "logs/plugin-webshot.log").exists() else ""
        ok("webshot.bilibili_link_not_screenshotted", not web_imgs and "auto sent" not in web_log, {"outbox": outbox("g-bili-web"), "log": web_log[-300:]})
        send_event("g-web-man", "!截图 https://www.bilibili.com/video/BV1SEND00001", "u10", "web-man-1")
        ok("webshot.manual_bilibili_hands_off", bool(wait_until(lambda: any("视频站链接由视频解析插件接" in x.get("content", "") for x in outbox("g-web-man")), 10)), outbox("g-web-man"))

        # 10. 短链缓存（不同群/不同人同一短链只跟随一次落地跳转）
        before = STATE["hits"].get("/6VRU27s", 0)
        send_event("g-cache1", "https://b23.tv/6VRU27s?share_source=qq", "c1", "cache-1")
        send_event("g-cache2", "https://b23.tv/6VRU27s?share_source=wx", "c2", "cache-2")
        ok("bili.short_cache_both_deliver", bool(wait_outbox("g-cache1", "短链缓存.mp4")) and bool(wait_outbox("g-cache2", "短链缓存.mp4")), {"c1": outbox("g-cache1"), "c2": outbox("g-cache2"), "hits": STATE["hits"].get("/6VRU27s")})
        ok("bili.short_cache_follow_once", STATE["hits"].get("/6VRU27s", 0) - before == 1, STATE["hits"].get("/6VRU27s"))

        # 11. AV/BV 别名归一后同群去重（同一作品不同账号短时只发一份）
        send_event("g-alias", "https://www.bilibili.com/video/av80433022", "a1", "alias-1")
        assert wait_outbox("g-alias", "别名归一.mp4")
        send_event("g-alias", "https://www.bilibili.com/video/BV1ALIAS0001", "a2", "alias-2")
        time.sleep(1.0)
        alias_vids = [x for x in outbox("g-alias") if "<video" in x.get("content", "")]
        ok("bili.av_bv_alias_deduped", len(alias_vids) == 1, alias_vids)
        state_txt = (root / "data/plugins/video_parse/state.json").read_text(encoding="utf-8")
        ok("bili.av_bv_alias_key_uses_bvid_cid", "bilibili:BV1ALIAS0001:110" in state_txt, state_txt[:500])

        # 12. 发送方式 file / both
        set_video_cfg({"send": "file"})
        send_event("g-file", "https://www.bilibili.com/video/BV1SEND00002", "m1", "mode-file-1")
        m = wait_outbox("g-file", "发送二.mp4")
        ok("send.file_mode", bool(m) and "<file" in m.get("content", "") and "<video" not in m.get("content", ""), outbox("g-file"))
        set_video_cfg({"send": "both"})
        send_event("g-both", "https://www.bilibili.com/video/BV1SEND00003", "m2", "mode-both-1")
        assert wait_until(lambda: len([x for x in outbox("g-both") if "发送三.mp4" in x.get("content", "")]) >= 2, 15), outbox("g-both")
        both = [x.get("content", "") for x in outbox("g-both") if "发送三.mp4" in x.get("content", "")]
        ok("send.both_mode_two_legs", any("<video" in c for c in both) and any("<file" in c for c in both), both)

        # 13. 时长上限：热加载配置后拒绝超长视频且不落盘/不发送
        set_video_cfg({"max_duration_seconds": 60})
        send_event("g-long", "https://www.bilibili.com/video/BV1LONG00001", "l1", "long-1")
        assert wait_until(lambda: "超过视频时长上限" in ((root / "logs/plugin-video_parse.log").read_text(encoding="utf-8", errors="ignore")), 10)
        time.sleep(0.6)
        ok("config.max_duration_rejects", not outbox("g-long"), outbox("g-long"))

        # 14. 匿名指纹 Cookie（清空 cookie 热加载后调用 finger/spi 并复用到 view）
        set_video_cfg({"cookie": "", "max_duration_seconds": 0})
        STATE["cookies"].clear()
        send_event("g-anon", "https://www.bilibili.com/video/BV1ANON00001?spm=x", "an1", "anon-1")
        ok("bili.anon_fingerprint_used", bool(wait_until(lambda: STATE["hits"].get("/x/frontend/finger/spi", 0) >= 1 and any("buvid3=anon3" in c and "buvid4=anon4" in c for c in STATE["cookies"]) and any("匿名指纹.mp4" in x.get("content", "") for x in outbox("g-anon")), 10)), {"hits": STATE["hits"].get("/x/frontend/finger/spi"), "cookies": STATE["cookies"][:3], "outbox": outbox("g-anon")})

        # 15. yt-dlp 体积上限拒绝
        set_video_cfg({"cookie": COOKIE, "max_size_mb": 1})
        send_event("g-big", "https://youtu.be/TOOBIG12345", "big1", "big-1")
        assert wait_until(lambda: any("TOOBIG12345" in " ".join(json.loads(l)["argv"]) for l in ytdlp_log.read_text(encoding="utf-8").splitlines()), 10)
        time.sleep(0.8)
        ok("ytdlp.oversized_rejected", not outbox("g-big"), outbox("g-big"))

        # 16. 手动取片不受 platforms 限制
        set_video_cfg({"max_size_mb": 80, "platforms": ["bilibili"]})
        send_event("g-tt-man", "!截图 https://m.toutiao.com/is/PoD5aqbVYMc/", "man1", "tt-man-1")
        ok("webshot.manual_toutiao_video_hands_off", bool(wait_until(lambda: any("视频站链接由视频解析插件接" in x.get("content", "") for x in outbox("g-tt-man")), 10)), outbox("g-tt-man"))
        send_event("g-tt-skip", "看看 https://www.toutiao.com/video/7697204038022136364/", "man1", "tt-skip-1")
        time.sleep(1.0)
        ok("webshot.toutiao_video_never_black_screenshotted", not outbox("g-tt-skip"), outbox("g-tt-skip"))
        send_event("g-manual", "!取片 https://youtu.be/abcdefghijk", "man1", "man-1")
        ok("manual.command_bypasses_platforms", bool(wait_outbox("g-manual", "测试视频.mp4")), outbox("g-manual"))
        send_event("g-manual-bad", "!取片 https://example.com/no", "man1", "man-bad")
        ok("manual.invalid_route_hint", bool(wait_until(lambda: any("用法：取片" in x.get("content", "") for x in outbox("g-manual-bad")), 10)), outbox("g-manual-bad"))

        # 17. 清理、状态与日志隐私
        ok("jobs.all_idle", bool(wait_jobs_idle(20)), api("/api/jobs")[1].get("counts"))
        jobs_left = list((root / "data/plugins/video_parse/jobs").glob("*")) if (root / "data/plugins/video_parse/jobs").exists() else []
        ok("jobs.scratch_cleaned", len(jobs_left) == 0, jobs_left)
        vlog = (root / "logs/plugin-video_parse.log").read_text(encoding="utf-8", errors="ignore") if (root / "logs/plugin-video_parse.log").exists() else ""
        ok("privacy.no_cookie_in_logs", "testsecretcookie" not in vlog and "testsecretcookie" not in (root / "logs/plugin-host.log").read_text(encoding="utf-8", errors="ignore"), vlog[-200:])
        ok("logs.silent_no_cdn_or_file_urls", "real.mp4" not in vlog and "/seg1" not in vlog, vlog[-300:])
        ok("state.records_takes", len(json.loads((root / "data/plugins/video_parse/state.json").read_text(encoding="utf-8")).get("takes", [])) >= 5)
    finally:
        out = ROOT / "docs/video-results.json"
        out.write_text(json.dumps({"results": RESULTS, "hits": STATE["hits"]}, ensure_ascii=False, indent=2), encoding="utf-8")
        for name, proc, fobj in PROCS:
            try:
                if hasattr(proc, "shutdown"):
                    proc.shutdown()
                elif proc.poll() is None:
                    proc.send_signal(signal.SIGTERM)
                    try:
                        proc.wait(timeout=4)
                    except Exception:
                        proc.kill()
                if fobj:
                    fobj.close()
            except Exception:
                pass
        print("WROTE", out, flush=True)


if __name__ == "__main__":
    main()
