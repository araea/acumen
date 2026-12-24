#!/usr/bin/env python3
"""B 站原生 API 取片端到端：DASH 选流、宿主重定向下载、FFmpeg 合流与气泡发送。"""
import json, os, shutil, signal, socket, subprocess, sys, threading, time, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-video-native"
RESULTS = []
PROCS = []
MEDIA = {}
STATE = {"view": 0, "play": 0, "video": 0, "audio": 0}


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


class MockHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _send_json(self, code, value):
        data = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(code); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(data))); self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        path = self.path.split("?", 1)[0]
        if path == "/x/web-interface/view":
            STATE["view"] += 1
            self._send_json(200, {"code": 0, "message": "0", "data": {"bvid": "BV1GJ411x7h7", "title": "原生测试视频", "cid": 123, "duration": 1, "pages": [{"cid": 123, "duration": 1, "part": "P1"}]}})
            return
        if path == "/x/player/playurl":
            STATE["play"] += 1
            self._send_json(200, {"code": 0, "message": "0", "data": {"quality": 32, "accept_quality": [64, 32, 16], "dash": {
                "video": [
                    {"id": 64, "codecid": 12, "codecs": "hev1", "width": 64, "height": 64, "bandwidth": 900000, "size": 99_000_000, "baseUrl": f"http://127.0.0.1:{PORT}/v64.m4s", "backupUrl": []},
                    {"id": 32, "codecid": 7, "codecs": "avc1.64001F", "width": 64, "height": 64, "bandwidth": 100000, "size": len(MEDIA["video"]), "baseUrl": f"http://127.0.0.1:{PORT}/v.m4s", "backupUrl": [f"http://127.0.0.1:{PORT}/v2.m4s"]},
                ],
                "audio": [
                    {"id": 30216, "codecs": "mp4a.40.2", "bandwidth": 64000, "size": len(MEDIA["audio"]), "baseUrl": f"http://127.0.0.1:{PORT}/a.m4s", "backupUrl": []},
                ],
            }}})
            return
        if path == "/v.m4s":
            self.send_response(302); self.send_header("location", "/v2.m4s"); self.send_header("content-length", "0"); self.end_headers(); return
        if path == "/v2.m4s":
            STATE["video"] += 1
            data = MEDIA["video"]
            self.send_response(200); self.send_header("content-type", "video/mp4"); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data); return
        if path == "/a.m4s":
            STATE["audio"] += 1
            data = MEDIA["audio"]
            self.send_response(200); self.send_header("content-type", "audio/mp4"); self.send_header("content-length", str(len(data))); self.end_headers(); self.wfile.write(data); return
        self._send_json(404, {"error": "not found"})


PORT = 0


def main():
    global PORT
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen2", "acumen-video-parse", "acumen-mock-satori"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    if shutil.which("ffmpeg") is None: raise SystemExit("missing ffmpeg; required for native muxing")
    ff = shutil.which("ffmpeg")
    subprocess.run([ff, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=blue:s=64x64:d=1:r=10", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-an", "-movflags", "+faststart", str(WORK / "v.mp4")], check=True)
    subprocess.run([ff, "-v", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:a", "aac", "-vn", "-movflags", "+faststart", str(WORK / "a.mp4")], check=True)
    MEDIA["video"] = (WORK / "v.mp4").read_bytes(); MEDIA["audio"] = (WORK / "a.mp4").read_bytes()
    PORT = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", PORT), MockHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("api", server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen2"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    m = json.loads((ROOT / "crates/plugins/video-parse/manifest.json").read_text(encoding="utf-8"))
    import platform as pf
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    else:
        m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
    mf = WORK / "vp.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
    pkg = WORK / "vp.apkg"
    subprocess.run([str(BIN / "acumen2"), "pack", "--manifest", str(mf), "--binary", str(BIN / "acumen-video-parse"), "--out", str(pkg)], cwd=ROOT, check=True, capture_output=True)
    subprocess.run([str(BIN / "acumen2"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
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
dev_assets = "{ROOT / 'res/console-v2'}"

[plugins.video_parse]
enabled = true
max_size_mb = 8
prefer_quality = 64
send = "bubble"
max_videos_per_message = 1
timeout_seconds = 60
platforms = ["bilibili"]
""", encoding="utf-8")
    log_path = WORK / "host.log"; f = open(log_path, "wb")
    env = os.environ.copy()
    env.update({"ACUMEN2_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_IDLE_TTL_MS": "120000", "ACUMEN2_BILI_API_BASE": f"http://127.0.0.1:{PORT}"})
    host = subprocess.Popen([str(BIN / "acumen2"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=f, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, f))
    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        token = (root / "state/console-token").read_text().strip()
        assert wait_until(lambda: http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")[1].get("satori", {}).get("connections") and all(c.get("events_live") for c in http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")[1]["satori"]["connections"]), 20), "satori not live"
        http_json(f"http://127.0.0.1:{mock_port}/mock/event", {"group_id": "g-vn", "channel_id": "g-vn", "user_id": "u1", "text": "看这个 https://www.bilibili.com/video/BV1GJ411x7h7", "message_id": "vn-1"})
        delivered = wait_until(lambda: next((m for m in http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id=g-vn")[1].get("outbox", []) if "原生测试视频.mp4" in m.get("content", "")), None), 20)
        ok("video_native.delivered_mp4", bool(delivered), (delivered or {}).get("content", "")[:200])
        ok("video_native.api_called", STATE["view"] == 1 and 1 <= STATE["play"] <= 2, STATE)
        ok("video_native.downloaded_with_redirect", STATE["video"] >= 1 and STATE["audio"] >= 1, STATE)
        log_text = log_path.read_text(encoding="utf-8", errors="replace")
        ok("video_native.no_ytdlp_fallback", "回退 yt-dlp" not in log_text, log_text[-300:])
        cleaned = wait_until(lambda: not (list((root / "data/plugins/video_parse/jobs").glob("job-*")) if (root / "data/plugins/video_parse/jobs").exists() else []), 3.0)
        jobs = list((root / "data/plugins/video_parse/jobs").glob("job-*")) if (root / "data/plugins/video_parse/jobs").exists() else []
        ok("video_native.job_cleaned", bool(cleaned) and len(jobs) == 0, jobs)
        state = json.loads((root / "data/plugins/video_parse/state.json").read_text(encoding="utf-8")) if (root / "data/plugins/video_parse/state.json").exists() else {}
        ok("video_native.dedupe_recorded", any("BV1GJ411x7h7" in t.get("video", "") for t in state.get("takes", [])), state)
    finally:
        out = ROOT / "docs/v3/video-native-results.json"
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
