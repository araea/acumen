#!/usr/bin/env python3
"""知微功能覆盖端到端验收（9 插件 / 回执 / 面板 / matcher / GLES / 服务依赖 / 违禁词 / 防撤回 / 双账号）。"""
import json, os, shutil, signal, socket, sqlite3, struct, subprocess, sys, threading, time, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac2-features"
PROCS = []
RESULTS = []

PLUGINS = [
    ("echo", "crates/plugins/echo/manifest.json", "acumen-echo"),
    ("repeater", "crates/plugins/repeater/manifest.json", "acumen-repeater"),
    ("ai-news", "crates/plugins/ai-news/manifest.json", "acumen-ai-news"),
    ("help", "crates/plugins/help/manifest.json", "acumen-help"),
    ("gles", "crates/plugins/gles/manifest.json", "acumen-gles"),
    ("welcome", "crates/plugins/welcome/manifest.json", "acumen-welcome"),
    ("keyword-guard", "crates/plugins/keyword-guard/manifest.json", "acumen-keyword-guard"),
    ("anti-recall", "crates/plugins/anti-recall/manifest.json", "acumen-anti-recall"),
    ("stats", "crates/plugins/stats/manifest.json", "acumen-stats"),
]
EXPECTED_IDS = {"echo", "repeater", "ai_news", "help", "gles", "welcome", "keyword_guard", "anti_recall", "stats"}

SITE = {"digest": "d1", "sequence": "新单：配送单 #1001", "requests": [], "lock": threading.Lock(), "token": "feature-site-token"}

def ok(name, cond, detail=""):
    RESULTS.append((name, bool(cond), detail))
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))

def run(args, env=None, timeout=60, expect=0):
    merged = os.environ.copy()
    if env:
        merged.update(env)
    p = subprocess.run(args, cwd=ROOT, env=merged, capture_output=True, text=True, timeout=timeout)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed ({p.returncode}): {' '.join(map(str,args))}\nSTDOUT {p.stdout[-800:]}\nSTDERR {p.stderr[-1200:]}")
    return p

def ac2(*args, env=None, expect=0, root=None, timeout=60):
    cmd = [str(BIN / "acumen"), *map(str, args)]
    if root is not None:
        cmd += ["--root", str(root)]
    return run(cmd, env=env, expect=expect, timeout=timeout)

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def start(args, env=None, log=None):
    merged = os.environ.copy()
    if env:
        merged.update(env)
    out = open(log, "wb") if log else subprocess.DEVNULL
    p = subprocess.Popen(args, cwd=ROOT, env=merged, stdout=out, stderr=subprocess.STDOUT)
    PROCS.append((p, out))
    return p

def stop(p, sig=signal.SIGTERM):
    if p.poll() is None:
        try:
            p.send_signal(sig)
        except Exception:
            pass
        try:
            p.wait(timeout=5)
        except Exception:
            p.kill(); p.wait()

def cleanup_procs():
    for p, out in PROCS:
        if p.poll() is None:
            try:
                p.terminate(); p.wait(timeout=3)
            except Exception:
                try: p.kill()
                except Exception: pass
        if out and out is not subprocess.DEVNULL:
            try: out.close()
            except Exception: pass

def wait_until(fn, timeout=10.0, interval=0.1):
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

def http_json(url, body=None, method=None, token=None, headers=None, timeout=10):
    hdrs = dict(headers or {})
    if token is not None:
        url += ("&" if "?" in url else "?") + "t=" + token
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        hdrs["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method or ("POST" if data is not None else "GET"))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            text = r.read().decode()
            try: return r.status, json.loads(text)
            except Exception: return r.status, text
    except urllib.error.HTTPError as e:
        text = e.read().decode(errors="replace")
        try: return e.code, json.loads(text)
        except Exception: return e.code, text

def send_event(port, group, text="", user="u1", etype=None, message_id=None, content=None, channel=None):
    body = {"group_id": group, "channel_id": channel or group, "user_id": user, "text": text}
    if etype:
        body["type"] = etype
    if message_id:
        body["message_id"] = message_id
    if content is not None:
        body["content"] = content
    code, data = http_json(f"http://127.0.0.1:{port}/mock/event", body)
    if code != 200:
        raise AssertionError(f"mock event failed: {code} {data}")
    return data

def outbox_items(port, channel):
    code, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id={channel}")
    if code != 200:
        raise AssertionError(f"outbox failed: {code} {data}")
    return data["outbox"]

def outbox_texts(port, channel):
    return [m.get("content", "") for m in outbox_items(port, channel)]

def combined_texts(ports, channel):
    out = []
    for port in ports:
        out.extend(outbox_texts(port, channel))
    return out

def wait_text(port, channel, needle, timeout=10.0):
    return wait_until(lambda: any(needle in t for t in outbox_texts(port, channel)), timeout)

def mock_state(port):
    return http_json(f"http://127.0.0.1:{port}/mock/state")[1]

def mock_fault(port, mode, count):
    code, data = http_json(f"http://127.0.0.1:{port}/mock/fault", {"mode": mode, "count": count})
    if code != 200:
        raise AssertionError(f"mock fault failed: {code} {data}")
    return data

class SiteHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def _send(self, status, payload=None, extra=None, content_type=None):
        if payload is None:
            body = b""
        elif isinstance(payload, (bytes, bytearray)):
            body = bytes(payload)
        else:
            body = json.dumps(payload, ensure_ascii=False).encode()
        self.send_response(status)
        if extra:
            for k, v in extra.items():
                self.send_header(k, v)
        if payload is not None:
            self.send_header("Content-Type", content_type or ("application/pdf" if isinstance(payload, (bytes, bytearray)) else "application/json; charset=utf-8"))
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body:
            self.wfile.write(body)

    def do_POST(self):
        parts = urlsplit(self.path)
        path = parts.path
        length = int(self.headers.get("Content-Length") or 0)
        if length:
            self.rfile.read(length)
        with SITE["lock"]:
            SITE["requests"].append((path, self.headers.get("Authorization"), self.headers.get("If-None-Match")))
        if path.startswith("/api/pdf/"):
            pid = path[len("/api/pdf/"):]
            data = SITE.get("pdfs", {}).get(pid)
            if data is None:
                self._send(404, {"error": "pdf not found"})
            else:
                self._send(200, data, content_type="application/pdf")
            return
        self._send(404, {"error": "not found"})

    def do_GET(self):
        parts = urlsplit(self.path)
        path = parts.path
        with SITE["lock"]:
            SITE["requests"].append((path, self.headers.get("Authorization"), self.headers.get("If-None-Match")))
        if path.startswith("/api/") and not path.startswith("/api/v1/"):
            if self.headers.get("Authorization") != "Bearer " + SITE["token"]:
                self._send(401, {"error": "机器人访问令牌无效"})
                return
        if path == "/api/v1/items":
            self._send(200, {"items": [{
                "id": "t1", "title": "测试头条",
                "links": {"aihot": "https://example.test/items/t1", "original": "https://example.test/orig/t1"},
                "source": {"name": "测试源"}, "category": "ai-models",
                "publishedAt": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "selected": True, "score": 88,
            }]})
            return
        if path in ("/api/inbox", "/api/summary", "/api/status", "/api/report"):
            if path == "/api/inbox":
                etag = '"' + SITE["digest"] + '"'
                if self.headers.get("If-None-Match") == etag:
                    self._send(304, None, {"ETag": etag})
                    return
                self._send(200, {"events": [{
                    "key": "order-1", "digest": SITE["digest"], "sequences": [SITE["sequence"]],
                    "ready": True, "suppliers": ["sup1"], "parts": ["part1"], "kind": "board", "created": int(time.time()),
                }]}, {"ETag": etag})
                return
            if path == "/api/summary":
                self._send(200, {"text": "本班统计：今日新单 2 份"})
                return
            if path == "/api/status":
                now = int(time.time())
                self._send(200, {"alive": True, "through": now - 30, "lag": 30, "source": "gateway", "status": "正常",
                                 "origin": {"origins": [{"name": "relay", "down": False, "last_ok": now - 5}]}})
                return
            if path == "/api/report":
                self._send(200, {"report": {"orders": [{"id": "o1"}], "deliveries": []}})
                return
        self._send(404, {"error": "not found"})

def site_get(path, headers=None):
    req = urllib.request.Request("http://127.0.0.1:%d%s" % (SITE["port"], path), headers=headers or {}, method="GET")
    try:
        with urllib.request.urlopen(req, timeout=5) as r:
            return r.status, r.headers, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.headers, e.read().decode()

def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    site_server = None
    try:
        # 本地 Python mock 站点（GLES + AIHOT）
        site_port = free_port()
        SITE["port"] = site_port
        site_server = ThreadingHTTPServer(("127.0.0.1", site_port), SiteHandler)
        threading.Thread(target=site_server.serve_forever, daemon=True).start()
        site_base = f"http://127.0.0.1:{site_port}"

        # 1) 打包安装全部 9 个插件
        pkg_dir = WORK / "packages"
        pkg_dir.mkdir()
        mock1_port = free_port(); mock2_port = free_port(); console_port = free_port()
        root = WORK / "root"
        pkg_files = {}
        for folder, manifest_rel, binary in PLUGINS:
            out = pkg_dir / f"{folder}.apkg"
            extra = ["--file", "crates/plugins/gles/res/gles.html:res/gles.html"] if folder == "gles" else []
            ac2("pack", "--manifest", ROOT / manifest_rel, "--binary", BIN / binary, "--out", out, *extra)
            pkg_files[folder] = out
        for folder, manifest_rel, _ in PLUGINS:
            res = json.loads(ac2("install", pkg_files[folder], root=root).stdout)
            want = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8")).get("version", "3.0.0")
            ok(f"install.{folder}", res.get("changed") and res.get("version") == want, res)

        cfg = 'command_prefix = ["!"]\n\n[[bots]]\nid = "mock1"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:%d"\ntoken = "devtoken"\n\n[[bots]]\nid = "mock2"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:%d"\ntoken = "devtoken"\n\n[console]\nenabled = true\nport = %d\ndev_assets = "%s"\n' % (
            mock1_port, mock2_port, console_port, str(ROOT / "res/console"))
        (root / "config.toml").write_text(cfg)

        def start_mock(port, self_id, logname, platform="red", adapter="satori-qq"):
            return start([str(BIN / "acumen-mock-satori"), "--listen", "127.0.0.1:%d" % port,
                          "--token", "devtoken", "--self-id", self_id, "--platform", platform, "--adapter", adapter], log=WORK / logname)

        mock1 = start_mock(mock1_port, "bot-1", "mock1.log")
        mock2 = start_mock(mock2_port, "bot-2", "mock2.log", "wechat", "satori-wx")
        host = start([str(BIN / "acumen"), "serve", "--root", str(root)], env={
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000", "ACUMEN_MAX_WORKERS": "32",
            "ACUMEN_DOWNLOAD_DIR": str(WORK / "download"),
        }, log=WORK / "host.log")
        ok("runtime.console_up", wait_until(lambda: (root / "state/console-url.txt").exists() and len((root / "state/console-token").read_text().strip()) > 8, 15))
        ok("runtime.mock1_connected", wait_until(lambda: mock_state(mock1_port).get("identified") == 1, 15))
        ok("runtime.mock2_connected", wait_until(lambda: mock_state(mock2_port).get("identified") == 1, 15))
        token = (root / "state/console-token").read_text().strip()
        api = f"http://127.0.0.1:{console_port}"

        def cget(path):
            code, data = http_json(api + path + ("&" if "?" in path else "?") + "t=" + token)
            if code != 200:
                raise AssertionError(f"GET {path} -> {code} {data}")
            return data

        def cpost(path, body=None):
            return http_json(api + path, body if body is not None else {}, token=token)

        def cfg_plugin(feature, config, expect=200):
            code, data = cpost(f"/api/plugins/{feature}/config", {"config": config})
            if code != expect:
                raise AssertionError(f"config {feature} -> {code} {data}")
            if expect == 200 and not (isinstance(data, dict) and data.get("ok")):
                raise AssertionError(f"config {feature} not ok: {data}")
            return data

        state = cget("/api/state")
        installed_ids = {p["id"] for p in state["plugins"]}
        ok("plugins.all_nine_installed", EXPECTED_IDS <= installed_ids, sorted(installed_ids))

        # 1) !帮助：默认发石墨 M3E 卡片图；详情/搜索同样出图；关闭图片或出图失败回退文字
        def help_img_count():
            return sum(1 for m in outbox_items(mock1_port, "g-help") if "<img" in m.get("content", "") and "知微帮助.png" in m.get("content", ""))
        send_event(mock1_port, "g-help", "!帮助", user="u1", message_id="help-1")
        ok("help.overview", bool(wait_until(lambda: help_img_count() >= 1, 20)), outbox_texts(mock1_port, "g-help"))
        help_dir = root / "data/plugins/help/out"
        help_files = sorted(help_dir.glob("help-*.png")) if help_dir.exists() else []
        ok("help.overview_image_file", bool(help_files) and help_files[-1].stat().st_size > 8000, [f.stat().st_size for f in help_files[-3:]])
        if help_files:
            raw = help_files[-1].read_bytes()
            # Lumen Ink 统一 480 CSS 版心 × image_scale 3 = 1440 像素宽
            ok("help.overview_png_wide", raw[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", raw[16:24])[0] == 1440 and struct.unpack(">II", raw[16:24])[1] >= 900, struct.unpack(">II", raw[16:24]) if raw[:8] == b"\x89PNG\r\n\x1a\n" else raw[:8])
        send_event(mock1_port, "g-help", "!帮助 webshot", user="u1", message_id="help-2")
        ok("help.detail_image", bool(wait_until(lambda: help_img_count() >= 2, 20)), outbox_texts(mock1_port, "g-help"))
        send_event(mock1_port, "g-help", "!帮助 截图", user="u1", message_id="help-3")
        ok("help.search_image", bool(wait_until(lambda: help_img_count() >= 3, 20)), outbox_texts(mock1_port, "g-help"))
        cfg_plugin("help", {"enabled": True, "private_only": False, "image_enabled": False, "image_scale": 3.0})
        send_event(mock1_port, "g-help", "!帮助 指令", user="u1", message_id="help-cmd-text")
        ok("help.commands_text_fallback", wait_text(mock1_port, "g-help", "指令索引", 8), outbox_texts(mock1_port, "g-help"))
        cfg_plugin("help", {"enabled": True, "private_only": False, "image_enabled": True, "image_scale": 3.0})

        # 预配置：welcome / stats / ai_news / gles
        cfg_plugin("welcome", {
            "welcome_text": "欢迎 {name} 加入本群！", "farewell_text": "{name} 已退出本群。",
            "verify_enabled": True, "verify_question": "请回答验证问题", "verify_answer": "42",
            "verify_timeout_seconds": 60,
        })
        cfg_plugin("stats", {"enabled": True, "platform": "red", "targets": ["group:g-news"], "daily_report": True, "report_hour": 9, "top_n": 10, "chat_charts": False})
        cfg_plugin("ai_news", {
            "enabled": True, "interval_seconds": 3600, "targets": ["group:g-news"], "feeds": [],
            "max_items": 5, "title": "AI 资讯", "include_summary": True, "aihot_enabled": True,
            "aihot_base": site_base, "mode": "selected", "window": "24h", "category": "", "limit": 10,
            "dedupe_days": 14, "fold_same_event": True, "realtime_enabled": True, "poll_seconds": 600,
            "quiet_start": "", "quiet_end": "", "resets_enabled": True, "schedule_enabled": True,
        })
        cfg_plugin("gles", {
            "enabled": True, "site_url": site_base, "access_token": SITE["token"],
            "subscriptions": [{"name": "功能测试", "enabled": True, "recipients": [{"target": "wechat:group:g1@chatroom", "name": "测试群", "enabled": True}]}],
            "reminders_enabled": True, "shift_report_enabled": True,
            "period_report_enabled": False, "poll_seconds": 600, "command_scope": "any", "summary_image": False,
            "push_format": "text", "report_format": "text",
        })

        # 2) 回执对账
        db_path = root / "data/acumen.db"
        def db_rows(sql, args=()):
            con = sqlite3.connect(str(db_path), timeout=5)
            try:
                return con.execute(sql, args).fetchall()
            finally:
                con.close()

        mock_fault(mock1_port, "error_after_record", 1)
        send_event(mock1_port, "g-rcpt", "!echo reconcile-me", user="u1")
        def reconciled():
            rows = db_rows("SELECT receipt_id, status, detail FROM receipts WHERE channel_id=? AND text=?", ("g-rcpt", "reconcile-me"))
            return rows[0] if rows and rows[0][1] == "sent" and rows[0][2] == "reconciled" else None
        row = wait_until(reconciled, 12)
        ok("receipts.after_record_reconciled", bool(row), db_rows("SELECT receipt_id,status,detail FROM receipts WHERE text='reconcile-me'"))
        ok("receipts.after_record_single_outbox", len(outbox_texts(mock1_port, "g-rcpt")) == 1 and outbox_texts(mock1_port, "g-rcpt") == ["reconcile-me"], outbox_texts(mock1_port, "g-rcpt"))
        audit = db_rows("SELECT COUNT(*) FROM audit WHERE action='receipt.reconciled' AND detail LIKE ?", (f"%{row[0]}%",))[0][0]
        ok("receipts.audit_reconciled", audit >= 1, audit)

        mock_fault(mock1_port, "error_before_record", 1)
        send_event(mock1_port, "g-rcpt", "!echo no-dup", user="u1")
        def retry_confirmed():
            rows = db_rows("SELECT receipt_id, status FROM receipts WHERE channel_id=? AND text=?", ("g-rcpt", "no-dup"))
            return rows[0] if rows and rows[0][1] == "sent" else None
        confirmed = wait_until(retry_confirmed, 10)
        ok("receipts.before_record_safe_retry_confirmed", bool(confirmed), db_rows("SELECT receipt_id,status,detail FROM receipts WHERE text='no-dup'"))
        before_out = outbox_texts(mock1_port, "g-rcpt")
        code, rec = cpost(f"/api/receipts/{confirmed[0]}/reconcile", {})
        ok("receipts.manual_reconcile_ok", code == 200 and rec.get("receipt", {}).get("status") == "sent", (code, rec))
        time.sleep(0.5)
        after_out = outbox_texts(mock1_port, "g-rcpt")
        ok("receipts.manual_reconcile_no_duplicate", before_out == after_out and after_out.count("no-dup") == 1, after_out)

        # 3) 面板与任务
        panel = cget("/api/plugins/welcome/panel/welcome_console")
        ok("panel.welcome_data", panel.get("ok") and isinstance(panel.get("data"), dict) and panel["data"].get("panel") == "welcome_console", panel.get("data"))
        code, prev = cpost("/api/plugins/welcome/panel/welcome_console/action/preview", {"params": {}})
        ok("panel.welcome_preview", code == 200 and prev.get("ok") and prev.get("result", {}).get("ok") and "欢迎" in prev["result"].get("text", ""), (code, prev))
        code, data = cpost("/api/plugins/ai_news/panel/news_console/action/reset_seen", {"params": {}})
        ok("panel.ai_news_reset_confirm_required", code == 409, (code, data))
        code, data = cpost("/api/plugins/ai_news/panel/news_console/action/reset_seen", {"confirm": "确认清空去重记忆", "params": {}})
        ok("panel.ai_news_reset_with_confirm", code == 200 and data.get("ok") and data.get("result", {}).get("ok"), (code, data))
        tasks = wait_until(lambda: cget("/api/tasks").get("tasks") if cget("/api/tasks").get("tasks") else None, 8)
        ok("tasks.non_empty", bool(tasks), cget("/api/tasks"))
        stats_task = next(t for t in tasks if t["feature"] == "stats")
        tid = stats_task["id"]
        code, data = cpost(f"/api/tasks/{tid}/run", {})
        ok("tasks.run_ok", code == 200 and data.get("ok"), (code, data))
        ok("tasks.run_advanced", wait_until(lambda: next(t for t in cget("/api/tasks")["tasks"] if t["id"] == tid)["last_run"] > 0, 8))
        code, data = cpost(f"/api/tasks/{tid}/cancel", {})
        ok("tasks.cancel_ok", code == 200 and data.get("active") is False, (code, data))
        ok("tasks.cancel_persisted", next(t for t in cget("/api/tasks")["tasks"] if t["id"] == tid)["active"] is False)

        # 4) welcome matcher 入群验证
        send_event(mock1_port, "g-join", "", user="u-new", etype="guild-member-added")
        ok("welcome.join_question", wait_until(lambda: any("欢迎 u-new" in t for t in outbox_texts(mock1_port, "g-join")) and any("请回答验证问题" in t for t in outbox_texts(mock1_port, "g-join")), 8), outbox_texts(mock1_port, "g-join"))
        send_event(mock1_port, "g-join", "42", user="u-new")
        ok("welcome.verify_pass", wait_text(mock1_port, "g-join", "验证通过", 8), outbox_texts(mock1_port, "g-join"))
        send_event(mock1_port, "g-join", "", user="u-bad", etype="guild-member-added")
        wait_until(lambda: sum(1 for t in outbox_texts(mock1_port, "g-join") if "请回答验证问题" in t) >= 2, 8)
        send_event(mock1_port, "g-join", "41", user="u-bad")
        ok("welcome.verify_fail", wait_text(mock1_port, "g-join", "验证答案不正确", 8), outbox_texts(mock1_port, "g-join"))

        # 5) GLES 站点与轮询
        code, _h, _ = site_get("/api/inbox")
        ok("gles.site_requires_token", code == 401, code)
        code, hdrs, body = site_get("/api/inbox", {"Authorization": "Bearer " + SITE["token"]})
        etag = hdrs.get("ETag")
        ok("gles.site_etag_200", code == 200 and bool(etag) and "order-1" in body, (code, etag))
        code, _, _ = site_get("/api/inbox", {"Authorization": "Bearer " + SITE["token"], "If-None-Match": etag})
        ok("gles.site_etag_304", code == 304, code)
        with SITE["lock"]:
            SITE["requests"].clear()
        code, data = cpost("/api/plugins/gles/panel/gles_console/action/poll_now", {"params": {}})
        ok("gles.poll_action", code == 200 and data.get("result", {}).get("ok"), (code, data))
        ports = (mock1_port, mock2_port)
        ok("gles.order_pushed_once", wait_until(lambda: combined_texts(ports, "g1@chatroom").count(SITE["sequence"]) == 1, 8), combined_texts(ports, "g1@chatroom"))
        code, data = cpost("/api/plugins/gles/panel/gles_console/action/poll_now", {"params": {}})
        time.sleep(0.6)
        ok("gles.same_digest_force_poll_no_resend", code == 200 and combined_texts(ports, "g1@chatroom").count(SITE["sequence"]) == 1, (combined_texts(ports, "g1@chatroom"), data))
        with SITE["lock"]:
            SITE["digest"] = "d2"
        code, data = cpost("/api/plugins/gles/panel/gles_console/action/poll_now", {"params": {}})
        ok("gles.changed_digest_resent", wait_until(lambda: combined_texts(ports, "g1@chatroom").count(SITE["sequence"]) == 2, 8), combined_texts(ports, "g1@chatroom"))
        send_event(mock2_port, "g1@chatroom", "!排序统计", user="u1")
        ok("gles.summary_command", wait_text(mock2_port, "g1@chatroom", "本班统计", 8), outbox_texts(mock2_port, "g1@chatroom"))
        send_event(mock2_port, "g1@chatroom", "!排序状态", user="u1")
        ok("gles.status_command", wait_text(mock2_port, "g1@chatroom", "排序台", 8), outbox_texts(mock2_port, "g1@chatroom"))
        with SITE["lock"]:
            gles_reqs = [r for r in SITE["requests"] if r[0] in ("/api/inbox", "/api/summary", "/api/status", "/api/report") or r[0].startswith(("/api/pdf/", "/api/sort-guide/"))]
        ok("gles.requests_always_authorized", bool(gles_reqs) and all(r[1] == "Bearer " + SITE["token"] for r in gles_reqs), [r for r in gles_reqs if r[1] != "Bearer " + SITE["token"]][:2])

        # 6) ai_news 服务可选依赖与 stats !统计
        code, data = cpost("/api/plugins/ai_news/panel/news_console/action/poll_now", {"confirm": '确认立即拉取并推送实时资讯到已启用的推送目标？', "params": {}})
        ok("news.panel_poll", code == 200 and data.get("result", {}).get("ok"), (code, data))
        send_event(mock1_port, "g-news", "!统计 1", user="u1")
        def stats_with_headline():
            return any("测试头条" in t and "近1天统计" in t for t in outbox_texts(mock1_port, "g-news"))
        ok("news.stats_includes_headline", wait_until(stats_with_headline, 10), outbox_texts(mock1_port, "g-news"))
        code, data = cpost("/api/plugins/ai_news/enable", {"enabled": False})
        ok("news.disable_ok", code == 200 and data.get("ok"), (code, data))
        send_event(mock1_port, "g-news", "!统计 1", user="u1")
        ok("news.stats_degraded_when_disabled", wait_until(lambda: any("要闻暂不可用" in t for t in outbox_texts(mock1_port, "g-news")), 10), outbox_texts(mock1_port, "g-news"))
        degraded_before = sum(1 for t in outbox_texts(mock1_port, "g-news") if "要闻暂不可用" in t)
        code, data = cpost("/api/plugins/ai_news/remove", {})
        ok("news.uninstall_ok", code == 200 and data.get("ok"), (code, data))
        send_event(mock1_port, "g-news", "!统计 1", user="u1")
        ok("news.stats_ok_after_uninstall", wait_until(lambda: sum(1 for t in outbox_texts(mock1_port, "g-news") if "要闻暂不可用" in t) > degraded_before, 10), outbox_texts(mock1_port, "g-news"))
        ok("news.uninstalled_from_state", all(p["id"] != "ai_news" for p in cget("/api/state")["plugins"]))

        # 7) keyword_guard 提醒与撤回
        cfg_plugin("keyword_guard", {
            "enabled": True,
            "rules": [
                {"match": "禁词提醒测试", "action": "remind", "minutes": 1, "message": "检测到违禁词 {keyword}"},
                {"match": "禁词撤回测试", "action": "recall", "minutes": 1, "message": ""},
            ],
            "exempt_users": [], "admins": [],
        })
        send_event(mock1_port, "g-kw", "这里有 禁词提醒测试 哦", user="u1")
        ok("keyword.remind", wait_text(mock1_port, "g-kw", "检测到违禁词 禁词提醒测试", 8), outbox_texts(mock1_port, "g-kw"))
        before_deleted = mock_state(mock1_port)["deleted_count"]
        send_event(mock1_port, "g-kw", "这里有 禁词撤回测试 哦", user="u1", message_id="kw-msg-1")
        ok("keyword.recall_increments_deleted", wait_until(lambda: mock_state(mock1_port)["deleted_count"] >= before_deleted + 1, 8),
           (before_deleted, mock_state(mock1_port)["deleted_count"]))

        # 8) anti_recall 转发原文到 group:g2
        cfg_plugin("anti_recall", {"enabled": True, "targets": ["group:g2"], "exclude_users": [], "include_media": True})
        send_event(mock1_port, "g-src", "!echo anti-recall-origin", user="u1")
        def origin_item():
            for m in outbox_items(mock1_port, "g-src"):
                if m.get("content") == "anti-recall-origin":
                    return m
            return None
        origin = wait_until(origin_item, 8)
        ok("anti_recall.echo_origin_available", bool(origin and origin.get("id")), origin)
        send_event(mock1_port, "g-src", "anti-recall-origin", user="u-orig", etype="message-deleted",
                   message_id=origin["id"], content="anti-recall-origin")
        ok("anti_recall.g2_receives_original", wait_until(lambda: any("防撤回记录" in t and "anti-recall-origin" in t and "u-orig" in t for t in outbox_texts(mock1_port, "g2")), 10),
           outbox_texts(mock1_port, "g2"))

        # 9) 双 mock-satori 同群并发 !echo acct
        start_ts = int(time.time())
        errs = []
        def fire(port):
            try:
                send_event(port, "g-dual", "!echo acct", user="u1")
            except Exception as e:
                errs.append(e)
        threads = [threading.Thread(target=fire, args=(mock1_port,)), threading.Thread(target=fire, args=(mock2_port,))]
        for t in threads: t.start()
        for t in threads: t.join()
        ok("dual.event_dispatch", not errs, errs)
        ok("dual.mock1_outbox", wait_text(mock1_port, "g-dual", "acct", 8), outbox_texts(mock1_port, "g-dual"))
        ok("dual.mock2_outbox", wait_text(mock2_port, "g-dual", "acct", 8), outbox_texts(mock2_port, "g-dual"))
        def dual_receipts():
            rows = db_rows("SELECT DISTINCT login_id FROM receipts WHERE channel_id=? AND text=?", ("g-dual", "acct"))
            ids = {r[0] for r in rows}
            return ids if ids == {"red:bot-1", "wechat:bot-2"} else None
        ok("dual.receipts_login_distinct", bool(wait_until(dual_receipts, 8)), db_rows("SELECT login_id, status FROM receipts WHERE text='acct'"))

    finally:
        cleanup_procs()
        if site_server is not None:
            try: site_server.shutdown(); site_server.server_close()
            except Exception: pass

    passed = sum(1 for _, good, _ in RESULTS if good)
    print(f"\nSUMMARY {passed}/{len(RESULTS)} passed")
    return 0 if passed == len(RESULTS) else 1

if __name__ == "__main__":
    sys.exit(main())
