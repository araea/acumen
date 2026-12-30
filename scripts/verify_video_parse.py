#!/usr/bin/env python3
"""离屏端到端验收：QQ 分享短链与小程序卡片必须自动解析并发出视频。

全程使用临时实例、mock-satori 与本地伪 B 站接口，不触碰生产实例、不访问外网。
覆盖：纯文本 b23 短链、QQ 小程序卡片（qqdocurl）、QQ 分享卡片（jumpUrl）、
B 站原生 API 取流、MP4 上传发送、同群去重。
"""
import json
import os
import shutil
import signal
import socket
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MP4 = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2" + b"\x00" * (4096 - 24)


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def find_bin_dir():
    env = os.environ.get("ACUMEN_BIN_DIR")
    candidates = [Path(env)] if env else []
    candidates += [
        Path.home() / ".cache/araea/acumen-target/debug",
        ROOT / "target/debug",
    ]
    for cand in candidates:
        if all((cand / name).is_file() for name in ("acumen", "acumen-mock-satori", "acumen-video-parse")):
            return cand
    raise SystemExit(
        "missing debug binaries; run "
        "cargo build --locked --offline -p acumen-host -p acumen-mock-satori -p acumen-video-parse"
    )


class FakeBilibili(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def _json(self, value, status=200):
        data = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path
        query = urllib.parse.parse_qs(parsed.query)
        self.server.hits[path] = self.server.hits.get(path, 0) + 1
        if path.startswith("/short"):
            self.send_response(302)
            self.send_header("Location", f"/video/BV1GJ411x{self.server.next_bvid}")
            self.end_headers()
            return
        if path == "/x/web-interface/view":
            bvid = (query.get("bvid") or ["BV1GJ411x7h7"])[0]
            self._json({
                "code": 0,
                "data": {
                    "bvid": bvid,
                    "cid": 80433022,
                    "title": f"离屏测试视频 {bvid[-2:]}",
                    "pages": [{"cid": 80433022, "duration": 5}],
                    "duration": 5,
                    "rights": {},
                },
            })
            return
        if path == "/x/player/playurl":
            bvid = (query.get("bvid") or ["BV1GJ411x7h7"])[0]
            port = self.server.server_address[1]
            self._json({
                "code": 0,
                "data": {
                    "quality": 64,
                    "accept_quality": [64],
                    "durl": [{
                        "size": len(MP4),
                        "url": f"http://127.0.0.1:{port}/media/{bvid}.mp4",
                        "backup_url": [],
                    }],
                },
            })
            return
        if path.startswith("/media/") and path.endswith(".mp4"):
            self.send_response(200)
            self.send_header("Content-Type", "video/mp4")
            self.send_header("Content-Length", str(len(MP4)))
            self.end_headers()
            self.wfile.write(MP4)
            return
        self._json({"code": -404, "message": "not found"}, status=404)


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            value = fn()
            if value:
                return value
            last = value
        except Exception as exc:
            last = str(exc)
        time.sleep(interval)
    return None


def post_json(url, body):
    data = json.dumps(body, ensure_ascii=False).encode()
    req = urllib.request.Request(url, data=data, headers={"content-type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read().decode())


def get_json(url):
    with urllib.request.urlopen(url, timeout=10) as resp:
        return json.loads(resp.read().decode())


def xml_attr_json(payload):
    return json.dumps(payload, ensure_ascii=False).replace("&", "&amp;").replace('"', "&quot;")


def main():
    bindir = find_bin_dir()
    work = Path(tempfile.mkdtemp(prefix="acumen-video-e2e-"))
    procs = []
    api = ThreadingHTTPServer(("127.0.0.1", 0), FakeBilibili)
    api.hits = {}
    api.next_bvid = "7h7"
    api_thread = threading.Thread(target=api.serve_forever, daemon=True)
    api_thread.start()
    api_port = api.server_address[1]
    upload_dir = work / "uploads"
    try:
        acumen = bindir / "acumen"
        root = work / "root"
        pkg = work / "video_parse.apkg"
        subprocess.run(
            [str(acumen), "pack", "--manifest", str(ROOT / "crates/plugins/video-parse/manifest.json"),
             "--binary", str(bindir / "acumen-video-parse"), "--out", str(pkg)],
            cwd=ROOT, check=True, capture_output=True, text=True,
        )
        subprocess.run([str(acumen), "install", str(pkg), "--root", str(root)],
                       cwd=ROOT, check=True, capture_output=True, text=True)
        mock_port = free_port()
        config = f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = false

[update]
auto = false

[plugins.video_parse]
enabled = true
send = "bubble"
max_size_mb = 80
'''
        (root / "config.toml").write_text(config, encoding="utf-8")
        mock_log = open(work / "mock.log", "wb")
        host_log = open(work / "host.log", "wb")
        mock_env = os.environ.copy()
        mock_env["ACUMEN_MOCK_UPLOAD_DIR"] = str(upload_dir)
        mock = subprocess.Popen(
            [str(bindir / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}",
             "--token", "devtoken", "--self-id", "10001", "--platform", "red", "--adapter", "satori-qq"],
            cwd=ROOT, env=mock_env, stdout=mock_log, stderr=subprocess.STDOUT,
        )
        procs.append((mock, mock_log))
        env = os.environ.copy()
        env.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1",
            "ACUMEN_IDLE_TTL_MS": "60000",
            "ACUMEN_BILI_API_BASE": f"http://127.0.0.1:{api_port}",
            "ACUMEN_BILI_SHORT_BASE": f"http://127.0.0.1:{api_port}",
        })
        host = subprocess.Popen(
            [str(acumen), "serve", "--root", str(root)],
            cwd=ROOT, env=env, stdout=host_log, stderr=subprocess.STDOUT,
        )
        procs.append((host, host_log))
        assert wait_until(
            lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1, 15
        ), "host did not connect to mock"

        def emit(group, user, content):
            return post_json(f"http://127.0.0.1:{mock_port}/mock/event", {
                "group_id": group, "channel_id": group, "user_id": user, "text": "", "content": content,
            })

        def outbox(group):
            return get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}").get("outbox", [])

        def state():
            return get_json(f"http://127.0.0.1:{mock_port}/mock/state")

        # 链 1：纯文本 b23 分享短链。
        api.next_bvid = "7h7"
        emit("880001", "20001", "【小炫哥顺利出生-哔哩哔哩】 https://b23.tv/shortA?share_source=qq")
        delivered = wait_until(lambda: outbox("880001"), 12)
        assert delivered, "plain b23 share link was not parsed into a video"
        content = delivered[0].get("content", "")
        assert "<video" in content, f"expected video bubble, got {content!r}"
        assert "internal:red/10001/_tmp/up-" in content, f"video was not uploaded: {content!r}"

        # 链 2：QQ 小程序卡片（com.tencent.miniapp_01 + qqdocurl）。
        api.next_bvid = "7h8"
        miniapp = {
            "prompt": "[QQ小程序]离屏测试小程序",
            "app": "com.tencent.miniapp_01",
            "meta": {"detail_1": {
                "preview": "https://qq.ugcimg.cn/v1/test.jpg",
                "title": "哔哩哔哩",
                "url": "m.q.qq.com/a/s/ignored-wrapper",
                "qqdocurl": "https://b23.tv/shortB",
            }},
        }
        emit("880002", "20002", f'<satori-qq:json data="{xml_attr_json(miniapp)}"/>')
        delivered2 = wait_until(lambda: outbox("880002"), 12)
        assert delivered2, "QQ mini-program card was not parsed into a video"
        content2 = delivered2[0].get("content", "")
        assert "<video" in content2 and "internal:red/10001/_tmp/up-" in content2, content2
        assert not any("m.q.qq.com" in str(x) for x in api.hits), api.hits

        # 链 3：QQ 分享卡片（jumpUrl）。
        api.next_bvid = "7h9"
        news = {
            "app": "com.tencent.tuwen.lua",
            "meta": {"news": {
                "preview": "https://pic.ugcimg.cn/v1/test.jpg",
                "jumpUrl": "https://b23.tv/shortC?share_source=qq",
                "tag": "外部分享",
            }},
        }
        emit("880003", "20003", f'<satori-qq:json data="{xml_attr_json(news)}"/>')
        delivered3 = wait_until(lambda: outbox("880003"), 12)
        assert delivered3, "QQ share card was not parsed into a video"
        assert "<video" in delivered3[0].get("content", ""), delivered3[0]

        # 去重：同群同作品后到的分享不再重复发片。
        emit("880001", "20001", "https://b23.tv/shortA")
        time.sleep(0.8)
        assert len(outbox("880001")) == 1, "duplicate link was delivered twice"

        uploads = sorted(upload_dir.glob("up-*.bin")) if upload_dir.exists() else []
        assert len(uploads) == 3, f"expected 3 uploaded videos, got {len(uploads)}"
        assert uploads[0].read_bytes()[:8][4:] == b"ftyp", "uploaded bytes are not the fetched MP4"

        log = (root / "logs/plugin-video_parse.log").read_text(encoding="utf-8", errors="replace")
        assert "不是公共地址" not in log, f"DNS gate regression in log:\n{log}"
        print(json.dumps({
            "ok": True,
            "work": str(work),
            "delivered": 3,
            "uploads": len(uploads),
            "api_hits": api.hits,
            "outbox": [content, content2, delivered3[0].get("content", "")],
        }, ensure_ascii=False, indent=2))
    finally:
        for proc, log in procs:
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
                try:
                    proc.wait(timeout=4)
                except Exception:
                    proc.kill()
                    proc.wait(timeout=3)
            log.close()
        api.shutdown()
        api.server_close()
        if not os.environ.get("KEEP_WORK"):
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
