#!/usr/bin/env python3
"""离屏端到端验收：微信复读图片必须由宿主物化上传，延迟定时器真正生效且缓存复用。

测试全程在临时实例中启动 mock-satori + acumen host + 本地图片 HTTP 服务，不触碰生产实例。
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
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PNG = (
    b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01"
    b"\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\rIDATx\x9cc`\x00"
    b"\x00\x00\x02\x00\x01H\xaf\xa4q\x00\x00\x00\x00IEND\xaeB`\x82"
)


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
        ROOT / "target/debug",
        Path.home() / ".cache/araea/acumen-target/debug",
    ]
    for cand in candidates:
        if (cand / "acumen").is_file() and (cand / "acumen-mock-satori").is_file():
            return cand
    raise SystemExit("missing debug binaries; run cargo build -p acumen-host -p acumen-mock-satori -p acumen-repeater")


class MediaHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        return

    def do_GET(self):
        self.server.hits[self.path] = self.server.hits.get(self.path, 0) + 1
        if self.path.startswith("/redirect"):
            self.send_response(302)
            self.send_header("Location", "/image.png")
            self.end_headers()
            return
        if not self.path.startswith("/image.png") and not self.path.startswith("/redirect"):
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "image/png")
        self.send_header("Content-Length", str(len(PNG)))
        self.end_headers()
        self.wfile.write(PNG)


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
    data = json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, headers={"content-type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read().decode())


def get_json(url):
    with urllib.request.urlopen(url, timeout=10) as resp:
        return json.loads(resp.read().decode())


def main():
    bindir = find_bin_dir()
    work = Path(tempfile.mkdtemp(prefix="acumen-media-e2e-"))
    procs = []
    media = ThreadingHTTPServer(("127.0.0.1", 0), MediaHandler)
    media.hits = {}
    media_thread = threading.Thread(target=media.serve_forever, daemon=True)
    media_thread.start()
    media_port = media.server_address[1]
    try:
        acumen = bindir / "acumen"
        root = work / "root"
        pkg = work / "repeater.apkg"
        subprocess.run(
            [str(acumen), "pack", "--manifest", str(ROOT / "crates/plugins/repeater/manifest.json"),
             "--binary", str(bindir / "acumen-repeater"), "--out", str(pkg)],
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

[plugins.repeater]
enabled = true
allow_media = true
allow_same_user = false
min_times = 2
probability = 1.0
cooldown_seconds = 0
max_delay_ms = 60000
max_chars = 1000
ignore_commands = true
interrupt_probability = 0.0
remember_hours = 24

[plugins.repeater.delay]
mode = "fixed"
fixed_ms = 300
'''
        (root / "config.toml").write_text(config, encoding="utf-8")
        mock_log = open(work / "mock.log", "wb")
        host_log = open(work / "host.log", "wb")
        mock = subprocess.Popen(
            [str(bindir / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}",
             "--token", "devtoken", "--self-id", "wxid_bot", "--platform", "wechat", "--adapter", "satori-wx"],
            cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT,
        )
        procs.append((mock, mock_log))
        env = os.environ.copy()
        env.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1",
            "ACUMEN_IDLE_TTL_MS": "60000",
            "ACUMEN_OUTBOUND_MEDIA_MAX_MB": "16",
        })
        host = subprocess.Popen(
            [str(acumen), "serve", "--root", str(root)],
            cwd=ROOT, env=env, stdout=host_log, stderr=subprocess.STDOUT,
        )
        procs.append((host, host_log))
        assert wait_until(lambda: get_json(f"http://127.0.0.1:{mock_port}/mock/state").get("identified") == 1, 15), \
            "host did not connect to mock"

        def emit(group, user, content):
            return post_json(f"http://127.0.0.1:{mock_port}/mock/event", {
                "group_id": group, "channel_id": group, "user_id": user, "text": "", "content": content,
            })

        def outbox(group):
            data = get_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id={group}")
            return data.get("outbox", [])

        def state():
            return get_json(f"http://127.0.0.1:{mock_port}/mock/state")

        image_url = f"http://127.0.0.1:{media_port}/image.png"
        content = f'<img src="{image_url}"/>'

        # 链 1：相同图片复读必须成功后物化为 internal: 句柄，并按 300ms 延迟投递。
        emit("100001@chatroom", "wxid_a", content)
        time.sleep(0.15)
        t_send = time.monotonic()
        emit("100001@chatroom", "wxid_b", content)
        delivered = wait_until(lambda: outbox("100001@chatroom"), 8)
        elapsed = time.monotonic() - t_send
        assert delivered, "image repeat not delivered"
        out_content = delivered[0].get("content", "")
        assert "internal:wechat/" in out_content, f"expected uploaded handle, got {out_content!r}"
        assert "127.0.0.1" not in out_content, f"remote URL leaked to platform: {out_content!r}"
        assert elapsed >= 0.2, f"delayed repeat did not wait for timer: {elapsed:.3f}s"
        assert state().get("upload_count") == 1, f"expected 1 upload, got {state()}"
        assert media.hits.get("/image.png") == 1, f"expected 1 image fetch, got {media.hits}"

        # 链 2：另一个群的同一图片复用 TTL 缓存，不再下载/上传，同时再次验证延迟。
        emit("200002@chatroom", "wxid_c", content)
        time.sleep(0.15)
        t_send2 = time.monotonic()
        emit("200002@chatroom", "wxid_d", content)
        delivered2 = wait_until(lambda: outbox("200002@chatroom"), 8)
        elapsed2 = time.monotonic() - t_send2
        assert delivered2, "cached image repeat not delivered"
        assert "internal:wechat/" in delivered2[0].get("content", "")
        assert elapsed2 >= 0.2, f"second delayed repeat did not wait: {elapsed2:.3f}s"
        assert state().get("upload_count") == 1, f"cache miss caused duplicate upload: {state()}"
        assert media.hits.get("/image.png") == 1, f"cache miss caused duplicate fetch: {media.hits}"

        # 链 3：重定向媒体 URL 也必须跟随校验后上传。
        redirect_content = f'<img src="http://127.0.0.1:{media_port}/redirect"/>'
        emit("250025@chatroom", "wxid_r1", redirect_content)
        time.sleep(0.15)
        emit("250025@chatroom", "wxid_r2", redirect_content)
        delivered3 = wait_until(lambda: outbox("250025@chatroom"), 8)
        assert delivered3, "redirect media repeat not delivered"
        assert "internal:wechat/" in delivered3[0].get("content", "")
        assert state().get("upload_count") == 2, f"redirect media not uploaded: {state()}"
        assert media.hits.get("/image.png") == 2, f"redirect not followed: {media.hits}"

        # 链 4：下载失败必须确定性失败并留下可解释回执，绝不把远端链接交给平台。
        bad_content = f'<img src="http://127.0.0.1:{media_port}/missing.png"/>'
        emit("300003@chatroom", "wxid_e", bad_content)
        time.sleep(0.15)
        emit("300003@chatroom", "wxid_f", bad_content)
        db = root / "data/acumen.db"

        def failed_receipt():
            con = sqlite3.connect(str(db), timeout=2)
            try:
                rows = con.execute(
                    "SELECT status, detail FROM receipts WHERE feature='repeater' AND status='failed' ORDER BY created_at DESC LIMIT 1"
                ).fetchall()
            finally:
                con.close()
            return rows[0] if rows else None

        failed = wait_until(failed_receipt, 8)
        assert failed, "missing failed receipt for broken media"
        assert "媒体转存失败" in (failed[1] or ""), f"unexpected failure detail: {failed}"
        assert not outbox("300003@chatroom"), "failed media must not reach platform"

        repeater_log = (root / "logs/plugin-repeater.log").read_text(encoding="utf-8", errors="replace")
        assert "timer id required" not in repeater_log, "timer id bug regressed"
        assert "schedule delayed repeat failed" not in repeater_log, "delayed schedule failed"
        assert "media_unresolved" not in repeater_log, "platform rejected unresolved media"

        print(json.dumps({
            "ok": True,
            "work": str(work),
            "delay_ms_observed": [round(elapsed * 1000, 1), round(elapsed2 * 1000, 1)],
            "uploads": state().get("upload_count"),
            "image_fetches": media.hits.get("/image.png"),
            "outbox_content": out_content,
            "failed_receipt_detail": failed[1],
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
        media.shutdown()
        media.server_close()
        if not os.environ.get("KEEP_WORK"):
            shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
