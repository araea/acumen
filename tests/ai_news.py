#!/usr/bin/env python3
"""AI 资讯验收：卡片底部引用行完整显示、自然分页、显式平台目标路由与禁止跨平台猜测、
失败重用回执重试与不明确回执对账、未知/离线目标脱敏告警并跳过、文档卡出图。

运行：python3 tests/ai_news.py
结果：$PREFIX/tmp/ai-news-results.json
"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, threading, time, urllib.error, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from datetime import datetime, timedelta, timezone

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-ai-news"
RESULTS = []
PROCS = []
ACTION_CONFIRMS = {}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:600]) if detail and not cond else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:900])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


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


def http_json(url, body=None, method=None, timeout=15):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode()
        headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
            try: return r.status, json.loads(raw.decode())
            except Exception: return r.status, raw
    except urllib.error.HTTPError as e:
        raw = e.read()
        try: return e.code, json.loads(raw.decode())
        except Exception: return e.code, raw.decode(errors="replace")


def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


SITE = {"items": [], "seq": 0}


class SiteHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        if path == "/api/v1/items":
            SITE["seq"] += 1
            body = json.dumps({"items": SITE["items"]}, ensure_ascii=False).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("ETag", '"ai-news-%d"' % SITE["seq"])
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        if path == "/api/v1/dailies/latest":
            item = make_item(1, "daily", False)
            report = {"report": {"date": datetime.now(timezone(timedelta(hours=8))).strftime("%Y-%m-%d"), "headline": "模型与产品一起加速", "overview": "今天的关键进展集中在推理效率与开发工具。", "sections": [{"label": "模型", "items": [item]}], "flashes": [make_item(2, "flash", False)]}}
            body = json.dumps(report, ensure_ascii=False).encode()
            self.send_response(200); self.send_header("Content-Type", "application/json; charset=utf-8"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
            return
        if path == "/api/v1/hot-topics":
            body = json.dumps({"data": []}).encode()
            self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
            return
        self.send_response(404); self.end_headers()


def make_item(n, prefix="card", long=True):
    base = f"第{n}条" if not prefix.startswith("fault") and not prefix.startswith("rec") and not prefix.startswith("off") else f"{prefix}-{n}"
    title = (f"{base}：这是一条用于验证长标题换行与底部引用行完整显示的 AI 资讯标题，含 English words 与数字 {n} {prefix} 内容测试" if long else f"{base} 短标题")
    summary = (f"{base}摘要：" + ("这是较长的摘要文本，用于检查三行截断省略与卡片高度自适应，确保页面底部引用提示完整可见。" * 3)) if long else f"{base} 摘要"
    return {
        "id": f"{prefix}-{n}", "title": title, "summary": summary,
        "links": {"aihot": f"https://aihot.example/items/{prefix}-{n}", "original": f"https://orig.example/{prefix}-{n}"},
        "source": {"name": "测试源"}, "category": "ai-models",
        "publishedAt": (datetime.now(timezone.utc) - timedelta(minutes=15)).strftime("%Y-%m-%dT%H:%M:%SZ"), "selected": True, "score": 88,
    }


class Harness:
    def __init__(self, root, qq_port, wx_port, console_port):
        self.root = root; self.qq = qq_port; self.wx = wx_port; self.console = console_port
        self.token = ""
        self.log_path = WORK / "logs" / "host.log"

    def start(self):
        self.log_file = open(self.log_path, "wb")
        env = os.environ.copy()
        env.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "180000", "ACUMEN_MAX_WORKERS": "32",
            "ACUMEN_DOWNLOAD_DIR": str(WORK / "download"), "ACUMEN_SCREENSHOT_PIXELS": "40000000",
        })
        self.host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=env, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.host, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: (lambda s: s.get("satori", {}).get("connections") and all(c.get("events_live") for c in s["satori"]["connections"]))(self.state()), 20), f"satori not live: {self.state().get('satori')}"

    def api(self, path, body=None, timeout=90):
        sep = "&" if "?" in path else "?"
        return http_json(f"http://127.0.0.1:{self.console}{path}{sep}t={self.token}", body, timeout=timeout)

    def state(self):
        return self.api("/api/state")[1]

    def configure(self, cfg):
        code, data = self.api("/api/plugins/ai_news/config", {"config": cfg})
        assert code == 200 and isinstance(data, dict) and data.get("ok"), f"config failed {code} {data}"
        return data

    def action(self, action, params=None, confirm=None, include_confirm=True):
        body = {"params": params or {}}
        c = ACTION_CONFIRMS.get(action, "") if confirm is None else confirm
        if include_confirm and c:
            body["confirm"] = c
        return self.api(f"/api/plugins/ai_news/panel/news_console/action/{action}", body)

    def mock_event(self, port, group, text, user="u1", content=None):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        if content is not None:
            body["content"] = content
        return http_json(f"http://127.0.0.1:{port}/mock/event", body)[1]

    def outbox(self, port, channel):
        _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id={urllib.parse.quote(channel)}")
        return data.get("outbox", [])

    def all_outbox(self, port):
        _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id=")
        return data.get("outbox", [])

    def fault(self, port, mode, count):
        return http_json(f"http://127.0.0.1:{port}/mock/fault", {"mode": mode, "count": count})[1]

    def rows(self, sql, args=()):
        con = sqlite3.connect(str(self.root / "data/acumen.db"), timeout=5)
        try:
            rows = con.execute(sql, args).fetchall()
            con.commit()
            return rows
        finally:
            con.close()

    def close(self):
        if getattr(self, "host", None) and self.host.poll() is None:
            self.host.send_signal(signal.SIGTERM)
            try: self.host.wait(timeout=6)
            except Exception:
                self.host.kill(); self.host.wait()
        try: self.log_file.close()
        except Exception: pass


def start_mock(port, platform, adapter, self_id, log_name):
    log = open(WORK / "logs" / log_name, "wb")
    proc = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{port}", "--token", "devtoken",
                             "--self-id", self_id, "--platform", platform, "--adapter", adapter], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    PROCS.append(("mock-" + self_id, proc, log))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{port}/health")[0] == 200, 10), "mock not ready"
    return proc


def base_config(site, **over):
    cfg = {
        "enabled": True, "interval_seconds": 3600, "targets": [], "groups": [], "private_users": [],
        "feeds": [], "max_items": 5, "title": "AI 资讯", "include_summary": True,
        "aihot_enabled": True, "aihot_base": site, "mode": "selected", "window": "24h", "category": "",
        "limit": 30, "dedupe_days": 14, "fold_same_event": False, "realtime_enabled": True,
        "poll_seconds": 30, "quiet_start": "", "quiet_end": "", "resets_enabled": False,
        "schedule_enabled": True, "hot_topics_enabled": False, "daily_enabled": False,
        "weekly_enabled": False, "monthly_enabled": False, "brief_enabled": False,
        "card_enabled": True, "card_max_items": 6, "card_theme": "light", "card_scale": 1.0,
    }
    cfg.update(over)
    return cfg


def assert_footer_visible(path, expect_min_height):
    from PIL import Image
    img = Image.open(path).convert("RGB")
    w, h = img.size
    px = img.load()
    assert w == 608, f"unexpected width {w}"
    assert h >= expect_min_height, f"height {h} < {expect_min_height} (footer likely clipped)"
    dark_in_footer = 0
    last_dark = -1
    for y in range(max(0, h - 70), h):
        cnt = 0
        for x in range(w):
            r, g, b = px[x, y]
            if r < 170 and g < 170 and b < 170:
                cnt += 1
        if cnt >= 8:
            dark_in_footer += 1
            last_dark = y
    assert dark_in_footer >= 5, f"footer text pixels missing ({dark_in_footer})"
    assert 0 < h - last_dark <= 56, f"footer bottom padding unexpected: h={h} last_dark={last_dark}"
    return w, h, dark_in_footer, last_dark


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    (WORK / "logs").mkdir(parents=True, exist_ok=True)
    (WORK / "download").mkdir(parents=True, exist_ok=True)
    site_port = free_port()
    site_server = ThreadingHTTPServer(("127.0.0.1", site_port), SiteHandler)
    threading.Thread(target=site_server.serve_forever, daemon=True).start()
    site = f"http://127.0.0.1:{site_port}"
    qq_port, wx_port, console_port = free_port(), free_port(), free_port()
    qq_proc = start_mock(qq_port, "red", "satori-qq", "bot-qq", "mock-qq.log")
    start_mock(wx_port, "wechat", "satori-wx", "bot-wx", "mock-wx.log")
    root = WORK / "root"
    # 打包安装 ai_news（含本机平台声明）
    mf = json.loads((ROOT / "crates/plugins/ai-news/manifest.json").read_text(encoding="utf-8"))
    mf["platform"] = host_platform()
    ACTION_CONFIRMS.update({a["id"]: a.get("confirm", "") for p in mf.get("panels", []) for a in p.get("actions", [])})
    if mf["platform"]["os"] == "windows" and not mf.get("entry", "").endswith(".exe"):
        mf["entry"] += ".exe"
    staged = WORK / "ai-news.staged.json"
    staged.write_text(json.dumps(mf, ensure_ascii=False, indent=2), encoding="utf-8")
    apkg = WORK / "ai_news.apkg"
    exe = "acumen-ai-news" + (".exe" if host_platform()["os"] == "windows" else "")
    subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(staged), "--binary", str(BIN / exe), "--out", str(apkg)],
                   cwd=ROOT, check=True, capture_output=True)
    res = subprocess.run([str(BIN / "acumen"), "install", str(apkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True, text=True)
    installed = json.loads(res.stdout)
    ok("install.ai_news_version", installed.get("changed") and installed.get("version") == mf["version"], installed)
    cfg_path = root / "config.toml"
    cfg_path.parent.mkdir(parents=True, exist_ok=True)
    cfg_path.write_text(
        'command_prefix = ["!"]\n\n'
        f'[[bots]]\nid = "qq"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:{qq_port}"\ntoken = "devtoken"\n\n'
        f'[[bots]]\nid = "wx"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:{wx_port}"\ntoken = "devtoken"\n\n'
        f'[console]\nenabled = true\nport = {console_port}\ndev_assets = "{ROOT / "res/console"}"\n',
        encoding="utf-8")
    h = Harness(root, qq_port, wx_port, console_port)
    report = {"started_at": time.time(), "binary_dir": str(BIN)}
    try:
        h.start()
        ok("runtime.host_up", True)

        # 1) 生产旧配置兼容：groups 仅写群号 -> 显式绑定为 red 平台；不受微信最近会话污染
        h.mock_event(wx_port, "175131947", "pollution-from-wechat")
        time.sleep(0.4)
        h.configure(base_config(site, groups=["175131947"], title="AI 资讯 · 今日模型与产品速递与开源动态长标题测试"))
        task = wait_until(lambda: next((r for r in h.rows("SELECT login_id, platform, channel_id FROM tasks WHERE feature='ai_news' AND id LIKE 'ai_news:watch-%'") if r[2] == "175131947"), None), 8)
        ok("target.legacy_group_binds_red_platform", bool(task) and task[0] == "red:bot-qq" and task[1] == "red", task)

        # 长标题/长摘要/8 条只画 6 条（另有 2 条）验证底部引用行完整可见
        before_card_ids = {m.get("id") for m in h.outbox(qq_port, "175131947")}
        SITE["items"] = [make_item(i, "card", True) for i in range(1, 9)]
        h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:watch-%'")
        new_cards = wait_until(lambda: (lambda ms: ms if len(ms) >= 2 else None)([m for m in h.outbox(qq_port, "175131947") if m.get("id") not in before_card_ids and "ai-news.png" in m.get("content", "")]), 35)
        ok("card.paginates_without_dropping", bool(new_cards) and len(new_cards) >= 2, len(new_cards) if new_cards else 0)
        card_msg = (new_cards or [None])[0]
        ok("card.sent_via_scheduler", bool(card_msg) and card_msg.get("platform") == "red" and card_msg.get("self_id") == "bot-qq", card_msg and {k: card_msg.get(k) for k in ("channel_id", "platform", "self_id")})
        ok("card.no_cross_platform_missend", h.outbox(wx_port, "175131947") == [], h.outbox(wx_port, "175131947"))
        cards = sorted((root / "data/plugins/ai_news/out/cards").glob("card-*.png"), key=lambda p: p.stat().st_mtime)
        ok("card.file_created", len(cards) >= 2 and all(p.stat().st_size > 5000 for p in cards[-2:]), [p.name for p in cards[-2:]])
        from PIL import Image as _PILImage
        tallest = max(cards[-2:], key=lambda p: _PILImage.open(p).size[1])
        w, hgt, rows, last = assert_footer_visible(tallest, 700)
        assert_footer_visible(cards[-1], 450)
        ok("card.footer_fully_visible", True, {"width": w, "height": hgt, "dark_footer_rows": rows, "last_dark_y": last, "file": tallest.name})
        receipt = h.rows("SELECT receipt_id, status, platform, login_id, channel_id FROM receipts WHERE feature='ai_news' ORDER BY rowid DESC LIMIT 1")
        ok("card.receipt_platform", bool(receipt) and receipt[0][1] == "sent" and receipt[0][2] == "red" and receipt[0][3] == "red:bot-qq" and receipt[0][4] == "175131947", receipt)

        # 1b) 引用普通群友消息回复「6」：静默忽略，不误报为卡片失效
        h.action("reset_seen", {})
        h.configure(base_config(site, groups=["175131947"], card_enabled=True))
        before_reply_ids = {m.get("id") for m in h.outbox(qq_port, "175131947")}
        SITE["items"] = [make_item(1, "reply", False)]
        h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:watch-%'")
        reply_card = wait_until(lambda: next((m for m in h.outbox(qq_port, "175131947") if "ai-news.png" in m.get("content", "") and m.get("id") not in before_reply_ids), None), 25)
        ok("reply.card_sent", bool(reply_card) and bool(reply_card.get("id")), reply_card)
        before_reply = len(h.outbox(qq_port, "175131947"))
        h.mock_event(qq_port, "175131947", "6", content='<quote id="other-user-msg"/><text>6</text>')
        time.sleep(0.8)
        after_reply = h.outbox(qq_port, "175131947")
        ok("reply.non_card_numeric_ignored", len(after_reply) == before_reply and all("没有找到这张卡片" not in m.get("content", "") for m in after_reply[before_reply:]), after_reply[before_reply:])
        before_extract = len(h.outbox(qq_port, "175131947"))
        h.mock_event(qq_port, "175131947", "1", content=f'<quote id="{reply_card.get("id")}"/><text>1</text>')
        extracted = wait_until(lambda: next((m for m in h.outbox(qq_port, "175131947")[before_extract:] if "aihot.example/items/reply-1" in m.get("content", "")), None), 8)
        ok("reply.card_numeric_extracts_link", bool(extracted), h.outbox(qq_port, "175131947")[before_extract:])

        # 2) 多平台显式目标：QQ 群 + 微信私聊同时推送，各自走对应登录
        h.action("reset_seen", {})
        SITE["items"] = [make_item(i, "multi", False) for i in range(1, 3)]
        h.configure(base_config(site, targets=["red:group:175131947", "wechat:private:wxid_ud8fwsjl4kf322"], card_enabled=False))
        before_qq = len(h.outbox(qq_port, "175131947"))
        code, data = h.action("digest_now", {})
        ok("target.multi_digest_ok", code == 200 and data.get("result", {}).get("ok") and data.get("result", {}).get("sent") == 4, (code, data))
        qq_new = wait_until(lambda: h.outbox(qq_port, "175131947")[before_qq:], 8)
        wx_msgs = h.outbox(wx_port, "wxid_ud8fwsjl4kf322")
        ok("target.qq_group_sent", bool(qq_new) and qq_new[-1].get("platform") == "red" and qq_new[-1].get("group_id") == "175131947", qq_new[-1:] if qq_new else [])
        ok("target.wechat_private_sent", len(wx_msgs) == 1 and wx_msgs[-1].get("platform") == "wechat" and wx_msgs[-1].get("user_id") == "wxid_ud8fwsjl4kf322" and wx_msgs[-1].get("group_id") is None, wx_msgs[-1:])
        ok("target.no_wechat_group_leak", h.outbox(wx_port, "175131947") == [], h.outbox(wx_port, "175131947"))
        recs = h.rows("SELECT status, platform, login_id, channel_id FROM receipts WHERE feature='ai_news' ORDER BY rowid DESC LIMIT 2")
        ok("target.multi_receipts", len(recs) == 2 and {(r[1], r[2]) for r in recs} == {("red", "red:bot-qq"), ("wechat", "wechat:bot-wx")}, recs)

        # 3) 未知平台目标：记录脱敏告警并跳过，不发送到微信兜底
        h.action("reset_seen", {})
        SITE["items"] = [make_item(1, "unknown", False)]
        h.configure(base_config(site, targets=["red:group:175131947", "myspace:group:999999"], card_enabled=False))
        before_qq = len(h.outbox(qq_port, "175131947"))
        wx_before = len(h.all_outbox(wx_port))
        code, data = h.action("poll_now", {})
        result = data.get("result", {}) if isinstance(data, dict) else {}
        errors = result.get("errors", [])
        ok("target.unknown_platform_skipped", code == 200 and result.get("ok") is False and errors and any("myspace" in e for e in errors), (code, data))
        ok("target.unknown_redacted", all("999999" not in e and "175131947" not in e for e in errors), errors)
        ok("target.unknown_no_fallback_send", len(h.outbox(qq_port, "175131947")) == before_qq + 1 and len(h.all_outbox(wx_port)) == wx_before, (len(h.outbox(qq_port, "175131947")), len(h.all_outbox(wx_port))))

        # 4) 明确失败（HTTP 400）回执复用重试：同一 op_id 复用 failed 回执再发成功
        h.action("reset_seen", {})
        SITE["items"] = [make_item(1, "fault", False)]
        h.configure(base_config(site, targets=["red:group:175131947"], card_enabled=False))
        h.fault(qq_port, "bad_request", 1)
        code, data = h.action("digest_now", {})
        res1 = data.get("result", {}) if isinstance(data, dict) else {}
        ok("retry.first_failed", code == 200 and res1.get("ok") is False and res1.get("sent") == 0, (code, data))
        failed = h.rows("SELECT receipt_id, status, platform, login_id FROM receipts WHERE feature='ai_news' ORDER BY rowid DESC LIMIT 1")
        ok("retry.failed_receipt_recorded", bool(failed) and failed[0][1] == "failed" and failed[0][2] == "red" and failed[0][3] == "red:bot-qq", failed)
        before = len(h.outbox(qq_port, "175131947"))
        code, data = h.action("digest_now", {})
        res2 = data.get("result", {}) if isinstance(data, dict) else {}
        ok("retry.second_succeeds", code == 200 and res2.get("ok") and res2.get("sent") == 1, (code, data))
        after = h.rows("SELECT receipt_id, status, platform, login_id FROM receipts WHERE feature='ai_news' ORDER BY rowid DESC LIMIT 1")
        ok("retry.reuses_failed_receipt", bool(after) and after[0][0] == failed[0][0] and after[0][1] == "sent", (failed, after))
        ok("retry.single_delivery", len(h.outbox(qq_port, "175131947")) == before + 1, len(h.outbox(qq_port, "175131947")))

        # 5) 不明确回执（服务端已记录后 500）对账为 sent，不重复发送
        h.action("reset_seen", {})
        SITE["items"] = [make_item(1, "rec", False)]
        h.fault(qq_port, "error_after_record", 1)
        before = len(h.outbox(qq_port, "175131947"))
        code, data = h.action("digest_now", {})
        res3 = data.get("result", {}) if isinstance(data, dict) else {}
        ok("reconcile.send_uncertain", code == 200 and res3.get("ok") is False, (code, data))
        ok("reconcile.message_recorded_once", len(h.outbox(qq_port, "175131947")) == before + 1, len(h.outbox(qq_port, "175131947")))
        reconciled = wait_until(lambda: (lambda rows: rows and rows[0][1] == "sent" and rows[0][2] == "reconciled")(
            h.rows("SELECT receipt_id, status, detail FROM receipts WHERE feature='ai_news' ORDER BY rowid DESC LIMIT 1")), 12)
        ok("reconcile.receipt_marked_sent", bool(reconciled), h.rows("SELECT receipt_id, status, detail FROM receipts WHERE feature='ai_news' ORDER BY rowid DESC LIMIT 1"))
        code, data = h.action("digest_now", {})
        res4 = data.get("result", {}) if isinstance(data, dict) else {}
        ok("reconcile.replay_no_duplicate", code == 200 and res4.get("ok") and len(h.outbox(qq_port, "175131947")) == before + 1, (code, data, len(h.outbox(qq_port, "175131947"))))

        # 5b) 夜间卡片主题
        h.action("reset_seen", {})
        SITE["items"] = [make_item(i, "dark", False) for i in range(1, 4)]
        h.configure(base_config(site, groups=["175131947"], card_enabled=True, card_theme="dark"))
        before_dark = len(h.outbox(qq_port, "175131947"))
        h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:watch-%'")
        dark_card = wait_until(lambda: next((m for m in h.outbox(qq_port, "175131947")[before_dark:] if "ai-news.png" in m.get("content", "")), None), 25)
        dark_files = sorted((root / "data/plugins/ai_news/out/cards").glob("card-*.png"), key=lambda p: p.stat().st_mtime)
        from PIL import Image
        di = Image.open(dark_files[-1]).convert("RGB")
        ok("card.dark_theme_background", bool(dark_card) and di.size[0] == 608 and max(di.getpixel((2, 2))) < 90, {"corner": di.getpixel((2, 2)), "size": di.size})
        # 5c) 文档卡（ai日报）
        h.configure(base_config(site, groups=["175131947"], card_enabled=True, card_theme="light"))
        h.mock_event(qq_port, "175131947", "!ai日报")
        doc_msg = wait_until(lambda: next((m for m in h.outbox(qq_port, "175131947") if "ai-news-doc.png" in m.get("content", "")), None), 20)
        doc_files = sorted((root / "data/plugins/ai_news/out/cards").glob("doc-*.png"), key=lambda p: p.stat().st_mtime)
        ok("doc_card.sent", bool(doc_msg) and len(doc_files) >= 1 and doc_files[-1].stat().st_size > 5000, doc_msg)
        dd = Image.open(doc_files[-1]).convert("RGB")
        ok("doc_card.rendered", dd.size[0] == 608 and dd.size[1] >= 520 and dd.getpixel((2, 2))[0] > 150, dd.size)
        # 6) 目标平台离线：不向另一平台兜底发送，脱敏告警并跳过
        qq_proc.terminate()
        try: qq_proc.wait(timeout=5)
        except Exception: qq_proc.kill()
        gone = wait_until(lambda: not any(c.get("login_id") == "red:bot-qq" for c in h.state().get("satori", {}).get("connections", [])), 12)
        ok("offline.qq_disconnected", bool(gone), h.state().get("satori", {}).get("connections"))
        h.action("reset_seen", {})
        SITE["items"] = [make_item(1, "off", False)]
        h.configure(base_config(site, targets=["red:group:175131947"], card_enabled=False))
        wx_before = len(h.outbox(wx_port, "175131947"))
        code, data = h.action("digest_now", {})
        res5 = data.get("result", {}) if isinstance(data, dict) else {}
        ok("offline.red_target_skipped_no_cross_fallback", code == 200 and res5.get("ok") is False and res5.get("sent") == 0, (code, data))
        ok("offline.no_wechat_fallback_send", len(h.outbox(wx_port, "175131947")) == wx_before, h.outbox(wx_port, "175131947"))
        leaked = h.rows("SELECT COUNT(*) FROM receipts WHERE feature='ai_news' AND channel_id='175131947' AND platform='wechat'")[0][0]
        ok("offline.no_wechat_receipt", leaked == 0, leaked)
        plugin_logs = [q.read_text(errors="replace") for q in (root / "logs").glob("plugin-ai_news.log*")]
        log_text = "\n".join(plugin_logs)
        ok("offline.log_redacted", "red:group:175***" in log_text and "175131947" not in log_text, log_text[-500:])
    finally:
        h.close()
        for name, proc, log in PROCS:
            if proc.poll() is None:
                try: proc.terminate(); proc.wait(timeout=3)
                except Exception:
                    try: proc.kill()
                    except Exception: pass
            try: log.close()
            except Exception: pass
        try: site_server.shutdown()
        except Exception: pass
    report["finished_at"] = time.time()
    report["checks"] = len(RESULTS)
    report["passed"] = sum(1 for r in RESULTS if r["ok"])
    report["results"] = RESULTS
    out = PREFIX / "tmp" / "ai-news-results.json"
    out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"OK {report['passed']}/{report['checks']} -> {out}")


if __name__ == "__main__":
    main()