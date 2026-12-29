#!/usr/bin/env python3
"""12.7.0 WebUI 专项验收（真实 Chromium 离屏）：筛选重命名、GLES 归类与面板卡片、Cookie 双向联动、OAI 供应商管理。"""
import json, os, platform as pf, shutil, signal, socket, subprocess, sys, threading, time, urllib.error, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-ui-v13"
MODELS = ["alpha-chat", "beta-chat", "gamma-pro", "delta-pro"]
PROCS = []


def ok(name, cond, detail=""):
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:240]) if detail and not cond else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:800])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http(url, body=None, token=None):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode(); headers["content-type"] = "application/json"
    if token:
        url += ("&" if "?" in url else "?") + "t=" + token
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            text = r.read().decode("utf-8", "replace")
            try: return r.status, json.loads(text)
            except Exception: return r.status, text
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode("utf-8", "replace")


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


class ModelHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _json(self, code, value):
        raw = json.dumps(value, ensure_ascii=False).encode()
        self.send_response(code); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(raw))); self.end_headers()
        self.wfile.write(raw)

    def do_GET(self):
        if self.path.startswith("/v1/models"):
            auth = self.headers.get("authorization", "")
            if auth not in ("Bearer sk-demo-secret", "Bearer sk-ui-secret"):
                self._json(401, {"error": {"message": "invalid api key"}}); return
            self._json(200, {"object": "list", "data": [{"id": m, "object": "model"} for m in MODELS]}); return
        self._json(404, {"error": "not found"})


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-gles", "acumen-song", "acumen-video-parse", "acumen-oai"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    model_port = free_port()
    model_srv = ThreadingHTTPServer(("127.0.0.1", model_port), ModelHandler)
    threading.Thread(target=model_srv.serve_forever, daemon=True).start()
    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    termux = bool(os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""))
    for folder, manifest_rel, binary, extra in [
        ("gles", "crates/plugins/gles/manifest.json", "acumen-gles", [("crates/plugins/gles/res/gles.html", "res/gles.html")]),
        ("song", "crates/plugins/song/manifest.json", "acumen-song", []),
        ("video_parse", "crates/plugins/video-parse/manifest.json", "acumen-video-parse", []),
        ("oai", "crates/plugins/oai/manifest.json", "acumen-oai", []),
    ]:
        m = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8"))
        if termux:
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
        else:
            m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
        mf = WORK / f"{folder}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{folder}.apkg"
        cmd = [str(BIN / "acumen"), "pack", "--manifest", str(mf), "--binary", str(BIN / binary), "--out", str(pkg)]
        for src, dest in extra:
            cmd += ["--file", f"{ROOT / src}:{dest}"]
        subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    console_port = free_port()
    (root / "config.toml").write_text(f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:1"
token = "devtoken"
module = "satori_qq"

[console]
enabled = true
bind = "127.0.0.1"
port = {console_port}
dev_assets = "{ROOT / 'res/console'}"

[plugins.gles]
enabled = true

[plugins.song]
enabled = true

[plugins.video_parse]
enabled = true
cookie = "SESSDATA=ui-sync-secret"

[plugins.oai]
enabled = true
agent_default_model = "demo/alpha-chat"
agent_default_thinking = "off"
image_enabled = false
show_trace_footer = false

[plugins.oai.providers.demo]
api_base = "http://127.0.0.1:{model_port}/v1"
api_key = "sk-demo-secret"
models = ["alpha-chat"]
''', encoding="utf-8")
    logf = open(WORK / "host.log", "wb")
    env = {**os.environ, "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000"}
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=logf, stderr=subprocess.STDOUT)
    PROCS.append(host)
    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        url = (root / "state/console-url.txt").read_text().strip()
        token = (root / "state/console-token").read_text().strip()
        assert wait_until(lambda: http(f"http://127.0.0.1:{console_port}/api/state", token=token)[0] == 200, 20), "state not ready"
        out = ROOT / "docs/ui-v13-results.json"
        node = os.environ.get("NODE", "node")
        script = ROOT / "scripts/ui_v13_e2e.mjs"
        proc = subprocess.run([node, str(script), "--url", url, "--out", str(out)], cwd=ROOT,
                              env={**env, "UI_V13_PROVIDER_BASE": f"http://127.0.0.1:{model_port}/v1"},
                              capture_output=True, text=True, timeout=240)
        print((proc.stdout or "")[-2000:], flush=True)
        if proc.stderr: print((proc.stderr or "")[-1000:], file=sys.stderr, flush=True)
        doc = json.loads(out.read_text(encoding="utf-8")) if out.exists() else {}
        ok("ui_v13.all_checks_pass", proc.returncode == 0 and doc.get("ok") is True, {"rc": proc.returncode, "failed": doc.get("failed"), "total": doc.get("total")})
    finally:
        for p in PROCS:
            try:
                p.send_signal(signal.SIGTERM); p.wait(timeout=5)
            except Exception:
                try: p.kill()
                except Exception: pass
        try: model_srv.shutdown()
        except Exception: pass
        logf.close()
    print("SUMMARY ui_v13 passed")


if __name__ == "__main__":
    main()
