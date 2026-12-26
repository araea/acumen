#!/usr/bin/env python3
"""GLES 3.x 验收：在隔离宿主 + mock 站点 + 双 mock-satori（微信主 / QQ 干扰）上
逐项覆盖 1.x 全量业务、后台任务、打印 App 状态联动、面板与清理。

运行：python3 tests/gles.py
原始结果：docs/gles-results.json
"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, threading, time, urllib.parse, urllib.request
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-gles"
RESULTS = []
PROCS = []
BJ = timezone(timedelta(hours=8))


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:500]) if detail and not cond else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:800])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_req(url, body=None, method=None, headers=None, timeout=15):
    data = None
    hdrs = dict(headers or {})
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode()
        hdrs.setdefault("content-type", "application/json")
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method or ("POST" if data is not None else "GET"))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
            try: return r.status, json.loads(raw.decode())
            except Exception: return r.status, raw
    except urllib.error.HTTPError as e:
        raw = e.read()
        try: return e.code, json.loads(raw.decode())
        except Exception: return e.code, raw.decode(errors="replace")


def http_json(url, body=None, method=None, timeout=15):
    code, data = http_req(url, body, method, timeout=timeout)
    return code, data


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


def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def ok_pdf(marker, pages=1, rotate=0, box=(0, 0, 595, 842)):
    """构造合法矢量 PDF（可选旋转标签尺寸），供真实 PDF 合并/A4 转换验收。"""
    objs = {}
    page_ids = []
    next_id = 4
    for _ in range(pages):
        page_ids.append(next_id); next_id += 2
    objs[1] = b"<< /Type /Catalog /Pages 2 0 R >>"
    kids = " ".join(f"{pid} 0 R" for pid in page_ids)
    objs[2] = ("<< /Type /Pages /Kids [" + kids + f"] /Count {pages} >>").encode()
    objs[3] = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"
    for i, pid in enumerate(page_ids):
        cid = pid + 1
        text = f"{marker}-P{i+1}".replace("(", "").replace(")", "")
        x = 12345
        rnd = bytearray()
        for _ in range(1800):
            x = (x * 1103515245 + 12345) & 0x7FFFFFFF
            rnd.append(33 + (x % 90))
        tx = max(10, min(50, box[2] - 110))
        ty = max(20, min(700, box[3] - 80))
        stream = f"BT /F1 24 Tf {tx} {ty} Td ({text}) Tj ET\n%".encode() + bytes(rnd) + b"\n"
        objs[pid] = (f"<< /Type /Page /Parent 2 0 R /MediaBox [{box[0]} {box[1]} {box[2]} {box[3]}] " + (f"/Rotate {rotate} " if rotate else "") + f"/Resources << /Font << /F1 3 0 R >> >> /Contents {cid} 0 R >>").encode()
        objs[cid] = b"<< /Length " + str(len(stream)).encode() + b" >>\nstream\n" + stream + b"\nendstream"
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = {}
    max_id = max(objs)
    for oid in range(1, max_id + 1):
        body = objs.get(oid, b"<< >>")
        offsets[oid] = len(out)
        out += f"{oid} 0 obj\n".encode() + body + b"\nendobj\n"
    out += b"%" + b"p" * 900 + b"\n"
    xref = len(out)
    out += f"xref\n0 {max_id + 1}\n".encode() + b"0000000000 65535 f \n"
    for oid in range(1, max_id + 1):
        out += f"{offsets[oid]:010d} 00000 n \n".encode()
    out += f"trailer\n<< /Size {max_id + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(out)


SITE = {
    "lock": threading.Lock(),
    "inbox": {"events": [], "pending": [], "handoff": None},
    "etag": None,
    "summaries": {},
    "confirm_previous": True,
    "status": {"alive": True, "through": 0, "lag": 30, "source": "gateway", "status": "正常",
               "origin": {"origins": [{"name": "relay", "down": False, "last_ok": 0}]}},
    "workbench": {"orders": [], "deliveries": []},
    "pdfs": {}, "pdf_status": {}, "pdf_delay": {},
    "guide": b"", "guide_status": 200, "guide_signature_ok": None,
    "token": "site-secret-token",
    "requests": [],
}


class SiteHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def _send(self, status, body, ctype="application/json; charset=utf-8", headers=None):
        if isinstance(body, (dict, list)):
            body = json.dumps(body, ensure_ascii=False).encode()
        elif isinstance(body, str):
            body = body.encode()
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)

    def _handle(self, method):
        parsed = urllib.parse.urlsplit(self.path)
        path = parsed.path
        query = urllib.parse.parse_qs(parsed.query)
        length = int(self.headers.get("Content-Length", "0") or 0)
        body = self.rfile.read(length) if length else b""
        with SITE["lock"]:
            SITE["requests"].append({"method": method, "path": path, "query": query, "body": body[:200].decode(errors="replace"), "authorization": self.headers.get("Authorization") or ""})
            expected = "Bearer " + SITE["token"]
        # 远天真实站点对 /api/* 的机器人接口要求 Bearer 令牌；mock 与真实同口径。
        if path.startswith("/api/") and self.headers.get("Authorization") != expected:
            self._send(401, {"error": "机器人访问令牌无效"})
            return
        if method == "GET" and path == "/api/inbox":
            with SITE["lock"]:
                if SITE.get("etag") and self.headers.get("If-None-Match") == SITE["etag"]:
                    self._send(304, None, headers={"ETag": SITE["etag"]})
                    return
                payload = SITE["inbox"]
                etag = SITE.get("etag")
            self._send(200, payload, headers={"ETag": etag} if etag else None)
            return
        if method == "GET" and path == "/api/summary":
            view = (query.get("view") or ["本班"])[0]
            with SITE["lock"]:
                payload = json.loads(json.dumps(SITE["summaries"].get(view, {"text": f"{view}统计：今日新单 2 份"}), ensure_ascii=False))
                confirm = SITE.get("confirm_previous", True)
                req_prev = (query.get("previous") or ["0"])[0] == "1"
            if "previous" in query:
                payload["previous"] = bool(req_prev and confirm)
            self._send(200, payload)
            return
        if method == "GET" and path == "/api/status":
            with SITE["lock"]:
                status = json.loads(json.dumps(SITE["status"], ensure_ascii=False))
            self._send(200, status)
            return
        if method == "GET" and path == "/api/report":
            with SITE["lock"]:
                report = json.loads(json.dumps(SITE["workbench"], ensure_ascii=False))
            self._send(200, {"report": report})
            return
        if method == "POST" and path.startswith("/api/pdf/"):
            pdf_id = path[len("/api/pdf/"):]
            with SITE["lock"]:
                delay = SITE["pdf_delay"].get(pdf_id, 0)
                status = SITE["pdf_status"].get(pdf_id, 200)
                data = SITE["pdfs"].get(pdf_id)
            if delay:
                time.sleep(delay)
            if status != 200 or data is None:
                self._send(status if status != 200 else 404, {"error": f"pdf {pdf_id} status {status}"})
                return
            self._send(200, data, "application/pdf")
            return
        if method == "GET" and path.startswith("/api/sort-guide/"):
            with SITE["lock"]:
                SITE["guide_signature_ok"] = self.headers.get("X-Requested-With") == "XMLHttpRequest"
                status, data = SITE["guide_status"], SITE["guide"]
                guide_json = SITE.get("guide_json")
            if status != 200:
                self._send(status, {"error": "guide unavailable"})
                return
            if (query.get("format") or [""])[0] == "json":
                self._send(200, guide_json or {"entries": []}, "application/json")
                return
            self._send(200, data, "application/pdf")
            return
        self._send(404, {"error": "not found", "path": path})

    def do_GET(self):
        self._handle("GET")

    def do_POST(self):
        self._handle("POST")


def start_site(port):
    server = ThreadingHTTPServer(("127.0.0.1", port), SiteHandler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("site", server, None))
    return server


def now_bj(h, m, s=0, day=23):
    return int(datetime(2026, 12, day, h, m, s, tzinfo=BJ).timestamp())


class Harness:
    def __init__(self, root, wx_port, qq_port, console_port, clock_file, notify_log, site_base):
        self.root = root; self.wx = wx_port; self.qq = qq_port; self.console = console_port
        self.clock_file = clock_file; self.notify_log = notify_log; self.site_base = site_base
        self.log_path = WORK / "logs" / "host.log"
        self.token = ""
        self.host = None

    def start(self):
        log_dir = WORK / "logs"; log_dir.mkdir(parents=True, exist_ok=True)
        self.log_file = open(self.log_path, "wb")
        env = os.environ.copy()
        env.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "180000", "ACUMEN_MAX_WORKERS": "32",
            "ACUMEN_DOWNLOAD_DIR": str(WORK / "download"),
            "ACUMEN_GLES_CLOCK_FILE": str(self.clock_file),
            "ACUMEN_NOTIFY_BIN": str(WORK / "notify.sh"), "ACUMEN_NOTIFY_LOG": str(self.notify_log),
            "ACUMEN_SCREENSHOT_PIXELS": "40000000",
        })
        self.host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=env, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.host, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 20), "satori not live"

    def api(self, path, body=None):
        sep = "&" if "?" in path else "?"
        return http_json(f"http://127.0.0.1:{self.console}{path}{sep}t={self.token}", body)

    def state(self):
        return self.api("/api/state")[1]

    def panel(self, action=None, params=None, confirm=""):
        if action is None:
            code, data = self.api("/api/plugins/gles/panel/gles_console")
        else:
            code, data = self.api(f"/api/plugins/gles/panel/gles_console/action/{action}", {"params": params or {}, "confirm": confirm})
        return code, data

    def config(self, cfg):
        code, data = self.api("/api/plugins/gles/config", {"config": cfg})
        return code, data

    def overview(self):
        return self.panel()[1].get("data", {})

    def set_clock(self, ts):
        self.clock_file.write_text(str(int(ts)))

    def poll(self, timeout=15):
        code, data = self.panel("poll_now", {})
        if code != 200:
            raise AssertionError(f"poll_now failed {code} {data}")
        return data.get("result", {})

    def send_wx(self, group, text, user="u1", message_id=None, content=None):
        body = {"channel_id": group, "user_id": user, "text": text}
        if group.endswith("@chatroom"):
            body["group_id"] = group
        if message_id: body["message_id"] = message_id
        if content is not None: body["content"] = content
        return http_json(f"http://127.0.0.1:{self.wx}/mock/event", body)[1]

    def send_qq(self, group, text, user="u1"):
        return self.mock_event(self.qq, group, text, user)

    def mock_event(self, port, group, text, user="u1", message_id=None, content=None):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        if message_id: body["message_id"] = message_id
        if content is not None: body["content"] = content
        return http_json(f"http://127.0.0.1:{port}/mock/event", body)[1]

    def outbox(self, port, channel):
        _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id={urllib.parse.quote(channel)}")
        return data.get("outbox", [])

    def outbox_text(self, port, channel):
        return [m.get("content", "") for m in self.outbox(port, channel)]

    def wait_out(self, port, channel, pred, timeout=15.0):
        return wait_until(lambda: next((m for m in self.outbox(port, channel) if pred(m)), None), timeout, 0.05)

    def wait_text(self, port, channel, needle, timeout=15.0):
        return self.wait_out(port, channel, lambda m: needle in m.get("content", ""), timeout)

    def state_file(self):
        return json.loads((WORK / "download" / "知微纸单" / ".zhimei-print-state.json").read_text(encoding="utf-8"))

    def write_state(self, files=None, packs=None):
        p = WORK / "download" / "知微纸单"
        p.mkdir(parents=True, exist_ok=True)
        (p / ".zhimei-print-state.json").write_text(json.dumps({"version": 1, "files": files or {}, "packs": packs or {}}, ensure_ascii=False), encoding="utf-8")

    def close(self):
        if self.host and self.host.poll() is None:
            self.host.send_signal(signal.SIGTERM)
            try: self.host.wait(timeout=6)
            except Exception:
                self.host.kill(); self.host.wait()
        try: self.log_file.close()
        except Exception: pass
        # 脱敏日志：只用于定位，不包含 token
        try:
            text = self.log_path.read_text(errors="replace")
            print("[host log tail]", "\n".join(text.splitlines()[-15:]), flush=True)
        except Exception:
            pass


def start_mock(port, platform, adapter, self_id, log_name):
    log = open(WORK / "logs" / log_name, "wb")
    proc = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{port}", "--token", "devtoken",
                             "--self-id", self_id, "--platform", platform, "--adapter", adapter], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    PROCS.append(("mock-" + self_id, proc, log))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{port}/health")[0] == 200, 10), "mock not ready"
    return proc


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    (WORK / "logs").mkdir(parents=True, exist_ok=True)
    download = WORK / "download"; download.mkdir()
    notify_log = WORK / "notify.log"
    notify_script = WORK / "notify.sh"
    notify_script.write_text("#!/data/data/com.termux/files/usr/bin/bash\nprintf '%s\\n' \"$*\" >> \"$ACUMEN_NOTIFY_LOG\"\n", encoding="utf-8")
    os.chmod(notify_script, 0o755)
    clock_file = WORK / "clock.txt"
    T0 = now_bj(7, 5, 0)
    clock_file.write_text(str(T0))

    site_port = free_port()
    site_base = f"http://127.0.0.1:{site_port}"
    site_server = start_site(site_port)
    wx_port, qq_port, console_port = free_port(), free_port(), free_port()
    start_mock(wx_port, "wechat", "satori-wx", "bot-wx", "mock-wx.log")
    start_mock(qq_port, "red", "satori-qq", "bot-qq", "mock-qq.log")

    root = WORK / "root"
    # 1) 打包安装 gles 3.2.2（含面板资源文件）
    mf = json.loads((ROOT / "crates/plugins/gles/manifest.json").read_text(encoding="utf-8"))
    mf["platform"] = host_platform()
    if mf["platform"]["os"] == "windows" and not mf.get("entry", "").endswith(".exe"):
        mf["entry"] += ".exe"
    staged = WORK / "gles.staged.json"
    staged.write_text(json.dumps(mf, ensure_ascii=False, indent=2), encoding="utf-8")
    apkg = WORK / "gles.apkg"
    exe = "acumen-gles" + (".exe" if host_platform()["os"] == "windows" else "")
    subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(staged), "--binary", str(BIN / exe),
                    "--file", f"{ROOT / 'crates/plugins/gles/res/gles.html'}:res/gles.html",
                    "--out", str(apkg)], cwd=ROOT, check=True, capture_output=True)
    res = json.loads(subprocess.run([str(BIN / "acumen"), "install", str(apkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True, text=True).stdout)
    ok("install.gles_version", res.get("changed") and res.get("version") == json.loads((ROOT / "crates/plugins/gles/manifest.json").read_text(encoding="utf-8"))["version"], res)

    # 2) 预置当前格式 wechat.json 与 claims.json（不再读取旧格式状态）
    gdir = root / "data/plugins/gles"; gdir.mkdir(parents=True, exist_ok=True)
    seed_state = {
        "site": site_base + "/",
        "routes": {
            "wechat:private:wxid_boss|||": {
                "target": "wechat:private:wxid_boss", "site": site_base + "/", "since": T0 - 3600, "seeded": True,
                "seen": {"id:pre": {"created": T0 - 100, "digest": "", "rev": 0}},
                "pdf_done": {}, "files": {}, "want": {}, "waiting": {}, "pdfs": {}, "packed_items": {},
                "observed_suppliers": ["美辰"], "observed_parts": ["雾灯"],
            }
        },
    }
    (gdir / "wechat.json").write_text(json.dumps(seed_state, ensure_ascii=False), encoding="utf-8")
    (gdir / "claims.json").write_text(json.dumps({"claims": [{"code": "ABC234", "created": T0, "expires": T0 + 900, "target": "", "name": "", "kind": "", "who": ""}]}, ensure_ascii=False), encoding="utf-8")

    # 3) 生产形态配置（两条订阅；QQ bot 故意排在前面，验证发送走微信登录）
    cfg = f'''command_prefix = ["!"]

[[bots]]
id = "qq"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{qq_port}"
token = "devtoken"

[[bots]]
id = "wx"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{wx_port}"
token = "devtoken"

[console]
enabled = true
port = {console_port}
dev_assets = "{ROOT / 'res/console'}"

[plugins.gles]
enabled = true
site_url = "{site_base}/"
access_token = "site-secret-token"
reminders_enabled = true
shift_report_enabled = true
period_report_enabled = true
period_times = ["07:06"]
report_gap_minutes = 3
pdf_attachments = true
pdf_keep_days = 14
print_pack = true
print_pack_push = true
print_copies = 2
print_single_page_two = true
print_pack_delay = 0
phone_notifications = true
push_format = "text"
report_format = "text"
summary_image = false
summary_theme = "auto"
summary_scale = 2.0
command_scope = "any"
poll_seconds = 600

[[plugins.gles.subscriptions]]
name = "白班通知"
enabled = true
shift = "all"
suppliers = []
parts = []
kinds = []
reminders = true
shift_report = true
period_report = true
format = "text"
theme = ""
print_pack = true

[[plugins.gles.subscriptions.recipients]]
target = "wechat:private:wxid_boss"
name = "王师傅"
enabled = true

[[plugins.gles.subscriptions]]
name = "排序单通知"
enabled = true
shift = "all"
suppliers = []
parts = []
kinds = []
reminders = true
shift_report = true
period_report = true
format = "text"
theme = ""
print_pack = true

[[plugins.gles.subscriptions.recipients]]
target = "wechat:group:51821155070@chatroom"
name = "排序单通知"
enabled = true
'''
    (root / "config.toml").write_text(cfg, encoding="utf-8")

    h = Harness(root, wx_port, qq_port, console_port, clock_file, notify_log, site_base)
    report = {"started_at": time.time(), "binary_dir": str(BIN)}
    try:
        h.start()
        ok("runtime.host_up", True)
        # 配置热加载初值
        ov = h.overview()
        ok("panel.overview_shape", ov.get("site_url") == site_base + "/" and ov.get("token_set") is True and len(ov.get("subscriptions", [])) == 2 and ov.get("print_copies") == 2 and ov.get("print_single_page_two") is True, (ov.get("site_url"), ov.get("print_single_page_two"), ov.get("token_set")))
        ok("panel.overview_hides_token", "site-secret-token" not in json.dumps(ov) and ov.get("config", {}).get("token_set") is True, "token secret never returned")
        ok("panel.suggestions_seeded", "美辰" in ov.get("suggestions", {}).get("suppliers", []) and "雾灯" in ov.get("suggestions", {}).get("parts", []))
        ok("claims.migrated_v1_file", any(c.get("code") == "ABC234" for c in ov.get("claims", {}).get("items", [])), ov.get("claims"))
        ok("panel.defaults", ov.get("defaults", {}).get("period_times") == ["07:06"] and ov.get("defaults", {}).get("summary_scale") == 2.5)

        # 3.1 面板资源页 + 配置校验 + 保存热加载
        code, html = http_req(f"http://127.0.0.1:{console_port}/api/plugins/gles/panel/gles_console/page?t={h.token}")
        html_text = html.decode("utf-8", "replace") if isinstance(html, bytes) else str(html)
        ok("panel.resource_page", code == 200 and "GLES 推送台" in html_text and "GLES_PANEL_MARKER" not in html_text and len(html_text) > 10000, (code, len(html_text)))
        ok("panel.resource_shadcn_touch", all(x in html_text for x in ["--primary:#18181b", "--bg:#fafafa", "shadcn/ui surface override", "viewport-fit=cover", "touch-action:manipulation", "min-height:44px", "env(safe-area-inset-bottom"]), "shadcn neutral tokens + touch ergonomics")
        ok("panel.resource_token_field", "只读令牌" in html_text and 'id="access_token"' in html_text and 'autocomplete="new-password"' in html_text, "token field restored")
        ok("panel.resource_tabs_and_picker", all(x in html_text for x in ["tab-overview", "tab-subs", "pickerTabs", "position:sticky", "订阅与接收人"]), "tabbed panel + recipient picker + sticky header")
        ok("panel.manifest_manages_config", bool(ov) and any(p.get("manages_config") for p in json.loads((ROOT / "crates/plugins/gles/manifest.json").read_text(encoding="utf-8")).get("panels", [])), "manifest marks config panel")
        code, ret = h.panel("save", {"config": {"site_url": site_base + "/", "period_times": ["19:06"], "subscriptions": []}})
        ok("panel.save_rejects_bad_period", code == 200 and not ret.get("result", {}).get("ok") and "07:00" in ret.get("result", {}).get("error", ""), ret)
        code, ret = h.panel("save", {"config": {"site_url": site_base + "/", "print_copies": 9, "subscriptions": []}})
        ok("panel.save_rejects_bad_copies", code == 200 and not ret.get("result", {}).get("ok"), ret)
        code, ret = h.panel("save", {"config": {"site_url": site_base + "/", "access_token": "bad token", "subscriptions": []}})
        ok("panel.save_rejects_bad_token", code == 200 and not ret.get("result", {}).get("ok") and "只读令牌" in ret.get("result", {}).get("error", ""), ret)
        draft = {
            "enabled": True, "site_url": site_base + "/", "period_times": ["07:06"], "report_gap_minutes": 3,
            "summary_scale": 2.0, "print_copies": 2, "print_pack_delay": 0, "poll_seconds": 600, "command_scope": "any",
            "subscriptions": [
                {"name": "白班通知", "shift": "all", "enabled": True, "reminders": True, "shift_report": True, "period_report": True, "print_pack": True, "suppliers": [], "parts": [], "kinds": [], "format": "text", "theme": "", "recipients": [{"target": "wechat:private:wxid_boss", "name": "王师傅", "enabled": True}]},
                {"name": "排序单通知", "shift": "all", "enabled": True, "reminders": True, "shift_report": True, "period_report": True, "print_pack": True, "suppliers": [], "parts": [], "kinds": [], "format": "text", "theme": "", "recipients": [{"target": "wechat:group:51821155070@chatroom", "name": "排序单通知", "enabled": True}]},
            ],
        }
        code, ret = h.panel("save", {"config": draft})
        ok("panel.save_accepts_valid", code == 200 and ret.get("result", {}).get("ok"), ret)
        # 走宿主 console 配置通道真正落盘（secret 留空不覆盖）
        code, saved = h.config(ret["result"]["config"])
        ok("panel.config_write_channel", code == 200 and saved.get("ok"), saved)
        ok("config.blank_token_keeps_saved_secret", saved.get("ok") and "site-secret-token" not in json.dumps(saved), saved.get("report", {}).get("errors"))
        ov2 = h.overview()
        ok("config.reloaded_with_token_set", ov2.get("token_set") is True and len(ov2.get("subscriptions", [])) == 2 and "site-secret-token" not in json.dumps(ov2), ov2.get("token_set"))

        # 调度任务绑定微信登录（QQ 排在前面也不受影响）
        code, tasks_data = h.api("/api/tasks")
        tasks = (tasks_data or {}).get("tasks", [])
        watch = next((t for t in tasks if t.get("feature") == "gles" and t.get("id", "").endswith(":watch")), None)
        ok("schedule.bound_to_wechat_login", bool(watch) and watch.get("login_id") == "wechat:bot-wx", watch)
        if watch:
            code, run_res = h.api("/api/tasks/" + urllib.parse.quote(watch["id"], safe="") + "/run", {})
            ok("schedule.tick_submits_host_job", code == 200 and bool(wait_until(lambda: any(j.get("kind") == "tick" and j.get("feature") == "gles" and j.get("status") in ("done", "queued", "running") for j in h.api("/api/jobs")[1].get("jobs", [])), 8)), run_res)

        # 3.2 状态自检、健康
        with SITE["lock"]:
            SITE["status"].update({"alive": True, "through": T0 - 30, "lag": 45, "source": "gateway", "status": "正常"})
        code, ret = h.panel("health", {})
        hr = ret.get("result", {})
        ok("panel.health_ok", hr.get("ok") and hr.get("label") == "采集在线" and "数据确认" in hr.get("detail", ""), hr)
        ok("gles.site_requests_all_authorized", bool(SITE["requests"]) and all(r.get("authorization") == "Bearer site-secret-token" for r in SITE["requests"]), [r for r in SITE["requests"] if r.get("authorization") != "Bearer site-secret-token"][:2])
        # 令牌缺失或错误时不再静默：health 与 poll_now 都明确报错，恢复后继续推送。
        cur_cfg = json.loads((gdir.parent.parent / "config.toml").read_text(encoding="utf-8")) if False else None
        ov_now = h.overview()
        base_cfg_keys = ["enabled","site_url","reminders_enabled","shift_report_enabled","period_report_enabled","period_times","report_gap_minutes","pdf_attachments","pdf_keep_days","print_pack","print_pack_push","print_copies","print_single_page_two","print_pack_delay","phone_notifications","push_format","report_format","summary_image","summary_theme","summary_scale","command_scope","poll_seconds"]
        token_cfg = {k: ov_now[k] for k in base_cfg_keys}
        token_cfg["subscriptions"] = json.loads(json.dumps(ov_now["subscriptions"]))
        token_cfg["access_token"] = "wrong-token"
        code, ret = h.panel("save", {"config": token_cfg})
        ok("token.wrong_save_ok", ret.get("result", {}).get("ok"), ret)
        h.config(ret["result"]["config"])
        ok("token.wrong_reload", bool(wait_until(lambda: h.overview().get("token_set") is True, 5)))
        r = h.poll()
        ok("token.wrong_reports_401", not r.get("ok") and any("401" in e and "令牌" in e for e in r.get("errors", [])), r)
        code, ret = h.panel("health", {})
        ok("token.wrong_health_explains", ret.get("result", {}).get("ok") is False and "401" in ret.get("result", {}).get("detail", ""), ret.get("result"))
        token_cfg["access_token"] = "site-secret-token"
        ret = h.panel("save", {"config": token_cfg})[1]
        h.config(ret["result"]["config"])
        ok("token.restore_right", bool(wait_until(lambda: h.overview().get("token_set") is True, 5)))
        token_cfg["access_token"] = ""
        code, ret = h.config(token_cfg)
        ok("token.clear_save_ok", ret.get("ok"), ret)
        ok("token.cleared_reload", bool(wait_until(lambda: h.overview().get("token_set") is False, 5)), h.overview().get("token_set"))
        code, ret = h.panel("health", {})
        ok("token.missing_health_explains", ret.get("result", {}).get("ok") is False and ret.get("result", {}).get("label") == "未设置令牌", ret.get("result"))
        r = h.poll()
        ok("token.missing_poll_explains", not r.get("ok") and any("尚未配置只读令牌" in e for e in r.get("errors", [])), r)
        # 留空表示不修改：面板草稿不带 token，走宿主合并后原令牌保留
        token_cfg.pop("access_token", None)
        ret = h.panel("save", {"config": token_cfg})[1]
        h.config(token_cfg)
        ok("token.omitted_keeps_empty", bool(wait_until(lambda: h.overview().get("token_set") is False, 5)))
        token_cfg["access_token"] = "site-secret-token"
        ret = h.panel("save", {"config": token_cfg})[1]
        code, saved = h.config(ret["result"]["config"])
        ok("token.restore_after_checks", saved.get("ok") and bool(wait_until(lambda: h.overview().get("token_set") is True, 5)), saved)
        code, ret = h.panel("preview", {"view": "本班", "theme": "light"})
        pr = ret.get("result", {})
        ok("panel.preview_text_fallback", pr.get("ok") and not pr.get("has_card") and "本班统计" in pr.get("text", ""), pr)
        with SITE["lock"]:
            SITE["summaries"]["本班"] = {"text": "本班统计：今日新单 2 份", "card": {"docs": 2, "sequences": 1}}
        code, ret = h.panel("test_send", {"target": "wechat:private:wxid_boss", "view": "本班", "format": "text"})
        ok("panel.test_send_delivers", ret.get("result", {}).get("ok") and wait_until(lambda: any("本班统计" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), 8), ret)
        ok("panel.test_send_via_wechat_only", not h.outbox(qq_port, "wxid_boss"), h.outbox(qq_port, "wxid_boss"))
        # 清空测试输出前先确认后续消息计数；记录基线
        base_boss = len(h.outbox(wx_port, "wxid_boss"))

        # 3.3 收件箱：旧 seen 不重发 / 新事件去重 / 指纹与 rev / 无微信登录不串 QQ
        with SITE["lock"]:
            SITE["etag"] = '"e1"'
            SITE["inbox"] = {
                "events": [
                    {"key": "id:pre", "created": T0 - 100, "kind": "board", "ready": True, "digest": "anything", "rev": 2, "sequences": ["第 9 序｜美辰 · 雾灯"]},
                    {"key": "id:evt1", "created": T0, "kind": "board", "ready": True, "digest": "d1", "rev": 2,
                     "sequences": ["第 1 序｜美辰 · 雾灯\n看板 RLN261209646226 · 12-09 18:26 出单\n\n2 种零件 · 4 EA · 1 个地址 · 库位 1P06\n9493J16 左｜2 EA｜地址 1\n9494K34 右｜2 EA｜地址 2"],
                     "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯", "board": "RLN261209646226"},
                ],
                "pending": [{"key": "id:wait1", "created": T0, "kind": "board", "label": "第 3 序｜美辰 · 雾灯", "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"}],
                "handoff": None,
            }
        before_notify = len(notify_log.read_text().splitlines()) if notify_log.exists() else 0
        r = h.poll()
        ok("inbox.poll_ok", r.get("ok"), r)
        ok("inbox.seen_prevents_older_event_resend", wait_until(lambda: len(h.outbox(wx_port, "wxid_boss")) > base_boss, 4) and not any("第 9 序" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), h.outbox_text(wx_port, "wxid_boss")[-3:])
        pushed = [m for m in h.outbox(wx_port, "wxid_boss") if "第 1 序" in m.get("content", "")]
        ok("inbox.new_event_pushed_wechat", len(pushed) == 1 and not h.outbox(qq_port, "wxid_boss"), len(pushed))
        # pending 只发手机通知，不发群消息
        ok("inbox.pending_no_group_text", not any("第 3 序" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")))
        nt = notify_log.read_text() if notify_log.exists() else ""
        ok("inbox.pending_phone_notify", "第 3 序｜美辰 · 雾灯" in nt and "明细待齐" in nt, nt[:200])
        ok("inbox.new_order_phone_notify", "美辰 · 雾灯" in nt and "1 单" in nt, nt[-200:])
        # 强制重复轮询：相同 digest 不重发
        h.poll(); time.sleep(0.4)
        ok("inbox.same_digest_no_resend", len([m for m in h.outbox(wx_port, "wxid_boss") if "第 1 序" in m.get("content", "")]) == 1)
        # 改 digest -> 重发；改 rev 同 digest -> 不重发；之后同 rev 改 digest -> 重发
        with SITE["lock"]:
            SITE["inbox"]["events"][1]["digest"] = "d2"
        h.poll(); time.sleep(0.4)
        ok("inbox.changed_digest_resent", len([m for m in h.outbox(wx_port, "wxid_boss") if "第 1 序" in m.get("content", "")]) == 2)
        with SITE["lock"]:
            SITE["inbox"]["events"][1]["rev"] = 3
        h.poll(); time.sleep(0.4)
        ok("inbox.rev_change_no_resend", len([m for m in h.outbox(wx_port, "wxid_boss") if "第 1 序" in m.get("content", "")]) == 2)
        with SITE["lock"]:
            SITE["inbox"]["events"][1]["digest"] = "d3"
        h.poll(); time.sleep(0.4)
        ok("inbox.new_rev_digest_resent", len([m for m in h.outbox(wx_port, "wxid_boss") if "第 1 序" in m.get("content", "")]) == 3)
        state = json.loads((gdir / "wechat.json").read_text(encoding="utf-8"))
        seen = state["routes"]["wechat:private:wxid_boss|||"]["seen"]
        ok("state.seen_persisted", seen.get("id:evt1", {}).get("digest") == "d3" and seen.get("id:evt1", {}).get("rev") == 3, seen)

        # 配送单按单只提醒一次：后续摘要/状态变化不再重发
        with SITE["lock"]:
            SITE["inbox"]["pending"] = []
            SITE["inbox"]["events"] = [{
                "key": "delivery:dup1", "created": T0 + 1, "kind": "delivery", "ready": True,
                "digest": "dd1", "rev": 2,
                "sequences": ["看板件配送单｜物产 · 需发货\n配送编号 RLN9-001 · 看板 RLN9\n\n物料 C｜1 EA\n\n出单 12-23 07:05 · 待发货"],
                "supplier": "物产", "suppliers": ["物产"], "part": "", "board": "RLN9",
                "outbound": "PDO9", "delivery_no": "RLN9-001", "seq": None, "direction": "",
            }]
        h.poll()
        ok("inbox.delivery_pushed_once", wait_until(lambda: len([m for m in h.outbox(wx_port, "wxid_boss") if "配送编号 RLN9-001" in m.get("content", "")]) == 1, 8), h.outbox_text(wx_port, "wxid_boss")[-2:])
        with SITE["lock"]:
            SITE["inbox"]["events"][0]["digest"] = "dd2"
            SITE["inbox"]["events"][0]["sequences"] = ["看板件配送单｜物产 · 发货状态待补\n配送编号 RLN9-001 · 看板 RLN9\n\n物料 C｜1 EA\n\n出单 12-23 07:05 · 发货状态待补"]
        h.poll(); time.sleep(0.4)
        ok("inbox.delivery_digest_change_no_resend", len([m for m in h.outbox(wx_port, "wxid_boss") if "配送编号 RLN9-001" in m.get("content", "")]) == 1, h.outbox_text(wx_port, "wxid_boss")[-2:])

        # 路由筛选：物产单不进只收美辰的组
        with SITE["lock"]:
            SITE["inbox"]["pending"] = []
            SITE["inbox"]["events"] = [{"key": "id:evt2", "created": T0, "kind": "board", "ready": True, "digest": "s1", "rev": 2,
                                        "sequences": ["第 2 序｜物产 · 前轮眉前段"], "supplier": "物产", "suppliers": ["物产"], "part": "前轮眉前段"}]
        # 更新第一组只收美辰，第二组只收物产
        cfg_now = json.loads((ROOT / "crates/plugins/gles/manifest.json").read_text(encoding="utf-8"))
        ov = h.overview()
        # 通过面板草稿修改订阅筛选并保存（走 console 通道）
        newsubs = ov["subscriptions"]
        newsubs[0]["suppliers"] = ["美辰"]
        newsubs[1]["suppliers"] = ["物产"]
        code, ret = h.panel("save", {"config": {"site_url": site_base + "/", "period_times": ["07:06"], "report_gap_minutes": 3, "summary_scale": 2.0, "print_copies": 2, "print_pack_delay": 0, "poll_seconds": 600, "command_scope": "any", "subscriptions": newsubs}})
        code, saved = h.config(ret["result"]["config"])
        ok("config.filter_update", ret.get("result", {}).get("ok") and saved.get("ok"), saved)
        h.poll()
        ok("route.filter_supplier_routes_to_group", bool(h.wait_text(wx_port, "51821155070@chatroom", "第 2 序｜物产", 8)) and not any("第 2 序｜物产" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), h.outbox_text(wx_port, "51821155070@chatroom"))
        # 恢复无筛选，便于后续报告/打印测试
        newsubs[0]["suppliers"] = []; newsubs[1]["suppliers"] = []
        ret = h.panel("save", {"config": {"site_url": site_base + "/", "period_times": ["07:06"], "report_gap_minutes": 3, "summary_scale": 2.0, "print_copies": 2, "print_pack_delay": 0, "poll_seconds": 600, "command_scope": "any", "subscriptions": newsubs}})[1]
        h.config(ret["result"]["config"])

        # 失败重试：微信实现端第一次 503（明确失败），插件应回滚 seen 并在下一轮补发一次
        with SITE["lock"]:
            SITE["inbox"]["events"] = [{"key": "id:retry1", "created": T0, "kind": "board", "ready": True, "digest": "r1", "rev": 2,
                                        "sequences": ["第 4 序｜美辰 · 雾灯\n重试消息"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"}]
        http_json(f"http://127.0.0.1:{wx_port}/mock/fault", {"mode": "error_before_record", "count": 1})
        r1 = h.poll()
        time.sleep(0.4)
        ok("send.definite_failure_reported", any("重试" in e or "未接受" in e for e in r1.get("errors", [])) or r1.get("ok") is False, r1)
        r2 = h.poll()
        ok("send.retry_delivers_once", wait_until(lambda: len([m for m in h.outbox(wx_port, "wxid_boss") if "重试消息" in m.get("content", "")]) == 1, 8), h.outbox_text(wx_port, "wxid_boss")[-3:])
        h.poll(); time.sleep(0.3)
        ok("send.retry_no_duplicate", len([m for m in h.outbox(wx_port, "wxid_boss") if "重试消息" in m.get("content", "")]) == 1)
        # 不明确回执（写后 500）：按已发处理，不重发
        with SITE["lock"]:
            SITE["inbox"]["events"] = [{"key": "id:amb1", "created": T0, "kind": "board", "ready": True, "digest": "a1", "rev": 2,
                                        "sequences": ["第 5 序｜美辰 · 雾灯\n不明确消息"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"}]
        http_json(f"http://127.0.0.1:{wx_port}/mock/fault", {"mode": "error_after_record", "count": 1})
        h.poll(); time.sleep(0.4)
        h.poll(); time.sleep(0.4)
        ok("send.ambiguous_no_resend", len([m for m in h.outbox(wx_port, "wxid_boss") if "不明确消息" in m.get("content", "")]) == 1, len([m for m in h.outbox(wx_port, "wxid_boss") if "不明确消息" in m.get("content", "")]))

        # 3.4 一批超过 8 条：先 8 条、下一轮继续
        with SITE["lock"]:
            SITE["inbox"]["pending"] = []
            SITE["inbox"]["events"] = [{"key": f"id:batch{i}", "created": T0, "kind": "board", "ready": True, "digest": f"b{i}", "rev": 2,
                                        "sequences": [f"第 {i} 序｜美辰 · 雾灯\n批量{i}"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"} for i in range(1, 11)]
        def batch_seen():
            text = "\n".join(m.get("content", "") for m in h.outbox(wx_port, "wxid_boss"))
            return {i for i in range(1, 11) if f"批量{i}" in text}
        h.poll()
        ok("batch.first_8", wait_until(lambda: batch_seen() == set(range(1, 9)), 8), sorted(batch_seen()))
        h.poll()
        ok("batch.remaining_2", wait_until(lambda: batch_seen() == set(range(1, 11)), 8), sorted(batch_seen()))

        # 3.5 指令：只在微信响应；全角前缀 / @ 前缀；统计查询参数；状态
        with SITE["lock"]:
            SITE["inbox"] = {"events": [], "pending": [], "handoff": None}
            SITE["summaries"]["白班"] = {"text": "本班统计：白班专用文本"}
        before_qq = len(h.outbox(qq_port, "51821155070@chatroom"))
        h.send_qq("51821155070@chatroom", "!排序状态")
        time.sleep(1.0)
        ok("command.qq_ignored_when_wechat_live", len(h.outbox(qq_port, "51821155070@chatroom")) == before_qq, h.outbox_text(qq_port, "51821155070@chatroom")[-2:])
        h.send_wx("51821155070@chatroom", "！排序统计 白班 全文")
        ok("command.fullwidth_prefix_summary", bool(h.wait_text(wx_port, "51821155070@chatroom", "本班统计：白班专用文本", 8)))
        summary_reqs = [r for r in SITE["requests"] if r["path"] == "/api/summary"]
        ok("command.summary_view_param", any(r["query"].get("view") == ["白班"] for r in summary_reqs), summary_reqs[-1:])
        h.send_wx("51821155070@chatroom", "@知微 !排序状态")
        ok("command.mention_prefix_status", bool(h.wait_text(wx_port, "51821155070@chatroom", "排序台｜采集在线", 8)))
        h.send_wx("51821155070@chatroom", "!排序统计表")
        time.sleep(1.2)
        ok("command.word_boundary_not_triggered", not any("用法：排序统计" in m.get("content", "") or "白班专用文本" == m.get("content", "") for m in h.outbox(wx_port, "51821155070@chatroom")[-3:]))
        # 指令在后台任务中执行
        code, jobs_data = h.api("/api/jobs")
        kinds = {j.get("kind") for j in (jobs_data or {}).get("jobs", []) if j.get("feature") == "gles"}
        ok("jobs.command_uses_host_job", "command" in kinds and "tick" in kinds, kinds)

        # 3.6 认领码：已有码认领、重复同会话幂等、换会话拒绝、作废、全角前缀
        h.send_wx("wxid_boss", "!排序绑定 abc-234")
        ok("claims.redeem_chat", bool(h.wait_text(wx_port, "wxid_boss", "已认领这个会话：wxid_boss", 8)), h.outbox_text(wx_port, "wxid_boss")[-2:])
        h.send_wx("wxid_boss", "!排序绑定 ABC234")
        ok("claims.redeem_same_session_idempotent", bool(h.wait_text(wx_port, "wxid_boss", "已认领这个会话", 8)))
        h.send_wx("51821155070@chatroom", "!排序认领 ABC234")
        ok("claims.other_session_rejected", bool(h.wait_text(wx_port, "51821155070@chatroom", "已经被另一个会话用了", 8)))
        code, ret = h.panel("claim_create", {"fresh": True})
        new_code = ret.get("result", {}).get("code", "")
        ok("claims.panel_create", ret.get("result", {}).get("ok") and len(new_code) == 6, ret)
        h.set_clock(T0 + 901)
        h.send_wx("wxid_boss", "!排序绑定 " + new_code)
        ok("claims.expired_rejected", bool(h.wait_text(wx_port, "wxid_boss", "认领码不对或已过期", 8)))
        h.set_clock(T0)
        code, ret = h.panel("claim_cancel", {"code": new_code})
        ok("claims.panel_cancel", ret.get("result", {}).get("cancelled"), ret)

        # 3.7 找接收人（走宿主 satori_read → 微信连接）
        code, ret = h.panel("directory", {"q": "王师傅"})
        items = ret.get("result", {}).get("items", [])
        ok("directory.search_contacts", len(items) >= 1 and items[0].get("id") == "wxid_boss", ret)
        code, ret = h.panel("recent", {})
        ok("directory.recent_conversations", any(i.get("id") == "51821155070@chatroom" for i in ret.get("result", {}).get("items", [])), ret)
        http_json(f"http://127.0.0.1:{wx_port}/mock/members", {"members": [{"user": {"id": "wxid_member1", "name": "李师傅"}, "nick": "李"}]})
        code, ret = h.panel("members", {"group": "51821155070@chatroom"})
        ok("directory.group_members", any(i.get("id") == "wxid_member1" for i in ret.get("result", {}).get("items", [])), ret)

        # 3.8 交班 + 周期报告（可控时钟；北京时间；间隔；幂等）
        T_handoff = now_bj(7, 10, 0)
        h.set_clock(T_handoff)
        with SITE["lock"]:
            SITE["inbox"] = {"events": [], "pending": [], "handoff": {"boundary": now_bj(7, 0, 0), "has_orders": True, "text": "全量交班文字", "view": "夜班", "previous": True}}
            SITE["summaries"]["夜班"] = {"text": "夜班交班统计文本", "previous": True, "card": {"docs": 2, "sequences": 1}}
            SITE["summaries"]["周期"] = {"text": "已结束周期统计文本", "previous": True, "card": {"docs": 2, "sequences": 1}}
            SITE["etag"] = None
        before_rep = len([m for m in h.outbox(wx_port, "wxid_boss") if "夜班交班统计文本" in m.get("content", "")])
        h.poll()
        ok("report.handoff_sent", wait_until(lambda: len([m for m in h.outbox(wx_port, "wxid_boss") if "夜班交班统计文本" in m.get("content", "")]) == before_rep + 1, 8), h.outbox_text(wx_port, "wxid_boss")[-3:])
        h.poll(); time.sleep(0.3)
        ok("report.handoff_idempotent", len([m for m in h.outbox(wx_port, "wxid_boss") if "夜班交班统计文本" in m.get("content", "")]) == before_rep + 1)
        ok("report.period_gap_skips_then_fires", not any("已结束周期统计文本" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")))
        h.set_clock(T_handoff + 181)
        h.poll()
        ok("report.period_after_gap_sent", wait_until(lambda: len([m for m in h.outbox(wx_port, "wxid_boss") if "已结束周期统计文本" in m.get("content", "")]) == 1, 8), h.outbox_text(wx_port, "wxid_boss")[-3:])
        h.poll(); time.sleep(0.3)
        ok("report.period_idempotent", len([m for m in h.outbox(wx_port, "wxid_boss") if "已结束周期统计文本" in m.get("content", "")]) == 1)
        pr = [r for r in SITE["requests"] if r["path"] == "/api/summary" and r["query"].get("view") == ["周期"]]
        ok("report.period_requests_previous", pr and pr[-1]["query"].get("previous") == ["1"], pr[-1:])
        # period 不支持的 19:06 不触发（通过面板校验已拒绝，这里验证配置无法写入）
        code, ret = h.panel("save", {"config": {"site_url": site_base + "/", "period_times": ["19:06"], "report_gap_minutes": 3, "summary_scale": 2.0, "print_copies": 2, "print_pack_delay": 0, "poll_seconds": 600, "command_scope": "any", "subscriptions": []}})
        ok("report.period_1906_rejected", not ret.get("result", {}).get("ok"), ret)

        # 3.9 纸单：附件落盘 + 共享目录索引 + 配送单转 A4 + 幂等
        T_pdf = T_handoff + 600
        h.set_clock(T_pdf)
        with SITE["lock"]:
            SITE["inbox"] = {
                "events": [{"key": "id:pdfevt1", "created": T_pdf, "kind": "board", "ready": True, "digest": "p1d", "rev": 2,
                            "sequences": ["第 7 序｜美辰 · 雾灯\nPDF推送正文"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯", "board": "RLN1", "seq": 7,
                            "pdfs": [{"id": "p1", "name": "美辰-雾灯-第7序-看板RLN1-出库单PDO1.pdf", "outbound": "PDO1"}]}],
                "pending": [], "handoff": None,
            }
            SITE["pdfs"]["p1"] = ok_pdf("ORDER-ONE", 1)
            SITE["pdf_status"].pop("p1", None)
            SITE["workbench"] = {"orders": [], "deliveries": []}
        h.poll()
        paper_dir = WORK / "download" / "知微纸单"
        ok("pdf.event_text_pushed", bool(h.wait_text(wx_port, "wxid_boss", "PDF推送正文", 8)))
        p1_path = paper_dir / "2026-12" / "美辰-雾灯-第7序-看板RLN1-出库单PDO1.pdf"
        ok("pdf.saved_to_shared_dir", bool(wait_until(lambda: p1_path.exists() and p1_path.stat().st_size > 1000, 12)), list((paper_dir / "2026-12").glob("*")) if (paper_dir / "2026-12").exists() else "missing dir")
        ok("pdf.valid_pdf", p1_path.read_bytes().startswith(b"%PDF-") and b"%%EOF" in p1_path.read_bytes())
        idx = json.loads((paper_dir / ".zhimei-paper-index.json").read_text(encoding="utf-8"))
        ent = idx.get("papers", {}).get("美辰-雾灯-第7序-看板RLN1-出库单PDO1.pdf", {})
        ok("pdf.index_facts", ent.get("id") == "p1" and ent.get("supplier") == "美辰" and ent.get("part") == "雾灯" and ent.get("board") == "RLN1", ent)
        ok("pdf.file_sent_once", bool(wait_until(lambda: len([m for m in h.outbox(wx_port, "wxid_boss") if "PDO1.pdf" in m.get("content", "") and "<file" in m.get("content", "")]) == 1, 10)), h.outbox_text(wx_port, "wxid_boss")[-3:])
        # 重复轮询不再发
        h.poll(); time.sleep(0.4)
        ok("pdf.file_no_duplicate", len([m for m in h.outbox(wx_port, "wxid_boss") if "PDO1.pdf" in m.get("content", "") and "<file" in m.get("content", "")]) == 1)
        # 配送单：旋转 100×70 标签 → A4 竖版
        with SITE["lock"]:
            SITE["inbox"]["events"] = [{"key": "id:pdfevt2", "created": T_pdf, "kind": "delivery", "ready": True, "digest": "p2d", "rev": 2,
                                        "sequences": ["看板件配送单｜物产 · 需发货\n配送编号 D1"], "suppliers": ["物产"], "part": "左翼子板盖板",
                                        "pdfs": [{"id": "p3", "name": "物产-看板件配送单-左翼子板盖板-看板RLN9.pdf", "outbound": "PDO3"}]}]
            SITE["pdfs"]["p3"] = ok_pdf("DELIVERY", 1, rotate=90, box=(0, 0, 199, 284))
        h.poll()
        p3_path = paper_dir / "2026-12" / "物产-看板件配送单-左翼子板盖板-看板RLN9.pdf"
        ok("pdf.delivery_saved", bool(wait_until(lambda: p3_path.exists(), 12)))
        info = subprocess.check_output(["pdfinfo", str(p3_path)], text=True) if shutil.which("pdfinfo") else ""
        ok("pdf.delivery_converted_a4_portrait", (not info) or ("595" in info.split("Page size:")[1].splitlines()[0] if "Page size:" in info else False), info[:180] if info else "pdfinfo unavailable")
        ok("pdf.delivery_sent_file", bool(wait_until(lambda: any("RLN9.pdf" in m.get("content", "") and "<file" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), 10)))
        # 配送单状态更新（同单 digest 变化）：不再补推第二份 PDF
        with SITE["lock"]:
            SITE["inbox"]["events"][0]["digest"] = "p2d-updated"
            SITE["inbox"]["events"][0]["sequences"] = ["看板件配送单｜物产 · 已发货\n配送编号 D1 · 已发货"]
        h.poll()
        time.sleep(1.2)
        h.poll()
        ok("pdf.delivery_digest_change_no_resend",
           len([m for m in h.outbox(wx_port, "wxid_boss") if "RLN9.pdf" in m.get("content", "") and "<file" in m.get("content", "")]) == 1,
           h.outbox_text(wx_port, "wxid_boss")[-3:])

        # 3.10 打印包：自动增量（防抖 0）、份数（排序单 2 / 配送单 1）、速查、8 页、只推一次、文件名含 ×2 与含速查
        with SITE["lock"]:
            SITE["inbox"] = {"events": [], "pending": [], "handoff": None}
            SITE["pdfs"]["p2"] = ok_pdf("ORDER-TWO", 2)
            SITE["pdfs"]["p3"] = ok_pdf("DELIVERY", 1)
            SITE["pdfs"]["p1"] = ok_pdf("ORDER-ONE", 1)
            SITE["guide"] = ok_pdf("GUIDE", 1)
            SITE["workbench"] = {
                "orders": [
                    {"head": {"id": "o1", "board": "B1", "outbound": "OB1", "created": T_pdf, "status": "1", "pdf_supplier": "供A", "suppliers": ["美辰"]},
                     "supplier_seqs": {"美辰": 1}, "direction": "右后", "part": "雾灯",
                     "pdf_sources": [{"id": "p1", "name": "美辰-雾灯-第1序-看板RLN1-出库单PDO1.pdf", "supplier": "美辰", "board": "RLN1", "outbound": "PDO1"}]},
                    {"head": {"id": "o2", "board": "B2", "outbound": "OB2", "created": T_pdf, "status": "1", "pdf_supplier": "供A", "suppliers": ["美辰"]},
                     "supplier_seqs": {"美辰": 2}, "part": "雾灯",
                     "pdf_sources": [{"id": "p2", "name": "美辰-雾灯-第2序-看板RLN2-出库单PDO2.pdf", "supplier": "美辰", "board": "RLN2", "outbound": "PDO2"}]},
                ],
                "deliveries": [
                    {"head": {"id": "d1", "shipped": False, "created": T_pdf, "pdf_supplier": "物产", "suppliers": ["物产"]}, "part": "左翼子板盖板",
                     "pdf_sources": [{"id": "p3", "name": "物产-看板件配送单-左翼子板盖板-看板RLN9.pdf", "supplier": "物产"}]},
                ],
            }
        # 等后台补发收尾后，再用一条新单触发自动打印包（覆盖两条订阅；打印状态为空 = 都未打印）
        wait_until(lambda: all(j.get("status") not in ("queued", "running") for j in h.api("/api/jobs")[1].get("jobs", []) if j.get("feature") == "gles"), 10)
        h.write_state({})
        before_packs = set(os.listdir(paper_dir / "打印包")) if (paper_dir / "打印包").exists() else set()
        with SITE["lock"]:
            SITE["inbox"]["events"] = [{"key": "id:packtrigger", "created": T_pdf + 1, "kind": "board", "ready": True, "digest": "pt1", "rev": 2,
                                        "sequences": ["第 10 序｜美辰 · 雾灯\n打包触发"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"}]
        h.poll()
        # 等待自动打印包出现并发送（drain job）
        def pack_files():
            p = paper_dir / "打印包"
            return sorted(x for x in os.listdir(p) if x.endswith(".pdf")) if p.exists() else []
        ok("pack.auto_built", bool(wait_until(lambda: any("×2" in n and "含速查" not in n for n in pack_files()), 25)), pack_files())
        new_pack = next((n for n in pack_files() if "×2" in n and "含速查" not in n), "")
        pack_path = paper_dir / "打印包" / new_pack
        ok("pack.auto_built_push", bool(wait_until(lambda: any(new_pack in m.get("content", "") and "<file" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), 12)), h.outbox_text(wx_port, "wxid_boss")[-3:])
        ok("pack.no_guide_fetch", SITE.get("guide_signature_ok") is None, SITE.get("guide_signature_ok"))
        pages = None
        if shutil.which("pdfinfo"):
            info = subprocess.check_output(["pdfinfo", str(pack_path)], text=True)
            pages = next((int(l.split(":")[1]) for l in info.splitlines() if l.startswith("Pages:")), None)
        ok("pack.pages_7", pages == 7 or (pages is None and pack_path.stat().st_size > 1000), pages)
        raw = pack_path.read_bytes()
        pack_text = subprocess.check_output(["pdftotext", str(pack_path), "-"], text=True) if shutil.which("pdftotext") else ""
        ok("pack.contains_all_parts", all(x in pack_text for x in ["ORDER-ONE", "ORDER-TWO", "DELIVERY"]) and "GUIDE" not in pack_text, (len(raw), pack_text[:200], pack_text.count("ORDER-ONE"), pack_text.count("DELIVERY")))
        pidx = json.loads((paper_dir / ".zhimei-paper-index.json").read_text(encoding="utf-8"))
        pe = pidx.get("packs", {}).get(new_pack, {})
        ok("pack.manifest_facts", pe.get("copies") == 2 and pe.get("pages") == 7 and len(pe.get("items", [])) == 3 and "guide_count" not in pe, pe)
        st = json.loads((gdir / "wechat.json").read_text(encoding="utf-8"))
        pr_rt = st["routes"]["wechat:private:wxid_boss|||"]
        ok("pack.state_pending_sent", pr_rt["pending_pack"]["name"] == new_pack and pr_rt["pending_pack"]["sent"] == new_pack, pr_rt["pending_pack"])
        ok("pack.state_packed_items", all(k in pr_rt["packed_items"] for k in ["p1", "p2", "p3"]), list(pr_rt["packed_items"]))
        # 无新单不再重复建包
        h.poll(); time.sleep(0.6)
        ok("pack.auto_no_duplicate", len(pack_files()) == len(before_packs | {new_pack}), pack_files())
        ok("pack.push_once", len([m for m in h.outbox(wx_port, "wxid_boss") if new_pack in m.get("content", "")]) == 1)

        # 3.11 手动指令：状态 / 新 / 上次 / 补打 / 全部 / 单份 / 错误用法 / 帮助
        chat = "51821155070@chatroom"
        before_pack_msg = len(h.outbox(wx_port, chat))
        h.send_wx(chat, "!排序打印 状态")
        ok("print.status_command", bool(h.wait_text(wx_port, chat, "待出库 3 份：排序单 2 · 配送单 1", 10)) and bool(h.wait_text(wx_port, chat, "已合包 3", 10)), h.outbox_text(wx_port, chat)[-3:])
        h.send_wx(chat, "!排序打印")
        ok("print.new_empty_explains_packed", bool(h.wait_text(wx_port, chat, "已在之前的打印包里", 10)), h.outbox_text(wx_port, chat)[-2:])
        files_before = len(pack_files())
        resend_before = len([m for m in h.outbox(wx_port, chat) if new_pack in m.get("content", "") and "<file" in m.get("content", "")])
        h.send_wx(chat, "!排序打印 上次")
        ok("print.last_resend", bool(h.wait_text(wx_port, chat, "已重发最近的打印包", 10)) and len([m for m in h.outbox(wx_port, chat) if new_pack in m.get("content", "") and "<file" in m.get("content", "")]) == resend_before + 1 and len(pack_files()) == files_before, (resend_before, h.outbox_text(wx_port, chat)[-3:]))
        h.send_wx(chat, "!排序打印 帮助")
        ok("print.help_text", bool(h.wait_text(wx_port, chat, "用法：!排序打印 [范围] [类型]", 10)))
        h.send_wx(chat, "!排序打印 未打印 全部")
        ok("print.conflict_usage_error", bool(h.wait_text(wx_port, chat, "只能选一个", 10)))
        h.send_wx(chat, "!排序打印 补打")
        ok("print.reprint_empty_when_not_printed", bool(h.wait_text(wx_port, chat, "当前没有「已打印但还没出库」", 10)))
        # 手动未打印 排序单：2 份排序单 ×2 份 + 速查 1 张 = 1*2 + 2*2 + 1 = 7 页
        h.send_wx(chat, "!排序打印 未打印 排序单")
        ok("print.manual_unprinted_boards", bool(h.wait_text(wx_port, chat, "已按「未打印」合并 2 份待出库纸单", 15)), h.outbox_text(wx_port, chat)[-2:])
        ok("print.manual_summary_wording", any("每份 2 份" in m.get("content", "") and "包含：雾灯 2 份" in m.get("content", "") for m in h.outbox(wx_port, chat)), h.outbox_text(wx_port, chat)[-3:])
        ok("print.no_guide_pdf", SITE.get("guide_signature_ok") is None, SITE.get("guide_signature_ok"))

        # 3.12 打印 App 状态联动：标记已打印 -> 补打 / 未打印
        files_map = {}
        for item in pe.get("items", []):
            rel = item.get("path", "")
            if not rel: continue
            f = paper_dir / rel
            if not f.exists(): continue
            stt = f.stat()
            name = f.name
            files_map[name] = {"mtime": stt.st_mtime_ns // 1_000_000, "size": stt.st_size, "printed_at": int(time.time() * 1000),
                               "pinned_until": 0, "manual_unprinted": False, "source": "cv81", "sha256": ""}
        h.write_state(files_map)
        h.send_wx(chat, "!排序打印 补打")
        ok("print.reprint_after_app_marked", bool(h.wait_text(wx_port, chat, "已按「补打」合并 3 份待出库纸单", 15)), h.outbox_text(wx_port, chat)[-2:])
        ok("pack.superseded_removed", not any("2份×2" in x.name for x in (paper_dir / "打印包").glob("*.pdf")), [x.name for x in (paper_dir / "打印包").glob("*.pdf")])
        h.send_wx(chat, "!排序打印 全部 配送单")
        # 单份（配送单只有 1 份）：直接发原纸单
        ok("print.single_delivery_direct", bool(h.wait_text(wx_port, chat, "已按「全部」发送 1 份纸单（单份不合并）", 15)), h.outbox_text(wx_port, chat)[-2:])
        h.poll(); time.sleep(0.4)
        # 打印包推送关闭：新包只落盘不推群
        h.write_state(files_map)
        cur = h.overview()
        cfg_obj = {k: cur[k] for k in ["enabled","site_url","reminders_enabled","shift_report_enabled","period_report_enabled","period_times","report_gap_minutes","pdf_attachments","pdf_keep_days","print_pack","print_pack_push","print_copies","print_single_page_two","print_pack_delay","phone_notifications","push_format","report_format","summary_image","summary_theme","summary_scale","command_scope","poll_seconds"]}
        cfg_obj["subscriptions"] = cur["subscriptions"]; cfg_obj["print_pack_push"] = False
        code, ret = h.panel("save", {"config": cfg_obj})
        code, saved = h.config(ret["result"]["config"])
        ok("pack.push_off_config", saved.get("ok"), saved)
        h.send_wx(chat, "!排序打印 全部 排序单")
        ok("pack.push_off_manual_still_summary", bool(h.wait_text(wx_port, chat, "已按「全部」合并 2 份待出库纸单", 15)))
        time.sleep(0.5)
        # 恢复 print_pack_push
        cfg_obj["print_pack_push"] = True
        ret = h.panel("save", {"config": cfg_obj})[1]; h.config(ret["result"]["config"])

        # 3.13 结果缓存/后台任务不阻塞：慢 PDF 下载期间，同群 !排序状态 仍立即回复
        with SITE["lock"]:
            SITE["inbox"] = {
                "events": [{"key": "id:slowpdf", "created": T_pdf + 60, "kind": "board", "ready": True, "digest": "sp1", "rev": 2,
                            "sequences": ["第 8 序｜美辰 · 雾灯\n慢纸单测试"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯",
                            "pdfs": [{"id": "pslow", "name": "慢纸单-测试.pdf"}]}],
                "pending": [], "handoff": None,
            }
            SITE["pdfs"]["pslow"] = ok_pdf("SLOW", 1)
            SITE["pdf_delay"]["pslow"] = 1.2
        h.set_clock(T_pdf + 60)
        h.poll()
        ok("jobs.slow_pdf_event_text_pushed", bool(h.wait_text(wx_port, "wxid_boss", "慢纸单测试", 8)))
        t0 = time.perf_counter()
        h.send_wx(chat, "!排序状态")
        ok("jobs.command_not_blocked_by_drain", bool(h.wait_text(wx_port, chat, "排序台｜采集在线", 6)))
        cmd_ms = round((time.perf_counter() - t0) * 1000, 1)
        report["slow_pdf_command_ms"] = cmd_ms
        ok("jobs.command_latency_under_1s", cmd_ms < 1000, cmd_ms)
        ok("jobs.slow_pdf_eventually_ready", bool(wait_until(lambda: (paper_dir / "2026-12" / "慢纸单-测试.pdf").exists(), 15)), "missing slow pdf")
        SITE["pdf_delay"]["pslow"] = 0

        # 3.14 PDF 失败退避与重启恢复（持久队列）
        with SITE["lock"]:
            SITE["inbox"] = {
                "events": [{"key": "id:failpdf", "created": T_pdf + 120, "kind": "board", "ready": True, "digest": "fp1", "rev": 2,
                            "sequences": ["第 9 序｜美辰 · 雾灯\n失败重试纸单"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯",
                            "pdfs": [{"id": "pfail", "name": "失败重试纸单.pdf"}]}],
                "pending": [], "handoff": None,
            }
            SITE["pdfs"]["pfail"] = ok_pdf("RETRYPDF", 1)
            SITE["pdf_status"]["pfail"] = 503
        h.set_clock(T_pdf + 120)
        h.poll()
        def fail_pending():
            st = json.loads((gdir / "wechat.json").read_text())
            return st["routes"]["wechat:private:wxid_boss|||"]["pdfs"].get("pfail")
        ok("pdf.failure_queued", bool(wait_until(lambda: fail_pending() is not None, 8)))
        ok("pdf.failure_backoff_recorded", bool(wait_until(lambda: (fail_pending() or {}).get("tries", 0) >= 1 and (fail_pending() or {}).get("next", 0) > T_pdf + 120, 10)), fail_pending())
        # 重启宿主：队列从 wechat.json 恢复，不丢单
        h.close()
        with SITE["lock"]:
            SITE["pdf_status"]["pfail"] = 200
        h.start()
        h.set_clock(T_pdf + 180)
        h.poll()
        ok("pdf.restart_recovery", bool(wait_until(lambda: (paper_dir / "2026-12" / "失败重试纸单.pdf").exists(), 15)))

        # 3.15 图片：新单卡片图 + 统计卡片图 + 预览图（Chromium 真出图）
        ov = h.overview()
        cfg_img = {k: ov[k] for k in ["enabled","site_url","reminders_enabled","shift_report_enabled","period_report_enabled","period_times","report_gap_minutes","pdf_attachments","pdf_keep_days","print_pack","print_pack_push","print_copies","print_single_page_two","print_pack_delay","phone_notifications","summary_image","summary_theme","summary_scale","command_scope","poll_seconds"]}
        subs_img = json.loads(json.dumps(ov["subscriptions"]))
        for sub in subs_img:
            sub["format"] = ""
        cfg_img.update({"subscriptions": subs_img, "push_format": "image", "report_format": "image", "summary_image": True})
        ret = h.panel("save", {"config": cfg_img})[1]; h.config(ret["result"]["config"])
        with SITE["lock"]:
            SITE["inbox"] = {
                "events": [{"key": "id:cardevt", "created": T_pdf + 200, "kind": "board", "ready": True, "digest": "c1", "rev": 2,
                            "sequences": ["第 6 序｜美辰 · 雾灯\n看板 RLN261209646226 · 12-09 18:26 出单\n\n1 种零件 · 23 EA · 1 个地址 · 库位 1P06\n6608509493K34 右｜23 EA｜地址 1-37 奇数"],
                            "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯", "board": "RLN261209646226",
                            "pdfs": [{"id": "pcard", "name": "美辰-雾灯-第6序-看板RLN261209646226-出库单PDO1.pdf"}]}],
                "pending": [], "handoff": None,
            }
            SITE["summaries"]["本班"] = {
                "text": "本班统计文字兜底",
                "card": {"title": "排序统计", "label": "白班", "view": "白班", "window": "07:00–19:00", "date": "12-23", "weekday": "周三",
                         "start": T_pdf, "through": T_pdf, "now": T_pdf, "lag": 30, "docs": 3, "sequences": 1, "quantities": "23 EA",
                         "headline": "3 单", "locations": ["1P06"], "material_count": 1, "board_count": 1, "sog": 1, "soo": 0, "mixed": 0,
                         "suppliers": [{"name": "美辰", "docs": 3}], "pending": 2, "shifts": {"day": 2, "night": 1}, "deliveries": {"total": 1, "waiting": 1},
                         "notes": [], "prefix": "RLN2612",
                         "ranges": [{"part": "雾灯", "docs": 3, "sequences": 1, "pending": 2, "suppliers": [
                             {"name": "美辰", "docs": 3, "sequences": 1, "omitted": 0, "pending": 2,
                              "spans": [{"date": "2026-12-23", "day": "今日", "seqs": "1", "count": 1}]}]}],
                         "groups": [{"name": "左前雾灯装饰罩总成", "count": 1, "docs": 3, "quantity_text": "23 EA", "items": [
                             {"key": "9493J16", "side": "右", "quantity_text": "23 EA", "docs": 3, "seq_text": "1", "boards": ["09921"], "location_text": "1P06", "notes": []}]}],
                         "total_items": 1},
            }
        with SITE["lock"]:
            SITE["guide_json"] = {"entries": [{
                "id": "pcard", "group": "fog|pcard", "supplier": "美辰", "part": "雾灯",
                "seq": 6, "rack": {"key": "fog", "label": "雾灯排序架", "cols": 16, "rows": 3,
                                   "capacity": 48, "physical": 48, "split": 0},
                "cells": [{"slot": 1, "addr": "1", "direction": "", "code": "9493K34",
                           "tag": "宫廷米", "paint": "宫廷米", "variant": "", "own": True}],
                "separators": [], "reserved": [], "mapping": [], "mixed": False,
            }]}
        h.set_clock(T_pdf + 200)
        h.poll()
        img_msg = wait_until(lambda: next((m for m in h.outbox(wx_port, "wxid_boss") if "新单-" in m.get("content", "") and "<img" in m.get("content", "")), None), 25)
        ok("card.new_order_image", bool(img_msg), h.outbox_text(wx_port, "wxid_boss")[-2:])
        guide_req = next((r for r in SITE["requests"] if r["path"] == "/api/sort-guide/pcard"), None)
        ok("card.new_order_guide_fetched", bool(guide_req and guide_req["query"].get("format") == ["json"]), guide_req)
        # 统计指令出图且不补文字
        before_sum = len(h.outbox(wx_port, chat))
        h.send_wx(chat, "!排序统计")
        ok("card.summary_image_sent", bool(h.wait_out(wx_port, chat, lambda m: "排序统计-" in m.get("content", "") and "<img" in m.get("content", ""), 25)), h.outbox_text(wx_port, chat)[-2:])
        time.sleep(0.5)
        ok("card.summary_no_duplicate_text", not any("本班统计文字兜底" in m.get("content", "") for m in h.outbox(wx_port, chat)[before_sum:]))
        # 面板预览出图（base64）
        code, ret = h.panel("preview", {"view": "本班", "theme": "dark", "scale": 2.0})
        pr = ret.get("result", {})
        img_b64 = pr.get("image", "")
        ok("card.panel_preview_image", pr.get("ok") and len(img_b64) > 1000 and image_is_jpeg(img_b64), (len(img_b64), img_b64[:16]))
        # 关闭 summary_image 时改发文字（配置热更）
        cfg_img["summary_image"] = False; cfg_img["push_format"] = "text"; cfg_img["report_format"] = "text"
        ret = h.panel("save", {"config": cfg_img})[1]; h.config(ret["result"]["config"])
        h.send_wx(chat, "!排序统计")
        ok("card.summary_text_when_disabled", bool(h.wait_text(wx_port, chat, "本班统计文字兜底", 10)))

        # 3.15b 扩展：command_scope=routes、图文 both、报告出图/图文、延迟归拢、审计
        ov = h.overview()
        keys_cfg = ["enabled","site_url","reminders_enabled","shift_report_enabled","period_report_enabled","period_times","report_gap_minutes","pdf_attachments","pdf_keep_days","print_pack","print_pack_push","print_copies","print_single_page_two","print_pack_delay","phone_notifications","push_format","report_format","summary_image","summary_theme","summary_scale","command_scope","poll_seconds"]
        def push_cfg(updates):
            cur = h.overview()
            obj = {k: cur[k] for k in keys_cfg}
            obj["subscriptions"] = json.loads(json.dumps(cur["subscriptions"]))
            obj.update(updates)
            ret = h.panel("save", {"config": obj})[1]
            assert ret.get("result", {}).get("ok"), ret
            saved = h.config(ret["result"]["config"])[1]
            assert saved.get("ok"), saved
            return obj
        # command_scope=routes：非推送会话的指令不响应；推送会话响应
        push_cfg({"command_scope": "routes"})
        h.send_wx("777777@chatroom", "!排序状态")
        time.sleep(1.2)
        ok("command.scope_routes_ignores_unknown_session", not any("排序台｜采集在线" in m.get("content", "") for m in h.outbox(wx_port, "777777@chatroom")), h.outbox_text(wx_port, "777777@chatroom")[-2:])
        h.send_wx("51821155070@chatroom", "!排序状态")
        ok("command.scope_routes_allows_route_session", bool(h.wait_text(wx_port, "51821155070@chatroom", "排序台｜采集在线", 8)))
        cfg_scope = push_cfg({"command_scope": "any"})
        # 新单 both：先图后文
        subs = cfg_scope["subscriptions"]
        for sub in subs:
            sub["format"] = "both"
        cfg_both = push_cfg({"subscriptions": subs, "push_format": "image", "report_format": "text", "summary_image": False})
        with SITE["lock"]:
            SITE["inbox"] = {"events": [{"key": "id:both1", "created": T_pdf + 300, "kind": "board", "ready": True, "digest": "bo1", "rev": 2,
                                         "sequences": ["第 11 序｜美辰 · 雾灯\n\n1 种零件 · 1 EA · 1 个地址 · 库位 1P06\n9493J16 左｜1 EA｜地址 1"],
                                         "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"}], "pending": [], "handoff": None}
        h.set_clock(T_pdf + 300)
        h.poll()
        both_img = wait_until(lambda: next((m for m in h.outbox(wx_port, "wxid_boss") if "新单-" in m.get("content", "") and "<img" in m.get("content", "")), None), 25)
        both_txt = wait_until(lambda: next((m for m in h.outbox(wx_port, "wxid_boss") if "第 11 序｜美辰 · 雾灯" in m.get("content", "")), None), 8)
        ok("push.both_sends_image_and_text", bool(both_img) and bool(both_txt), h.outbox_text(wx_port, "wxid_boss")[-2:])
        # 报告出图与图文：image 只发图；both 图文都发
        SITE["summaries"]["白班"] = {"text": "白班报告图文文本", "card": {"docs": 2, "sequences": 1}}
        cfg_rep = push_cfg({"subscriptions": [{**subs[0], "format": ""}, {**subs[1], "format": ""}], "report_format": "image", "report_gap_minutes": 0})
        t_rep = T_pdf + 400
        h.set_clock(t_rep)
        with SITE["lock"]:
            SITE["inbox"] = {"events": [], "pending": [], "handoff": {"boundary": t_rep, "has_orders": True, "text": "fallback", "view": "白班", "previous": False}}
        h.poll()
        ok("report.image_only_no_text", bool(wait_until(lambda: any("排序统计-" in m.get("content", "") and "<img" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), 25)) and not any("白班报告图文文本" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), h.outbox_text(wx_port, "wxid_boss")[-2:])
        push_cfg({"report_format": "both", "report_gap_minutes": 0})
        t_rep2 = t_rep + 30
        h.set_clock(t_rep2)
        with SITE["lock"]:
            SITE["inbox"]["handoff"] = {"boundary": t_rep2, "has_orders": True, "text": "fallback", "view": "白班", "previous": False}
            SITE["etag"] = None
        h.poll()
        ok("report.both_sends_image_and_text", bool(wait_until(lambda: any("白班报告图文文本" in m.get("content", "") for m in h.outbox(wx_port, "wxid_boss")), 25)) and len([m for m in h.outbox(wx_port, "wxid_boss") if "排序统计-" in m.get("content", "") and "<img" in m.get("content", "")]) >= 2, h.outbox_text(wx_port, "wxid_boss")[-3:])
        # 延迟归拢：print_pack_delay=5，期间不建包；到点后归拢新单
        pack_dir_path = paper_dir / "打印包"
        before_delay = len(list(pack_dir_path.glob("*.pdf"))) if pack_dir_path.exists() else 0
        cfg_delay = push_cfg({"subscriptions": [{**subs[0], "format": ""}, {**subs[1], "format": ""}], "print_pack_delay": 5, "print_copies": 1, "print_pack_push": False, "report_format": "text", "push_format": "text"})
        h.write_state({})
        t_delay = t_rep2 + 100
        h.set_clock(t_delay)
        with SITE["lock"]:
            SITE["inbox"] = {"events": [{"key": "id:delaytrigger", "created": t_delay, "kind": "board", "ready": True, "digest": "dt1", "rev": 2,
                                          "sequences": ["第 12 序｜美辰 · 雾灯\n延迟触发"], "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"}],
                              "pending": [], "handoff": None}
            SITE["pdfs"]["p4"] = ok_pdf("ORDER-FOUR", 1)
            SITE["pdfs"]["p5"] = ok_pdf("ORDER-FIVE", 1)
            SITE["workbench"] = {
                "orders": [
                    {"head": {"id": "o4", "board": "B4", "outbound": "OB4", "created": t_delay, "status": "1", "pdf_supplier": "美辰", "suppliers": ["美辰"]}, "part": "雾灯",
                     "pdf_sources": [{"id": "p4", "name": "美辰-雾灯-第4序-看板RLN4-出库单PDO4.pdf", "supplier": "美辰", "board": "RLN4", "outbound": "PDO4"}]},
                    {"head": {"id": "o5", "board": "B5", "outbound": "OB5", "created": t_delay, "status": "1", "pdf_supplier": "美辰", "suppliers": ["美辰"]}, "part": "雾灯",
                     "pdf_sources": [{"id": "p5", "name": "美辰-雾灯-第5序-看板RLN5-出库单PDO5.pdf", "supplier": "美辰", "board": "RLN5", "outbound": "PDO5"}]},
                ],
                "deliveries": [],
            }
        h.poll()
        time.sleep(1.2)
        mid_delay = len(list(pack_dir_path.glob("*.pdf")))
        ok("pack.delay_waits", mid_delay == before_delay, (before_delay, mid_delay))
        h.set_clock(t_delay + 6)
        h.poll()
        ok("pack.delay_builds_after_due", bool(wait_until(lambda: len(list(pack_dir_path.glob("*.pdf"))) == before_delay + 1, 20)), (before_delay, len(list(pack_dir_path.glob("*.pdf")))))
        newest = max(pack_dir_path.glob("*.pdf"), key=lambda f: f.stat().st_mtime_ns)
        txt_delay = subprocess.check_output(["pdftotext", str(newest), "-"], text=True)
        ok("pack.delay_content", "ORDER-FOUR" in txt_delay and "ORDER-FIVE" in txt_delay and "GUIDE" not in txt_delay, txt_delay[:120])
        # 单页排序单自动两份：print_copies=1 时两张 1 页排序单各补到 2 份，共 4 页；索引记录规则与基础份数。
        delay_pages = None
        if shutil.which("pdfinfo"):
            info_delay = subprocess.check_output(["pdfinfo", str(newest)], text=True)
            delay_pages = next((int(line.split(":")[1]) for line in info_delay.splitlines() if line.startswith("Pages:")), None)
        ok("pack.single_page_auto_two_pages", "单页×2" in newest.name and (delay_pages is None or delay_pages == 4), (newest.name, delay_pages))
        pidx_delay = json.loads((paper_dir / ".zhimei-paper-index.json").read_text(encoding="utf-8"))
        dpe = pidx_delay.get("packs", {}).get(newest.name, {})
        ok("pack.single_page_auto_two_manifest", dpe.get("copies") == 1 and dpe.get("single_page_two") is True and dpe.get("pages") == 4, dpe)
        # 关闭开关后配置写回 False，再次打开恢复 True，确保面板/配置通道可持久化。
        cfg_off = push_cfg({"print_single_page_two": False})
        ok("panel.single_page_two_off", h.overview().get("print_single_page_two") is False, h.overview().get("print_single_page_two"))
        push_cfg({"print_single_page_two": True})
        ok("panel.single_page_two_on", h.overview().get("print_single_page_two") is True, h.overview().get("print_single_page_two"))
        # 面板操作均写入审计
        audit = h.api("/api/audit")[1]
        audit_text = json.dumps(audit, ensure_ascii=False)
        ok("panel.actions_audited", "panel:gles_console:preview" in audit_text and "panel:gles_console:poll_now" in audit_text, audit_text[:200])

        # 3.15d 超大打印包（170 单 × 5 份 = 850 页）与高并发指令
        h.write_state({})
        with SITE["lock"]:
            SITE["inbox"] = {"events": [], "pending": [], "handoff": None}
            SITE["etag"] = None
        cfg_big = push_cfg({"subscriptions": [{**subs[0], "format": "text", "enabled": True}],
                            "print_pack": True, "print_pack_delay": 600, "print_copies": 5,
                            "print_pack_push": True,
                            "push_format": "text", "report_format": "text", "phone_notifications": False})
        t_big = t_rep2 + 700
        h.set_clock(t_big)
        n_big = 170
        big_events = []
        big_orders = []
        big_pdfs = {}
        for i in range(n_big):
            key = f"id:big{i:03d}"
            pid = f"bp{i:03d}"
            big_pdfs[pid] = ok_pdf(f"BIG-{i:03d}", 1)
            big_events.append({"key": key, "created": t_big, "kind": "board", "ready": True,
                               "digest": f"bigdig{i:03d}", "rev": 2,
                               "sequences": [f"第 {i + 1} 序｜美辰 · 雾灯\n大包触发 {i:03d}"],
                               "supplier": "美辰", "suppliers": ["美辰"], "part": "雾灯"})
            big_orders.append({"head": {"id": f"bo{i:03d}", "board": f"B{i:03d}", "outbound": f"OB{i:03d}",
                                        "created": t_big, "status": "1", "pdf_supplier": "美辰", "suppliers": ["美辰"]},
                               "part": "雾灯",
                               "pdf_sources": [{"id": pid, "name": f"美辰-雾灯-第{i + 1}序-看板RLN{i:03d}-出库单PDO{i:03d}.pdf",
                                                "supplier": "美辰", "board": f"RLN{i:03d}", "outbound": f"PDO{i:03d}"}]})
        with SITE["lock"]:
            SITE["pdfs"].update(big_pdfs)
            SITE["workbench"] = {"orders": big_orders, "deliveries": []}
            SITE["inbox"] = {"events": big_events, "pending": [], "handoff": None}
        for _ in range(26):
            h.poll()
            time.sleep(0.05)
        h.set_clock(t_big + 700)
        h.poll()
        big_pack = wait_until(lambda: next((p for p in pack_dir_path.glob("*170份×5*.pdf") if "含速查" not in p.name), None), 60)
        big_ok = bool(big_pack and big_pack.exists() and big_pack.stat().st_size > 20000)
        big_pages = None
        if big_ok:
            info = subprocess.check_output(["pdfinfo", str(big_pack)], text=True)
            big_pages = next((int(line.split(":")[1]) for line in info.splitlines() if line.startswith("Pages:")), 0)
        ok("pack.large_850_pages_built", bool(big_ok) and (big_pages is None or big_pages >= 850), (big_pack.name if big_pack else None, big_pages, big_pack.stat().st_size if big_pack and big_pack.exists() else 0))
        if big_ok:
            big_txt = subprocess.check_output(["pdftotext", str(big_pack), "-"], text=True)
            ok("pack.large_content_first_last", "BIG-000" in big_txt and "BIG-169" in big_txt and "GUIDE" not in big_txt, len(big_txt))
        else:
            ok("pack.large_content_first_last", False, "no big pack")
        # 24 条指令同时到达，命令任务并发处理
        before_conc = len([m for m in h.outbox(wx_port, chat) if "排序台｜采集在线" in m.get("content", "")])
        t_conc = time.perf_counter()
        for i in range(24):
            h.send_wx(chat, "!排序状态", user="wxid_boss", message_id=f"conc-{i:02d}")
        conc_ok = wait_until(lambda: len([m for m in h.outbox(wx_port, chat) if "排序台｜采集在线" in m.get("content", "")]) >= before_conc + 24, 15)
        conc_ms = round((time.perf_counter() - t_conc) * 1000, 1)
        report["concurrency_24_status_ms"] = conc_ms
        ok("commands.high_concurrency_24", bool(conc_ok) and conc_ms < 15000, (conc_ok, conc_ms))

        # 3.16 清理与保留天数（只清 App 已核对打印 + 过期；保留未打印/预览 pin；0=不清理）
        with SITE["lock"]:
            SITE["inbox"] = {"events": [], "pending": [], "handoff": None}
        month_dir = paper_dir / "2026-12"
        old_ts = T_pdf - 20 * 86400
        # 造两份旧文件：已打印（应删）与未打印（应留）
        f_del = month_dir / "old-printed.pdf"; f_keep = month_dir / "old-unprinted.pdf"; f_pin = paper_dir / "打印包" / "old-pinned.pdf"
        for f in [f_del, f_keep, f_pin]:
            f.write_bytes(ok_pdf("OLD-" + f.stem, 1))
            os.utime(f, (old_ts, old_ts))
        st_now = int(time.time() * 1000)
        pin = {"mtime": int(old_ts * 1000), "size": f_pin.stat().st_size, "printed_at": old_ts * 1000 + 1000, "pinned_until": int((T_pdf + 10 * 86400) * 1000), "manual_unprinted": False, "source": "cv81", "sha256": ""}
        files_clean = dict(files_map)
        files_clean[f_del.name] = {"mtime": int(old_ts * 1000), "size": f_del.stat().st_size, "printed_at": (old_ts + 60) * 1000, "pinned_until": 0, "manual_unprinted": False, "source": "cv81", "sha256": ""}
        # manual_unprinted 的旧文件不应删
        f_manual = month_dir / "old-manual.pdf"; f_manual.write_bytes(ok_pdf("OLD-MANUAL", 1)); os.utime(f_manual, (old_ts, old_ts))
        files_clean[f_manual.name] = {"mtime": int(old_ts * 1000), "size": f_manual.stat().st_size, "printed_at": (old_ts + 60) * 1000, "pinned_until": 0, "manual_unprinted": True, "source": "manual", "sha256": ""}
        h.write_state(files_clean, {"old-pinned.pdf": pin})
        h.set_clock(T_pdf + 7 * 3600)
        h.poll()
        ok("cleanup.deletes_old_printed", wait_until(lambda: not f_del.exists(), 8))
        ok("cleanup.keeps_unprinted", f_keep.exists())
        ok("cleanup.keeps_manual_unprinted", f_manual.exists())
        ok("cleanup.keeps_pinned_pack", f_pin.exists())
        # keep_days=0：不自动清理
        ov = h.overview()
        cfg_keep = {k: ov[k] for k in ["enabled","site_url","reminders_enabled","shift_report_enabled","period_report_enabled","period_times","report_gap_minutes","pdf_attachments","pdf_keep_days","print_pack","print_pack_push","print_copies","print_single_page_two","print_pack_delay","phone_notifications","push_format","report_format","summary_image","summary_theme","summary_scale","command_scope","poll_seconds"]}
        cfg_keep.update({"subscriptions": ov["subscriptions"], "pdf_keep_days": 0})
        ret = h.panel("save", {"config": cfg_keep})[1]; h.config(ret["result"]["config"])
        f_del2 = month_dir / "old-keep0.pdf"; f_del2.write_bytes(ok_pdf("KEEP0", 1)); os.utime(f_del2, (old_ts, old_ts))
        fc = json.loads((paper_dir / ".zhimei-print-state.json").read_text())
        fc["files"][f_del2.name] = {"mtime": int(old_ts * 1000), "size": f_del2.stat().st_size, "printed_at": (old_ts + 60) * 1000, "pinned_until": 0, "manual_unprinted": False, "source": "cv81", "sha256": ""}
        (paper_dir / ".zhimei-print-state.json").write_text(json.dumps(fc, ensure_ascii=False), encoding="utf-8")
        h.set_clock(T_pdf + 14 * 3600)
        h.poll()
        ok("cleanup.keep_days_zero_keeps", f_del2.exists())

        report["finished_at"] = time.time()
        report["results"] = RESULTS
        (ROOT / "docs/gles-results.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
        print(f"ALL {len(RESULTS)} GLES CHECKS PASSED; wrote docs/gles-results.json")
    except Exception as error:
        report["finished_at"] = time.time(); report["results"] = RESULTS; report["failed"] = str(error)
        (ROOT / "docs/gles-results.json").write_text(json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8")
        raise
    finally:
        h.close()
        for name, obj, fh in PROCS:
            try:
                if hasattr(obj, "shutdown"): obj.shutdown()
                elif obj.poll() is None: obj.terminate(); obj.wait(timeout=3)
            except Exception:
                try: obj.kill()
                except Exception: pass
            if fh:
                try: fh.close()
                except Exception: pass


def image_is_jpeg(b64):
    import base64
    try:
        raw = base64.b64decode(b64[:32] + "==")
        return raw.startswith(b"\xff\xd8\xff")
    except Exception:
        return False


if __name__ == "__main__":
    main()
