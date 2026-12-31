#!/usr/bin/env python3
"""端到端离屏验证：mock AIHOT HTTP + acumen dev（mock-satori）。

覆盖：
- 单次抓取多目标扇出（2 目标 1 次 /items 请求 → 2 张卡）
- ETag 304 不再重复推送
- 新条目到达 → 仅推新条目
- 跨轮同事件换信源（相似标题、新 id）不再重复推送
- 额度重置 status+revision 增量：首次只读 status；revision 变化才抓 recent；
  announced→completed 只提醒一次；重复检查 0 正文 0 发送
- 429 Retry-After 退避：冷却期内不再发起请求，冷却后恢复
- 所有请求带 aihot-api/2.0.0 UA 与 Accept-Encoding: gzip

运行：python3 scripts/verify_ai_news_e2e.py [--port 8799]
"""
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ARGS = sys.argv[1:]
PORT = int(ARGS[ARGS.index("--port") + 1]) if "--port" in ARGS else 8799
MOCK_PORT = PORT + 7
DEV_ROOT = Path(os.environ.get("TMPDIR") or (Path.home() / "tmp")) / f"acumen-ai-news-e2e-{os.getpid()}"

checks = []


def check(name, ok, detail=""):
    ok = bool(ok)
    checks.append({"name": name, "ok": ok, "detail": str(detail)[:240]})
    print(("PASS" if ok else "FAIL"), name, str(detail)[:160])
    if not ok:
        raise SystemExit(f"e2e check failed: {name} {detail}")


class AihotMock:
    def __init__(self):
        self.lock = threading.Lock()
        self.items = []
        self.revisions = {s: "r1" for s in ("codex", "claude", "antigravity", "grok-bot", "minimax")}
        self.events = {s: [] for s in ("codex", "claude", "antigravity", "grok-bot", "minimax")}
        self.requests = []
        self.force_items_status = 0
        self.retry_after = "2"

    def snapshot_items(self):
        with self.lock:
            payload = json.dumps({
                "schemaVersion": 1,
                "items": list(self.items),
            }, ensure_ascii=False).encode()
            return payload

    def requests_since(self, n):
        with self.lock:
            return list(self.requests[n:])

    def req_count(self):
        with self.lock:
            return len(self.requests)


def make_mock(ai: AihotMock):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *args):  # noqa: D401
            pass

        def send(self, status, body=b"", headers=None, gzip_body=True):
            self.send_response(status)
            hdrs = dict(headers or {})
            if body and gzip_body:
                raw = gzip.compress(body)
                self.send_header("Content-Encoding", "gzip")
            else:
                raw = body
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            for k, v in hdrs.items():
                self.send_header(k, v)
            self.end_headers()
            if raw:
                self.wfile.write(raw)

        def do_GET(self):  # noqa: N802
            parsed = urllib.parse.urlsplit(self.path)
            path = parsed.path
            qs = urllib.parse.parse_qs(parsed.query)
            ua = self.headers.get("User-Agent", "")
            ae = self.headers.get("Accept-Encoding", "")
            inm = self.headers.get("If-None-Match", "")
            rec = {"path": path, "query": parsed.query, "ua": ua, "ae": ae, "status": 0, "inm": inm}
            with ai.lock:
                ai.requests.append(rec)
            if "gzip" not in ae:
                rec["status"] = 406
                return self.send(406, json.dumps({"code": "compression_required", "detail": "gzip required"}).encode())
            if path == "/api/v1/items":
                with ai.lock:
                    forced = ai.force_items_status
                    retry = ai.retry_after
                if forced:
                    rec["status"] = forced
                    return self.send(forced, json.dumps({"code": "rate_limited", "detail": "slow down", "retryAfter": int(retry)}).encode(), {"Retry-After": retry})
                body = ai.snapshot_items()
                etag = 'W/"' + hashlib.sha1(body).hexdigest()[:16] + '"'
                if inm == etag:
                    rec["status"] = 304
                    self.send_response(304)
                    self.send_header("ETag", etag)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                rec["status"] = 200
                return self.send(200, body, {"ETag": etag})
            if path.endswith("-resets/status"):
                slug = path.split("/api/v1/")[1].split("-resets/status")[0]
                with ai.lock:
                    rev = ai.revisions.get(slug, "r1")
                rec["status"] = 200
                return self.send(200, json.dumps({"schemaVersion": 1, "product": slug, "revision": rev}).encode())
            if path.endswith("-resets/recent"):
                slug = path.split("/api/v1/")[1].split("-resets/recent")[0]
                with ai.lock:
                    rev = ai.revisions.get(slug, "r1")
                    events = list(ai.events.get(slug, []))
                body = json.dumps({
                    "schemaVersion": 1, "timezone": "Asia/Shanghai", "today": "2026-12-31",
                    "checkedAt": "2026-12-31T09:00:00.000+08:00", "historyFrom": "2026-12-24T00:00:00.000+08:00",
                    "count": len(events), "events": events, "activities": [], "revision": rev,
                    "monitor": {"status": "healthy", "lastAttemptAt": None, "lastCollectedAt": None, "lastVerifiedAt": None, "heldWindowCount": 0, "pendingCount": 0, "reviewCount": 0},
                    "outage": None,
                }, ensure_ascii=False).encode()
                etag = 'W/"' + hashlib.sha1(body).hexdigest()[:16] + '"'
                if inm == etag:
                    rec["status"] = 304
                    self.send_response(304)
                    self.send_header("ETag", etag)
                    self.send_header("Content-Length", "0")
                    self.end_headers()
                    return
                rec["status"] = 200
                return self.send(200, body, {"ETag": etag})
            if path == "/api/v1/hot-topics":
                rec["status"] = 200
                return self.send(200, json.dumps({"schemaVersion": 1, "count": 0, "items": []}).encode())
            rec["status"] = 404
            return self.send(404, json.dumps({"code": "not_found", "detail": "not found"}).encode())

    srv = ThreadingHTTPServer(("127.0.0.1", MOCK_PORT), Handler)
    th = threading.Thread(target=srv.serve_forever, daemon=True)
    th.start()
    return srv


def item(id_, title, ts=1798679000):
    return {
        "id": id_, "title": title,
        "summary": f"{title} 的摘要说明。", "reason": None,
        "source": {"name": "Test Source"},
        "links": {"aihot": f"https://aihot.news/items/{id_}", "original": f"https://example.com/{id_}"},
        "publishedAt": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(ts)),
        "discoveredAt": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(ts)),
        "category": "ai-models", "score": 80, "selected": True,
    }


def reset_event(id_, phase, status, title):
    return {
        "id": id_, "type": "direct_reset", "label": "全员重置", "displayLabel": "额度重置",
        "presentation": {"status": status, "phase": phase, "audienceZh": "所有付费用户", "productsZh": "所有模型", "scopeLabel": "Pro"},
        "estimate": {"from": "2026-12-31T10:00:00+08:00", "through": "2026-12-31T12:00:00+08:00", "basis": "model", "label": "北京时间 12月31日 10:00–12:00", "reason": "测试"},
        "status": status, "title": title, "scope": "Pro", "createdAt": "2026-12-31T09:00:00+08:00",
        "updatedAt": "2026-12-31T09:00:00+08:00", "confirmedAt": None, "occurredOn": None, "confirmationBasis": None,
        "schedule": None,
        "posts": [{"id": "p1", "author": "tibo", "publishedAt": "2026-12-31T09:00:00+08:00", "stage": "预告", "text": f"{title} 原帖", "fullText": f"{title} 原帖", "url": "https://x.com/i/status/1", "action": "announce", "terms": False}],
        "url": "https://aihot.news/codex-reset",
    }


def http_json(url, data=None):
    req = urllib.request.Request(url, data=json.dumps(data).encode() if data is not None else None,
                                 headers={"Content-Type": "application/json"}, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=90) as r:
        return json.loads(r.read())


def main():
    if DEV_ROOT.exists():
        shutil.rmtree(DEV_ROOT)
    cache = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
    cands = [cache / "acumen-target/debug/acumen", ROOT / "target/debug/acumen"]
    dev_bin = next((p for p in cands if p.is_file()), None)
    if dev_bin is None:
        print("building host + mock-satori ...")
        subprocess.run(["cargo", "build", "--offline", "-p", "acumen-host", "-p", "acumen-mock-satori"],
                       cwd=ROOT, check=True, env={**os.environ, "CARGO_NET_OFFLINE": "true"})
        dev_bin = cache / "acumen-target/debug/acumen"
    exe_dir = dev_bin.parent
    check("dev:mock_binary", (exe_dir / "acumen-mock-satori").is_file(), exe_dir)
    ai = AihotMock()
    srv = make_mock(ai)
    log_path = DEV_ROOT.with_suffix(".log")
    log_f = open(log_path, "w")
    env = dict(os.environ)
    env.pop("CARGO_TARGET_DIR", None)
    env["CARGO_NET_OFFLINE"] = "true"
    dev = subprocess.Popen([str(dev_bin), "dev", "ai_news", "--root", str(DEV_ROOT), "--port", str(PORT)],
                           cwd=ROOT, env=env, stdout=log_f, stderr=subprocess.STDOUT)
    try:
        # 等待 dev 就绪（mock 已识别 + console URL）
        deadline = time.time() + 240
        console_raw = ""
        while time.time() < deadline:
            if dev.poll() is not None:
                raise SystemExit("dev exited early:\n" + log_path.read_text()[-2000:])
            cu = DEV_ROOT / "state/console-url.txt"
            if cu.is_file():
                txt = cu.read_text().strip()
                if txt and "connected to mock" in log_path.read_text(errors="ignore"):
                    console_raw = txt
                    break
            time.sleep(0.5)
        check("dev:ready", bool(console_raw), log_path)
        u = urllib.parse.urlsplit(console_raw)
        cbase = f"{u.scheme}://{u.netloc}"
        token = urllib.parse.parse_qs(u.query)["t"][0]

        def cget(path):
            sep = "&" if "?" in path else "?"
            return http_json(cbase + path + sep + "t=" + urllib.parse.quote(token))

        def cpost(path, body):
            sep = "&" if "?" in path else "?"
            return http_json(cbase + path + sep + "t=" + urllib.parse.quote(token), body)

        def mock_outbox():
            with urllib.request.urlopen(f"http://127.0.0.1:{PORT}/mock/outbox", timeout=10) as r:
                return json.loads(r.read())["outbox"]

        def panel_data():
            return cget("/api/plugins/ai_news/panel/news_console")["data"]

        def act(name, params=None):
            panel = cget("/api/plugins/ai_news/panel/news_console")["panel"]
            decl = {a["id"]: a for a in panel["actions"]}[name]
            body = {"confirm": decl.get("confirm", ""), "params": params or {}}
            return cpost(f"/api/plugins/ai_news/panel/news_console/action/{name}", body)

        def outbox_len():
            return len(mock_outbox())

        # 配置：2 目标，指向本地 mock，关闭定时，只手动驱动
        cfg = {
            "aihot_enabled": True, "aihot_base": f"http://127.0.0.1:{MOCK_PORT}",
            "targets": ["red:group:testgroup", "red:private:user-1"],
            "realtime_enabled": False, "schedule_enabled": False, "resets_enabled": False,
            "card_scale": 1, "send_interval_seconds": 0, "send_interval_max_seconds": 0,
            "poll_seconds": 60, "min_items": 1, "limit": 10, "card_max_items": 6,
        }
        r = cpost("/api/plugins/ai_news/config", {"config": cfg})
        check("config:applied", r.get("ok"), r)

        # 1) 单次抓取 + 2 目标扇出
        ai.items = [item("i1", "OpenAI 发布新一代推理模型 Alpha")]
        n0 = outbox_len(); q0 = ai.req_count()
        r = act("poll_now")
        res = r.get("result", {})
        reqs = ai.requests_since(q0)
        check("fanout:sent_total", res.get("sent") == 2, res)  # 1 条 × 2 目标
        check("fanout:two_messages", outbox_len() - n0 == 2, outbox_len() - n0)
        check("fanout:single_items_request", sum(1 for q in reqs if q["path"] == "/api/v1/items") == 1, [q["path"] for q in reqs])
        check("fanout:ua_and_gzip", all(q["ua"] == "aihot-api/2.0.0" and "gzip" in q["ae"] for q in reqs), [q["ua"] for q in reqs])

        # 2) ETag 304 不重复
        n0 = outbox_len(); q0 = ai.req_count()
        r = act("poll_now")
        reqs = ai.requests_since(q0)
        check("etag:no_send", r.get("result", {}).get("sent") == 0, r)
        check("etag:304_returned", any(q["status"] == 304 for q in reqs), [q["status"] for q in reqs])
        check("etag:no_outbox", outbox_len() - n0 == 0, outbox_len() - n0)

        # 3) 新条目到达 → 只推新条目
        ai.items = [item("i2", "Google 发布 Gemini 4 新版本", 1798679100), item("i1", "OpenAI 发布新一代推理模型 Alpha")]
        n0 = outbox_len()
        r = act("poll_now")
        check("new:two_targets", outbox_len() - n0 == 2, outbox_len() - n0)
        check("new:sent", r.get("result", {}).get("sent") == 2, r)

        # 4) 跨轮同事件换信源（相似标题、新 id）不重复
        ai.items = [
            item("i3", "Google 发布 Gemini 4 新版本并开放 API", 1798679200),
            item("i2", "Google 发布 Gemini 4 新版本", 1798679100),
            item("i1", "OpenAI 发布新一代推理模型 Alpha"),
        ]
        n0 = outbox_len()
        r = act("poll_now")
        check("dedupe_event:no_send", outbox_len() - n0 == 0 and r.get("result", {}).get("sent") == 0, r)

        # 5) 全新事件 + 相似旧事件混合 → 只推全新事件
        ai.items = [
            item("i4", "Anthropic 宣布 Claude Opus 5.6 上线", 1798679300),
            item("i3", "Google 发布 Gemini 4 新版本并开放 API", 1798679200),
            item("i2", "Google 发布 Gemini 4 新版本", 1798679100),
            item("i1", "OpenAI 发布新一代推理模型 Alpha"),
        ]
        n0 = outbox_len()
        r = act("poll_now")
        check("dedupe_event:mixed_send_one", outbox_len() - n0 == 2 and r.get("result", {}).get("sent") == 2, r)

        # 6) 额度重置 status + revision 增量与一次性提醒
        ai.events["codex"] = [reset_event("e1", "in_progress", "announced", "额度重置已启动")]
        cpost("/api/plugins/ai_news/config", {"config": {"resets_enabled": True}})
        n0 = outbox_len(); q0 = ai.req_count()
        r = act("resets_now")
        reqs = ai.requests_since(q0)
        check("reset:init_no_alert", outbox_len() - n0 == 0, outbox_len() - n0)
        check("reset:init_5_status_5_recent",
              sum(1 for q in reqs if q["path"].endswith("/status")) == 5 and sum(1 for q in reqs if q["path"].endswith("/recent")) == 5,
              [q["path"] for q in reqs])
        # 无变化：只有 5 次 status，0 次 recent
        q0 = ai.req_count(); n0 = outbox_len()
        act("resets_now")
        reqs = ai.requests_since(q0)
        check("reset:unchanged_only_status",
              sum(1 for q in reqs if q["path"].endswith("/status")) == 5 and sum(1 for q in reqs if q["path"].endswith("/recent")) == 0,
              [q["path"] for q in reqs])
        check("reset:unchanged_no_send", outbox_len() - n0 == 0, outbox_len() - n0)
        # 完成：revision 变化 → 1 次 recent + 2 目标提醒
        ai.events["codex"] = [reset_event("e1", "completed", "confirmed", "Codex 额度重置已完成")]
        ai.revisions["codex"] = "r2"
        q0 = ai.req_count(); n0 = outbox_len()
        r = act("resets_now")
        reqs = ai.requests_since(q0)
        check("reset:completed_sends", outbox_len() - n0 == 2, outbox_len() - n0)
        check("reset:completed_one_recent", sum(1 for q in reqs if q["path"].endswith("/recent")) == 1, [q["path"] for q in reqs])
        check("reset:completed_result", r.get("result", {}).get("sent") == 2, r)
        # 再次检查：只 status，不重复提醒
        q0 = ai.req_count(); n0 = outbox_len()
        act("resets_now")
        reqs = ai.requests_since(q0)
        check("reset:repeat_no_dup", outbox_len() - n0 == 0 and sum(1 for q in reqs if q["path"].endswith("/recent")) == 0, [q["path"] for q in reqs])
        cpost("/api/plugins/ai_news/config", {"config": {"resets_enabled": False}})

        # 7) 429 Retry-After 退避
        ai.force_items_status = 429
        ai.retry_after = "2"
        ai.items = [item("i5", "Meta 开源新模型", 1798679400)] + ai.items
        q0 = ai.req_count()
        r = act("poll_now")
        reqs = ai.requests_since(q0)
        r429 = r.get("result", {})
        check("429:error_surfaced", r429.get("ok") is False and any("HTTP 429" in str(e) for e in r429.get("errors", [])), r)
        check("429:one_request", len(reqs) == 1, len(reqs))
        bl = panel_data().get("backoff_left", 0)
        check("429:backoff_set", bl > 0, bl)
        # 冷却期内不再发请求
        q0 = ai.req_count()
        r = act("poll_now")
        rcool = r.get("result", {})
        check("429:cooling_skip", r.get("ok") is False or rcool.get("ok") is False, r)
        check("429:cooling_no_request", ai.req_count() == q0, ai.req_count() - q0)
        time.sleep(2.6)
        ai.force_items_status = 0
        n0 = outbox_len()
        r = act("poll_now")
        check("429:recovered_sends", outbox_len() - n0 == 2, outbox_len() - n0)

        passed = sum(1 for c in checks if c["ok"])
        print(f"verify_ai_news_e2e: {passed}/{len(checks)} checks passed")
        (DEV_ROOT.parent / "ai-news-e2e-report.json").write_text(json.dumps({"ok": True, "passed": passed, "total": len(checks), "checks": checks}, ensure_ascii=False, indent=2))
    finally:
        try:
            dev.terminate()
            dev.wait(timeout=5)
        except Exception:
            dev.kill()
        srv.shutdown()
        log_f.close()
        # dev harness 被信号结束时可能留下 host / mock 子进程：按实例目录与端口精确清理
        for pat in (f"serve --root {DEV_ROOT}", f"mock-satori --listen 127.0.0.1:{PORT} "):
            subprocess.run(["pkill", "-f", pat], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(0.5)
        # 清理 dev 实例，避免占用空间
        shutil.rmtree(DEV_ROOT, ignore_errors=True)


if __name__ == "__main__":
    main()
