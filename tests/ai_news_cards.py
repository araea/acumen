#!/usr/bin/env python3
"""AI 资讯 1.2.0 卡片化与配置接通验收（tests/ai_news_cards.py）：

覆盖：
a) aihot_enabled 显式 false（groups 非空或空）时 AIHOT 轮询/定时档/指令均不推；
b) slots-cron 解耦实时开关准时出日报/热点/速递卡片，run_slot_now 出周/月报，RSS 定时摘要出卡片；
c) 手动日报/周报/月报/模型榜/价格榜/重置/资讯/热点全部出结构化卡片图，分页不丢条目与缓存配置生效；
d) card_enabled=false 或发图失败时兜底为要点分段或合并转发，无超长文字墙；
e) 引用本插件卡片回复序号/0 提取链接（全局序号跨页精确），引用普通消息回数字完全静默；
f) user:wxid_ 等微信 ID 自动路由到微信 mock 私聊（裸 channel_id、type=1），不发到 QQ；
g) manifest 死配置清零、中文 label/section/widget/depends、指令 examples/detail 与 panel confirm 自检。

运行：PYTHONDONTWRITEBYTECODE=1 python3 tests/ai_news_cards.py
结果：$PREFIX/tmp/ai-news-cards-results.json（不写仓库 docs）
"""
import datetime
import hashlib
import json
import os
import re
import shutil
import signal
import socket
import sqlite3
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
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-ai-news-cards"
RESULTS = []
PROCS = []
CONFIRMS = {}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:600]) if detail and not cond else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:900])


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def wait_until(fn, timeout=20.0, interval=0.1):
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


def http_json(url, body=None, method=None, timeout=90):
    data = None
    headers = {}
    if body is not None:
        data = json.dumps(body, ensure_ascii=False).encode()
        headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
            try:
                return r.status, json.loads(raw.decode())
            except Exception:
                return r.status, raw
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw.decode())
        except Exception:
            return e.code, raw.decode(errors="replace")


def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24,
                "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "arm64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def iso_now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z")


def iso_hours_ago(h):
    dt = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(hours=h)
    return dt.isoformat().replace("+00:00", "Z")


def bj_hm(offset_sec=0):
    tz = datetime.timezone(datetime.timedelta(hours=8))
    dt = datetime.datetime.now(tz) + datetime.timedelta(seconds=offset_sec)
    return dt.strftime("%H:%M")


def make_item(n, prefix="m", summary_len=100, published=None, with_reason=False):
    title = f"{prefix.upper()}-{n} 模型与工具链最新进展标题"
    summary = f"{prefix}-{n} 摘要：" + ("详细说明这次更新解决了什么问题以及开发者关心哪些变化。" * 6)
    summary = summary[:max(20, summary_len)]
    links = {"aihot": f"https://aihot.example/items/{prefix}-{n}", "original": f"https://orig.example/{prefix}-{n}"}
    d = {
        "id": f"{prefix}-{n}", "title": title, "summary": summary, "links": links,
        "source": {"name": f"信源{prefix}"}, "category": "ai-models", "selected": True, "score": 80 + (n % 15),
        "publishedAt": published or iso_now(),
    }
    if with_reason:
        d["reason"] = f"推荐理由{prefix}-{n}：值得开发者重点关注的新能力"
    return d


def make_report(kind):
    now = datetime.datetime.now(datetime.timezone.utc)
    bj = datetime.datetime.now(datetime.timezone(datetime.timedelta(hours=8)))
    monday = (bj - datetime.timedelta(days=bj.weekday())).strftime("%Y-%m-%d")
    sunday = (bj - datetime.timedelta(days=bj.weekday()) + datetime.timedelta(days=6)).strftime("%Y-%m-%d")
    first_day = bj.replace(day=1).strftime("%Y-%m-%d")
    sections = []
    for si, name in enumerate(["模型发布/更新", "产品与应用", "行业与资本", "论文与研究"]):
        items = [make_item(i * 5 + si + 1, f"{kind}sec", 140) for i in range(5)]
        # 让各栏目条目 id 全局唯一
        for k, it in enumerate(items):
            uid = f"{kind}-s{si}-i{k}"
            it["id"] = uid
            it["links"] = {"aihot": f"https://aihot.example/items/{uid}", "original": f"https://orig.example/{uid}"}
            it["title"] = f"{name}重点 {k + 1}（{kind}）"
        sections.append({"label": name, "summary": f"本栏目聚焦{name}本周关键变化。", "items": items})
    flashes = []
    for fi in range(3):
        uid = f"{kind}-flash-{fi}"
        flashes.append({"id": uid, "title": f"快讯要点 {fi + 1}（{kind}）", "source": {"name": "快讯源"},
                        "links": {"aihot": f"https://aihot.example/items/{uid}"}, "publishedAt": iso_now()})
    r = {
        "generatedAt": iso_now(), "periodStart": first_day, "periodEnd": (bj.replace(year=bj.year + (1 if bj.month == 12 else 0), month=1 if bj.month == 12 else bj.month + 1, day=1) - datetime.timedelta(days=1)).strftime("%Y-%m-%d"),
        "lead": {"title": "今日多模态与推理模型齐发", "leadParagraph": "今天主线集中在低成本推理与Agent工具链，多个团队发布新版本。"},
        "sections": sections, "flashes": flashes,
        "highlights": [sections[0]["items"][0]],
        "links": {"aihot": f"https://aihot.example/{kind}/latest"},
    }
    if kind == "daily":
        r["date"] = bj.strftime("%Y-%m-%d")
    elif kind == "weekly":
        iso = bj.isocalendar()
        r["week"] = f"{iso[0]}-W{iso[1]:02d}"
        r["headline"] = "本周推理成本继续下探"
        r["overview"] = "本周开源与闭源模型密集迭代，价格与速度同步优化。"
        r["periodStart"], r["periodEnd"] = monday, sunday
    else:
        r["month"] = bj.strftime("%Y-%m")
        r["headline"] = "月度 AI 产业全景回顾"
        r["overview"] = "本月模型能力、商业化与基础设施同步演进。"
    return {"report": r}


def make_board_md(prices=False):
    lines = ["# 大模型排行榜" if not prices else "# 大模型 API 价格对比", "", "- 更新：2026-12-24 08:00（北京时间）", "", "## 价格（共 16 个模型）" if prices else "## 排名（共 16 个模型）", ""]
    if prices:
        lines.append("| 名次 | 模型 | 厂商 | 输入 | 输出 | 缓存命中 | 一般用量折算 | 上下文 | AIHOT 评分 |")
        lines.append("| --- | --- | --- | --- | --- | --- | --- | --- | --- |")
        for i in range(1, 17):
            lines.append(f"| {i} | [Model-{i} Pro](https://aihot.example/leaderboard/m-{i}) | 厂商{i % 5} | ¥{i}.50（$1） | ¥{i*4}.00（$4） | ¥0.1 | ¥{i}.20 | 100万 | {90 - i} |")
    else:
        lines.append("| 名次 | 模型 | 厂商 | AIHOT 评分 | 上线日期 | 官方 API 价格（每百万 Token，输入 / 输出） |")
        lines.append("| --- | --- | --- | --- | --- | --- |")
        for i in range(1, 17):
            lines.append(f"| {i} | [Model-{i} Pro](https://aihot.example/leaderboard/m-{i}) | 厂商{i % 5} | {92 - i * 0.8:.1f} | 2026-12-{i:02d} | ¥{i*2}.5 / ¥{i*10}.0（$3 / $12） |")
    lines += ["", "## 有成绩、暂不排名", "", "| 名次 | 模型 | 厂商 | AIHOT 评分 |", "| --- | --- | --- | --- |",
              "| — | [Pending-1](https://aihot.example/leaderboard/p1) | 厂商X | 61.0 |"]
    return "\n".join(lines) + "\n"


def make_reset(slug, extra_events):
    base_ev = [{
        "id": f"{slug}-base-1", "type": "direct_reset", "label": "额度重置", "displayLabel": "额度重置",
        "status": "confirmed", "presentation": {"status": "confirmed", "productsZh": slug.capitalize()},
        "title": f"{slug.capitalize()} 额度重置已完成",
        "schedule": {"label": "北京时间预计 12月20日 08:00 前"},
        "createdAt": "2026-12-19T13:41:43+08:00", "updatedAt": "2026-12-20T06:21:11+08:00",
        "url": f"https://aihot.example/{slug}-reset",
        "posts": [{"id": "p1", "publishedAt": "2026-12-20T06:20:00+08:00", "text": "官方确认本周额度重置已全部完成。", "url": "https://x.example/post1"}],
    }]
    return {"schemaVersion": 1, "timezone": "Asia/Shanghai", "events": base_ev + extra_events,
            "url": f"https://aihot.example/{slug}-reset"}


def make_rss():
    items = []
    for i in range(1, 5):
        items.append(f"""<item><title>RSS 订阅文章 {i}：开源模型动态</title><link>https://rss.example/post/{i}</link><guid>rss-{i}</guid><description>这是 RSS 第 {i} 篇正文摘要，介绍社区最新进展。</description><pubDate>{datetime.datetime.now(datetime.timezone.utc).strftime('%a, %d %b %Y %H:%M:%S GMT')}</pubDate></item>""")
    return ('<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>测试AI博客</title>' + "".join(items) + "</channel></rss>").encode()


SITE = {"items": [], "item_queries": [], "board_hits": {}, "extra_resets": {}}


class SiteHandler(BaseHTTPRequestHandler):
    def log_message(self, fmt, *args):
        pass

    def send_bytes(self, body, ctype="application/json; charset=utf-8", etag=None, status=200, extra=None):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        if etag:
            self.send_header("ETag", etag)
        self.send_header("Content-Length", str(len(body)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionError):
                pass

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        path = u.path
        q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
        SITE.setdefault("hits", {})[path] = SITE.setdefault("hits", {}).get(path, 0) + 1
        if path == "/api/v1/items":
            SITE["item_queries"].append(q)
            body = json.dumps({"items": SITE["items"]}, ensure_ascii=False).encode()
            tag = '"' + hashlib.md5(body).hexdigest() + '"'
            inm = self.headers.get("If-None-Match")
            if inm and inm == tag:
                self.send_response(304)
                self.send_header("ETag", tag)
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            self.send_bytes(body, etag=tag)
            return
        if path in ("/api/v1/dailies/latest", "/api/v1/weeklies/latest", "/api/v1/monthlies/latest"):
            kind = "daily" if "dailies" in path else ("weekly" if "weeklies" in path else "monthly")
            self.send_bytes(json.dumps(make_report(kind), ensure_ascii=False).encode())
            return
        if path == "/api/v1/hot-topics":
            items = []
            for i in range(1, 11):
                t = {
                    "rank": i, "id": f"hot-{i}", "storyPublicId": f"story-{i}", "title": f"热点事件 {i}：头部厂商发布新模型能力",
                    "links": {"story": f"https://aihot.example/story/story-{i}", "aihot": f"https://aihot.example/items/hot-{i}", "original": f"https://x.example/hot{i}"},
                    "sourceCount": 10 - i, "participantCount": 30 - i, "signalCount": 50 - i,
                    "sourceNames": [f"媒体{i}（RSS）", f"X 博主{i}"], "latestAt": iso_now(),
                }
                if i == 1:
                    t["summary"] = "头部厂商今日发布新一代模型，重点提升长上下文与推理效率。"
                items.append(t)
            self.send_bytes(json.dumps({"count": len(items), "items": items}, ensure_ascii=False).encode())
            return
        if path.startswith("/api/v1/stories/"):
            sid = path.rsplit("/", 1)[-1]
            body = {"story": {"title": f"热点事件详情 {sid}", "digest": "第一段综述：事件起因与官方发布细节。\n\n第二段综述：社区评价与性能实测数据。\n\n第三段综述：后续定价与开放计划。",
                              "latest": "最新进展：官方补充了开源权重下载地址。", "sourceCount": 8, "reportCount": 14,
                              "links": {"aihot": f"https://aihot.example/story/{sid}", "original": "https://orig.example/story"}}}
            self.send_bytes(json.dumps(body, ensure_ascii=False).encode())
            return
        if path == "/leaderboard.md" or (path.startswith("/leaderboard/category/") and path.endswith(".md") and not path.endswith("prices.md")):
            SITE["board_hits"][path] = SITE["board_hits"].get(path, 0) + 1
            self.send_bytes(make_board_md(False).encode(), ctype="text/markdown; charset=utf-8")
            return
        if path.endswith("prices.md"):
            SITE["board_hits"][path] = SITE["board_hits"].get(path, 0) + 1
            self.send_bytes(make_board_md(True).encode(), ctype="text/markdown; charset=utf-8")
            return
        m = re.match(r"^/api/v1/([a-z-]+)-resets/recent$", path)
        if m:
            slug = m.group(1)
            extra = SITE["extra_resets"].get(slug, [])
            self.send_bytes(json.dumps(make_reset(slug, extra), ensure_ascii=False).encode())
            return
        if path == "/rss.xml":
            self.send_bytes(make_rss(), ctype="application/rss+xml; charset=utf-8")
            return
        if path == "/slow.json":
            time.sleep(4)
            self.send_bytes(json.dumps({"items": []}).encode())
            return
        self.send_response(404)
        self.send_header("Content-Length", "0")
        self.end_headers()


class Harness:
    def __init__(self, root, qq_port, wx_port, console_port):
        self.root = root
        self.qq = qq_port
        self.wx = wx_port
        self.console = console_port
        self.token = ""
        self.log_path = WORK / "logs" / "host.log"

    def start(self):
        self.log_file = open(self.log_path, "wb")
        env = os.environ.copy()
        env.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "300000", "ACUMEN_MAX_WORKERS": "32",
            "ACUMEN_DOWNLOAD_DIR": str(WORK / "download"), "ACUMEN_SCREENSHOT_PIXELS": "40000000",
        })
        self.host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, env=env, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.host, self.log_file))
        assert wait_until(lambda: (self.root / "state/console-token").exists() and len((self.root / "state/console-token").read_text().strip()) > 8, 25), "console not ready"
        self.token = (self.root / "state/console-token").read_text().strip()
        assert wait_until(lambda: (lambda s: s.get("satori", {}).get("connections") and all(c.get("events_live") for c in s["satori"]["connections"]))(self.state()), 25), "satori not live"

    def api(self, path, body=None, timeout=120):
        sep = "&" if "?" in path else "?"
        return http_json(f"http://127.0.0.1:{self.console}{path}{sep}t={self.token}", body, timeout=timeout)

    def state(self):
        return self.api("/api/state")[1]

    def configure(self, cfg):
        code, data = self.api("/api/plugins/ai_news/config", {"config": cfg})
        assert code == 200 and isinstance(data, dict) and data.get("ok"), f"config failed {code} {str(data.get('report', data))[:1500]}"
        time.sleep(0.25)
        return data

    def action(self, action, params=None, include_confirm=True, confirm=None):
        body = {"params": params or {}}
        c = CONFIRMS.get(action, "") if confirm is None else confirm
        if include_confirm and c:
            body["confirm"] = c
        return self.api(f"/api/plugins/ai_news/panel/news_console/action/{action}", body)

    def mock_event(self, port, group, text, user="u1", content=None):
        body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
        if content is not None:
            body["content"] = content
        return http_json(f"http://127.0.0.1:{port}/mock/event", body)[1]

    def clear_mock(self, port):
        return http_json(f"http://127.0.0.1:{port}/mock/reset", {}, method="POST")

    def outbox(self, port, channel):
        _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id={urllib.parse.quote(channel)}")
        return data.get("outbox", [])

    def all_outbox(self, port):
        _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id=")
        return data.get("outbox", [])

    def fault(self, port, mode, count):
        return http_json(f"http://127.0.0.1:{port}/mock/fault", {"mode": mode, "count": count})[1]

    def rows(self, sql, args=()):
        con = sqlite3.connect(str(self.root / "data/acumen.db"), timeout=8)
        try:
            cur = con.execute(sql, args)
            rows = cur.fetchall()
            con.commit()
            return rows
        finally:
            con.close()

    def kv_json(self, key, default=None):
        rows = self.rows("SELECT value FROM kv WHERE feature='ai_news' AND key=?", (key,))
        if not rows:
            return default
        try:
            return json.loads(rows[0][0])
        except Exception:
            return default

    def close(self):
        if getattr(self, "host", None) and self.host.poll() is None:
            self.host.send_signal(signal.SIGTERM)
            try:
                self.host.wait(timeout=6)
            except Exception:
                self.host.kill()
                self.host.wait()
        try:
            self.log_file.close()
        except Exception:
            pass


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
        "limit": 30, "dedupe_days": 14, "fold_same_event": False, "realtime_enabled": False,
        "poll_seconds": 3600, "quiet_start": "", "quiet_end": "", "resets_enabled": False,
        "schedule_enabled": False, "hot_topics_enabled": False, "daily_enabled": False,
        "weekly_enabled": False, "monthly_enabled": False, "brief_enabled": False,
        "brief_times": [], "daily_time": "08:20", "weekly_time": "10:40", "monthly_time": "10:50", "hot_topics_time": "21:40",
        "card_enabled": True, "card_max_items": 6, "card_theme": "light", "card_scale": 1.0,
        "daily_max_blocks": 12, "period_max_items": 12, "leaderboard_max_items": 12, "leaderboard_cache_minutes": 30,
        "min_items": 1, "request_timeout_seconds": 15, "summary_max_chars": 90, "show_reason": False, "show_original_link": True,
        "forward_threshold_chars": 500, "forward_node_chars": 300, "send_interval_seconds": 0, "send_interval_max_seconds": 0,
        "realtime_max_age_minutes": 1440, "realtime_max_items": 30, "realtime_max_per_hour": 60,
        "realtime_muted_groups": [], "realtime_muted_private_users": [], "reset_check_minutes": 10, "group_preferences": {},
    }
    cfg.update(over)
    return cfg


def is_plain_text(m):
    c = m.get("content", "") or ""
    s = c.lstrip()
    return "<img" not in c and not s.startswith("<message")


def run_all_checks(h, site, qq_port, wx_port, root):
    # g) manifest 静态自检（先跑，尽早暴露 schema/死键/文案问题）
    mf = json.loads((ROOT / "crates/plugins/ai-news/manifest.json").read_text(encoding="utf-8"))
    ok("g.version_epoch_protocol", bool(re.fullmatch(r"\d+\.\d+\.\d+", mf["version"])) and mf["version_epoch"] == 1 and mf["protocol"] == {"min": 2, "max": 2}, mf["version"])
    mtext = json.dumps(mf, ensure_ascii=False)
    for bad in ("Acumen 2.0", "2.0 迁移包", "兼容 1.x", "1.x 全量键"):
        assert bad not in mtext, f"legacy wording left in manifest: {bad}"
    ok("g.no_legacy_wording", True)
    # 2026-12-23 首轮 schema 审计确认的历史 writeonly 键集（内联常量，不再依赖易失的 $PREFIX/tmp/schema_audit.json）
    old_dead = {
        "resets_enabled", "min_items", "request_timeout_seconds", "summary_max_chars", "show_reason", "show_original_link",
        "daily_max_blocks", "period_max_items", "image_enabled", "image_max_items", "forward_threshold_chars",
        "forward_node_chars", "image_scale", "send_interval_seconds", "send_interval_max_seconds",
        "leaderboard_max_items", "leaderboard_cache_minutes", "realtime_mode", "realtime_interval_seconds",
        "realtime_max_age_minutes", "realtime_max_items", "realtime_max_per_hour", "realtime_quiet_start",
        "realtime_quiet_end", "realtime_muted_groups", "realtime_muted_private_users", "reset_check_minutes",
        "brief_enabled", "brief_times", "daily_enabled", "daily_time", "weekly_enabled", "weekly_time",
        "monthly_enabled", "monthly_time", "hot_topics_enabled", "hot_topics_time", "group_preferences",
    }
    removed_aliases = {"image_enabled", "image_max_items", "image_scale", "realtime_mode", "realtime_interval_seconds", "realtime_quiet_start", "realtime_quiet_end"}
    mkeys = {f["key"] for f in mf["config"]}
    ok("g.duplicate_keys_removed", removed_aliases.isdisjoint(mkeys) and len(mf["config"]) == len(mkeys), sorted(removed_aliases & mkeys))
    remaining_old_dead = old_dead - removed_aliases
    ok("g.all_remaining_audit_keys_present", remaining_old_dead.issubset(mkeys), sorted(remaining_old_dead - mkeys))
    src_all = ""
    for rs in sorted((ROOT / "crates/plugins/ai-news/src").glob("*.rs")):
        src_all += "\n" + rs.read_text(encoding="utf-8")
    unread = []
    for f in mf["config"]:
        k = f["key"]
        patterns = [
            rf'cfg\.\w+\(\s*"{re.escape(k)}"',
            rf'cfg\.\w+\(\s*cfg,\s*"{re.escape(k)}"',
            rf'cfg_\w+\(\s*cfg,\s*"{re.escape(k)}"',
            rf'\.get\(\s*"{re.escape(k)}"',
        ]
        if not any(re.search(p, src_all) for p in patterns):
            unread.append(k)
    ok("g.no_writeonly_config_in_source", not unread, {"unread": unread})
    label_bad = [f["key"] for f in mf["config"] if not f.get("label") or f["label"] == f["key"] or re.match(r"^[a-z0-9_]+$", f["label"]) or not f.get("section")]
    ok("g.labels_and_sections_chinese", not label_bad, label_bad)
    enum_bad = [f["key"] for f in mf["config"] if f["kind"] == "enum" and (not f.get("choice_labels") or set(f.get("choice_labels", {})) != set(f.get("choices", [])))]
    ok("g.enum_choice_labels_complete", not enum_bad, enum_bad)
    cmd_names = {c["name"] for c in mf["commands"]}
    expected_cmds = {"ai资讯", "ai搜索", "ai热点", "ai日报", "ai周报", "ai月报", "ai模型榜", "ai价格榜", "ai重置", "ai推送", "ai实时", "ai分类", "ai静默"}
    ok("g.13_commands_complete_metadata", cmd_names == expected_cmds and all(2 <= len(c.get("examples", [])) <= 4 and all(x.startswith("!") for x in c["examples"]) and c.get("detail") and c.get("args") and c.get("note") for c in mf["commands"]), sorted(expected_cmds - cmd_names))
    panels = {p["id"]: p for p in mf["panels"]}
    acts = {a["id"]: a for a in panels["news_console"]["actions"]}
    ok("g.panel_actions_and_confirm", {"poll_now", "digest_now", "reset_seen", "run_slot_now"}.issubset(acts.keys()) and all(acts[a].get("confirm") for a in ("poll_now", "digest_now", "run_slot_now", "reset_seen")))
    code_no_confirm, _ = h.action("poll_now", {}, include_confirm=False)
    ok("g.panel_confirm_enforced_http409", code_no_confirm == 409, code_no_confirm)

    G1 = "94100001"
    G2 = "94100002"
    G3 = "94100003"
    G4 = "94100004"
    G5 = "94100005"

    # ---- a) aihot_enabled 显式 false + groups 存在（非空与空） ----
    h.clear_mock(qq_port)
    h.clear_mock(wx_port)
    hm = bj_hm()
    hm2 = bj_hm(30)
    for glist in ([G1], []):
        h.clear_mock(qq_port)
        h.configure(base_config(site, aihot_enabled=False, groups=glist, targets=[f"red:group:{G1}"],
                                schedule_enabled=True, realtime_enabled=True, daily_enabled=True, daily_time=hm,
                                hot_topics_enabled=True, hot_topics_time=hm, brief_enabled=True, brief_times=[hm2],
                                resets_enabled=True))
        SITE["items"] = [make_item(i, "off-a", 80) for i in range(1, 5)]
        h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news'")
        for c in ("!ai日报", "!ai资讯", "!ai模型榜"):
            h.mock_event(qq_port, G1, c)
        time.sleep(5)
        msgs = h.outbox(qq_port, G1)
        notices = [m for m in msgs if "AIHOT 未启用" in m.get("content", "")]
        ok(f"a.aihot_disabled_no_push_groups={len(glist)}", len(msgs) == 3 and len(notices) == 3 and all("<img" not in m["content"] for m in msgs), [(len(msgs), m.get("content", "")[:60]) for m in msgs[:6]])
    # 面板 run_slot_now 在 aihot_enabled=false 时也不发
    code, data = h.action("run_slot_now", {"slot": "daily"})
    ok("a.run_slot_now_blocked_when_aihot_off", code == 200 and data.get("result", {}).get("ok") is False and data.get("result", {}).get("sent") == 0 and len(h.outbox(qq_port, G1)) == 3, (code, data))

    # custom_targets KV 一次性无损迁移到 config.toml targets（重启 worker 触发 on_init）
    h.configure(base_config(site, aihot_enabled=False, targets=["red:group:94100099"], groups=[]))
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=8)
    con.execute("INSERT INTO kv(feature, plugin_id, key, value, updated_at) VALUES('ai_news','ai_news','custom_targets',?,? ) ON CONFLICT(feature, key) DO UPDATE SET value=excluded.value",
                (json.dumps(["wechat:private:wxid_migrate1", "red:group:94100088"]), int(time.time())))
    con.commit()
    con.close()
    h.api("/api/plugins/ai_news/enable", {"enabled": False})
    h.api("/api/plugins/ai_news/enable", {"enabled": True})
    migrated_ok = wait_until(lambda: (h.rows("SELECT COUNT(*) FROM kv WHERE feature='ai_news' AND key='custom_targets'")[0][0] == 0) and "wechat:private:wxid_migrate1" in (root / "config.toml").read_text(encoding="utf-8") and "red:group:94100088" in (root / "config.toml").read_text(encoding="utf-8") and "red:group:94100099" in (root / "config.toml").read_text(encoding="utf-8"), 30)
    ok("c.custom_targets_migrated_to_config_lossless", bool(migrated_ok), (root / "config.toml").read_text(encoding="utf-8")[-600:])

    # ---- f) 显式 wechat 目标走微信私聊，不落 QQ（插件不做平台形状猜测） ----
    h.clear_mock(qq_port)
    h.clear_mock(wx_port)
    h.action("reset_seen")
    h.configure(base_config(site, platform="red", targets=["wechat:private:wxid_abc123"], realtime_enabled=True, card_enabled=True))
    SITE["items"] = [make_item(1, "wxroute", 80), make_item(2, "wxroute", 80)]
    code, data = h.action("poll_now", {})
    wx_msgs = wait_until(lambda: h.outbox(wx_port, "wxid_abc123") or None, 20)
    ok("f.explicit_wx_target_routes_wechat_private", code == 200 and data.get("result", {}).get("ok") and wx_msgs and len(wx_msgs) == 1 and wx_msgs[0].get("channel_id") == "wxid_abc123" and (wx_msgs[0].get("channel") or {}).get("type") == 1 and wx_msgs[0].get("group_id") is None and "<img" in wx_msgs[0].get("content", ""), (data, wx_msgs[:1]))
    ok("f.wx_id_never_sent_to_qq", h.all_outbox(qq_port) == [], h.all_outbox(qq_port))

    # 目标单源化：ai推送 添加 写 config.toml；之后 WebUI configure targets 不被 KV 盖掉
    h.mock_event(qq_port, G3, "!ai推送 添加 wechat:private:wxid_added777")
    time.sleep(1.5)
    # 注意：ai推送 添加 回复发到当前会话 G3（QQ 群）；config.toml targets 应已包含微信私聊
    cfg_toml = (root / "config.toml").read_text(encoding="utf-8")
    ok("f.ai_push_add_writes_config_targets", "wechat:private:wxid_added777" in cfg_toml, cfg_toml[-500:])
    h.configure(base_config(site, platform="red", targets=["wechat:private:wxid_abc123", "wechat:private:wxid_added777"], realtime_enabled=False, card_enabled=True))
    h.action("reset_seen")
    SITE["items"] = [make_item(9, "wxadd", 80)]
    h.action("poll_now", {})
    wx_added = wait_until(lambda: h.outbox(wx_port, "wxid_added777") or None, 20)
    ok("f.ai_push_add_target_receives", bool(wx_added) and wx_added[-1].get("channel_id") == "wxid_added777", wx_added)
    # 模拟 WebUI 直接保存 targets：旧 custom_targets 不再盖回
    h.configure(base_config(site, targets=["wechat:private:wxid_abc123"], realtime_enabled=True, card_enabled=True))
    view = h.api("/api/plugins/ai_news/panel/news_console")[1].get("data", {})
    ok("f.webui_targets_not_overridden_by_kv", view.get("targets") == ["wechat:private:wxid_abc123"], view.get("targets"))

    # ---- c) 手动各场景出卡片图 + 自然分页不丢条目 + 引用提取（e） ----
    h.clear_mock(qq_port)
    h.clear_mock(wx_port)
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G1}"], card_max_items=4, card_enabled=True,
                            daily_max_blocks=12, period_max_items=10, leaderboard_max_items=14,
                            summary_max_chars=90, show_reason=True, show_original_link=True))
    SITE["items"] = [make_item(i, "pag", 120, with_reason=True) for i in range(1, 14)]
    h.mock_event(qq_port, G1, "!ai资讯")
    imgs = wait_until(lambda: (lambda ms: ms if len(ms) == 4 else None)([m for m in h.outbox(qq_port, G1) if "<img" in m.get("content", "")]), 60)
    ok("c.ai_items_paginates_13_into_4_pages", bool(imgs) and len(imgs) == 4, len(imgs) if imgs else 0)
    msgs_after_items = h.outbox(qq_port, G1)
    ok("c.ai_items_no_accompanying_text", len(msgs_after_items) == 4 and all("<img" in m.get("content", "") for m in msgs_after_items), [m.get("content", "")[:50] for m in msgs_after_items])
    # 卡片 KV 登记：全局 no 1..13，分页角标 page/pages，序号 10 指向 pag-10
    cards_kv = h.kv_json("cards", {})
    entry_p3 = next((v for v in cards_kv.values() if v.get("message_id") == imgs[2].get("id")), None)
    ok("e.cards_kv_namespace_and_global_no", bool(entry_p3) and entry_p3.get("page") == 3 and entry_p3.get("pages") == 4 and [it.get("no") for it in entry_p3.get("items", [])] == [9, 10, 11, 12] and entry_p3.get("channel_id") == G1, entry_p3)
    # PNG 文件有效
    pngs = sorted((root / "data/plugins/ai_news/out/cards").glob("card-*.png"), key=lambda p: p.stat().st_mtime)
    from PIL import Image
    valid_png = len(pngs) >= 4
    for p in pngs[-4:]:
        with Image.open(p) as im:
            if im.format != "PNG" or im.size[0] != 608 or p.stat().st_size < 5000:
                valid_png = False
    ok("c.pag_png_bytes_valid", valid_png, [p.name for p in pngs[-4:]])

    before_q = len(h.outbox(qq_port, G1))
    h.mock_event(qq_port, G1, "10", content=f'<quote id="{imgs[2]["id"]}"/><text>10</text>')
    got10 = wait_until(lambda: next((m for m in h.outbox(qq_port, G1)[before_q:] if "aihot.example/items/pag-10" in m.get("content", "")), None), 10)
    ok("e.reply_10_on_page3_gets_item_10", bool(got10) and got10["content"].count("https://aihot.example/items/") == 1, got10)

    before_0 = len(h.outbox(qq_port, G1))
    h.mock_event(qq_port, G1, "0", content=f'<quote id="{imgs[1]["id"]}"/><text>0</text>')
    wait_until(lambda: "pag-13" in " ".join(m.get("content", "") for m in h.outbox(qq_port, G1)[before_0:]), 10)
    joined0 = "\n".join(m.get("content", "") for m in h.outbox(qq_port, G1)[before_0:])
    ok("e.reply_0_gets_all_links_across_pages", all(f"https://aihot.example/items/pag-{i}\n" in joined0 or f"https://aihot.example/items/pag-{i} " in joined0 or joined0.rstrip().endswith(f"https://aihot.example/items/pag-{i}") for i in range(1, 14)), joined0[-200:])
    ok("e.extracted_original_link_respects_show_original", "https://orig.example/pag-10" in got10["content"] if got10 else False, got10)

    before_noncard = len(h.outbox(qq_port, G1))
    h.mock_event(qq_port, G1, "6", content='<quote id="normal-group-msg-12345"/><text>6</text>')
    time.sleep(1.0)
    ok("e.non_card_numeric_completely_silent", len(h.outbox(qq_port, G1)) == before_noncard, h.outbox(qq_port, G1)[before_noncard:])

    # show_original_link=false 时提取不带第三方原文
    h.configure(base_config(site, targets=[f"red:group:{G1}"], show_original_link=False))
    before_orig = len(h.outbox(qq_port, G1))
    h.mock_event(qq_port, G1, "9", content=f'<quote id="{imgs[0]["id"]}"/><text>9</text>')
    got9_no_orig = wait_until(lambda: next((m for m in h.outbox(qq_port, G1)[before_orig:] if "pag-9" in m.get("content", "")), None), 10)
    ok("c.show_original_link_false_hides_original", bool(got9_no_orig) and "orig.example" not in got9_no_orig["content"] and "aihot.example/items/pag-9" in got9_no_orig["content"], got9_no_orig)
    h.configure(base_config(site, targets=[f"red:group:{G1}"], card_max_items=4, card_enabled=True, show_reason=True))

    # 手动日报/周报/月报/热点/热点详情/模型榜/价格榜/重置
    h.clear_mock(qq_port)
    def expect_cards(cmd, expected_n, timeout=60):
        before = len(h.outbox(qq_port, G1))
        h.mock_event(qq_port, G1, cmd)
        got = wait_until(lambda: (lambda ms: ms if len(ms) >= expected_n else None)(h.outbox(qq_port, G1)[before:]), timeout)
        new_msgs = h.outbox(qq_port, G1)[before:]
        non_img = [m for m in new_msgs if "<img" not in m.get("content", "")]
        ok(f"c.manual_{cmd}_cards_only", bool(got) and len(new_msgs) == expected_n and not non_img,
           {"imgs": sum(1 for m in new_msgs if "<img" in m.get("content", "")), "texts": [m.get("content", "")[:50] for m in non_img]})

    # 日报 budget 12 / 每页 4 -> 3 页；周月报 budget 10 / 每页 4 -> 3 页；热点 10 / 每页 4 -> 3 页
    expect_cards("!ai日报", 3)
    expect_cards("!ai周报", 3)
    expect_cards("!ai月报", 3)
    expect_cards("!ai热点", 3)

    # 热点详情卡
    expect_cards("!ai热点 1", 1, 40)

    # 模型榜 + 缓存命中 + 改缓存配置生效
    h.configure(base_config(site, targets=[f"red:group:{G1}"], card_max_items=4, leaderboard_max_items=14, leaderboard_cache_minutes=30))
    hits_before = SITE["board_hits"].get("/leaderboard.md", 0)
    for _ in range(2):
        before = len(h.outbox(qq_port, G1))
        h.mock_event(qq_port, G1, "!ai模型榜")
        got = wait_until(lambda: next((m for m in h.outbox(qq_port, G1)[before:] if "<img" in m.get("content", "")), None), 40)
        ok("c.model_board_card_sent", bool(got) and len(h.outbox(qq_port, G1)) - before == 1, h.outbox(qq_port, G1)[before:])
    hits_after_two = SITE["board_hits"].get("/leaderboard.md", 0)
    ok("c.leaderboard_cache_minutes_avoids_refetch", hits_after_two - hits_before == 1, {"before": hits_before, "after": hits_after_two})

    h.configure(base_config(site, targets=[f"red:group:{G1}"], card_max_items=4, leaderboard_max_items=14, leaderboard_cache_minutes=0))
    before = len(h.outbox(qq_port, G1))
    h.mock_event(qq_port, G1, "!ai模型榜")
    got = wait_until(lambda: next((m for m in h.outbox(qq_port, G1)[before:] if "<img" in m.get("content", "")), None), 40)
    ok("c.leaderboard_cache_zero_refetches", bool(got) and SITE["board_hits"].get("/leaderboard.md", 0) == hits_after_two + 1, SITE["board_hits"])

    # 榜单 KV 序号齐全且 link 为模型链接
    cards_kv = h.kv_json("cards", {})
    board_entries = [v for v in cards_kv.values() if "模型榜" in str(v.get("title", ""))]
    ok("c.board_card_remembered_for_links", bool(board_entries) and any(len(v.get("items", [])) == 14 for v in board_entries), [(v.get("title"), len(v.get("items", []))) for v in board_entries[-2:]])

    # 价格榜 / 价格分类榜 / 重置
    expect_cards("!ai价格榜", 1)
    expect_cards("!ai价格榜 编程", 1)
    expect_cards("!ai重置", 2)
    expect_cards("!ai重置 Codex", 1)
    reset_doc_pngs = sorted((root / "data/plugins/ai_news/out/cards").glob("doc-*.png"), key=lambda p: p.stat().st_mtime)
    with Image.open(reset_doc_pngs[-1]) as im:
        ok("c.reset_card_png_valid", im.format == "PNG" and im.size[0] == 608 and im.size[1] > 500 and reset_doc_pngs[-1].stat().st_size > 5000, im.size)

    # 请求超时配置 request_timeout_seconds 真实生效：慢接口 4s，超时设 1s 应快速返回失败提示
    h.configure(base_config(site, targets=[f"red:group:{G1}"], request_timeout_seconds=1, card_max_items=4))
    # 让搜索命中一个慢路径：搜索接口同为 /api/v1/items，这里直接验证慢 RSS/请求超时改用慢 feed 测试更直接
    # 用 /slow.json 作为 RSS feed，request_timeout_seconds=1，应 ~1s 超时并在 panel 回包里报失败而不是等满 4s 返回 200
    h.configure(base_config(site, feeds=[f"{site}/slow.json"], interval_seconds=3600, request_timeout_seconds=1, card_enabled=True, targets=[f"red:group:{G1}"]))
    t0 = time.time()
    code, data = h.action("digest_now", {})
    dt = time.time() - t0
    res = data.get("result", {})
    ok("c.request_timeout_seconds_enforced", dt < 3.8 and isinstance(res, dict), {"elapsed_s": round(dt, 2), "result": res})

    # ---- b) 定时 slot 出图：slots-cron 与 realtime_enabled/poll_seconds 解耦 + RSS 定时 digest ----
    h.clear_mock(qq_port)
    h.action("reset_seen")
    hm_now = bj_hm(-5)  # 当前这一分钟（到点后 2 分钟内均触发）
    h.configure(base_config(site, targets=[f"red:group:{G2}"], realtime_enabled=False, poll_seconds=3600,
                            schedule_enabled=True, daily_enabled=True, daily_time=hm_now,
                            weekly_enabled=False, monthly_enabled=False, hot_topics_enabled=True, hot_topics_time=hm_now,
                            brief_enabled=True, brief_times=[hm_now], card_enabled=True, card_max_items=6,
                            max_items=5, daily_max_blocks=12, send_interval_seconds=0, send_interval_max_seconds=0))
    SITE["items"] = [make_item(i, "slotbrief", 100) for i in range(1, 9)]
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:slots-%'")
    def slots_all_done():
        rows_kv = h.rows("SELECT key FROM kv WHERE feature='ai_news' AND key LIKE 'slot:%'")
        ks = " ".join(r[0] for r in rows_kv)
        return all(s in ks for s in (":daily:", ":hot:", "brief-")) and len([m for m in h.outbox(qq_port, G2) if "<img" in m.get("content", "")]) >= 4
    ok("b.slots_cron_all_three_slots_completed", bool(wait_until(slots_all_done, 90)), [r[0] for r in h.rows("SELECT key FROM kv WHERE feature='ai_news' AND key LIKE 'slot:%'")])
    got_cards = [m for m in h.outbox(qq_port, G2) if "<img" in m.get("content", "")]
    slot_msgs = h.outbox(qq_port, G2)
    slot_texts = [m for m in slot_msgs if is_plain_text(m)]
    ok("b.slots_cron_cards_despite_realtime_off", bool(got_cards) and len(got_cards) >= 4 and all(m.get("group_id") == G2 and (m.get("channel") or {}).get("type") == 0 for m in slot_msgs if "<img" in m["content"]), {"imgs": len(got_cards or []), "all": len(slot_msgs)})
    ok("b.slots_cron_no_long_text_wall", not slot_texts and all(len(m.get("content", "")) <= 3800 for m in slot_msgs if is_plain_text(m)), [m.get("content", "")[:60] for m in slot_texts])
    # KV slot_done 精确去重键（slot 名 + 日期）存在
    today_bj = datetime.datetime.now(datetime.timezone(datetime.timedelta(hours=8))).strftime("%Y-%m-%d")
    rows = h.rows("SELECT key FROM kv WHERE feature='ai_news' AND key LIKE 'slot:%'", ())
    keys_str = " ".join(r[0] for r in rows)
    ok("b.slots_kv_dedupe_keys_per_slot_date", all(s in keys_str for s in (":daily:", ":hot:")) and "brief-" in keys_str and today_bj in keys_str, [r[0] for r in rows][-10:])

    # 立即重复触发今日已完成档不重发（slot_done 生效）
    before_repeat = len(h.outbox(qq_port, G2))
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:slots-%'")
    time.sleep(6)
    ok("b.slots_slot_done_prevents_duplicate", len(h.outbox(qq_port, G2)) == before_repeat, (before_repeat, len(h.outbox(qq_port, G2))))

    # run_slot_now 触发 weekly/monthly/brief（强制档，即使子开关关闭也可手动触发）
    h.configure(base_config(site, targets=[f"red:group:{G2}"], card_enabled=True, card_max_items=4))
    for slot_name in ("weekly", "monthly", "brief"):
        h.clear_mock(qq_port)
        code, data = h.action("run_slot_now", {"slot": slot_name, "target": f"red:group:{G3}"})
        res = data.get("result", {}) if isinstance(data, dict) else {}
        new_msgs = wait_until(lambda: (lambda ms: ms if ms else None)(h.outbox(qq_port, G3)), 50) or h.outbox(qq_port, G3)
        non_img = [m for m in new_msgs if is_plain_text(m)]
        ok(f"b.run_slot_now_{slot_name}_cards", code == 200 and res.get("ok") and res.get("sent", 0) > 0 and len(non_img) == 0 and len(h.outbox(qq_port, G3)) >= 1 and all(m.get("channel_id") == G3 and (m.get("channel") or {}).get("type") == 0 for m in h.outbox(qq_port, G3)), (res, [m.get("content", "")[:40] for m in non_img]))

    # RSS 定时 digest 走卡片图（feeds 非空）且二次触发去重不再发
    h.clear_mock(qq_port)
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G2}"], feeds=[f"{site}/rss.xml"], interval_seconds=3600, card_enabled=True, max_items=4))
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:digest-%'")
    rss_imgs = wait_until(lambda: next((m for m in h.outbox(qq_port, G2) if "<img" in m.get("content", "")), None), 40)
    ok("b.rss_scheduled_digest_sends_card", bool(rss_imgs) and rss_imgs.get("group_id") == G2 and not [m for m in h.outbox(qq_port, G2) if is_plain_text(m)], h.outbox(qq_port, G2))
    before_rss2 = len(h.outbox(qq_port, G2))
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id LIKE 'ai_news:digest-%'")
    time.sleep(4)
    ok("b.rss_scheduled_dedupes_second_run", len(h.outbox(qq_port, G2)) == before_rss2, (before_rss2, len(h.outbox(qq_port, G2))))

    # digest_now 无 feeds 且 card_enabled=true 也出卡片图
    h.clear_mock(qq_port)
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G2}"], feeds=[], card_enabled=True, card_max_items=6))
    SITE["items"] = [make_item(i, "dgcard", 90) for i in range(1, 4)]
    code, data = h.action("digest_now", {})
    dg_imgs = wait_until(lambda: next((m for m in h.outbox(qq_port, G2) if "<img" in m.get("content", "")), None), 40)
    ok("b.digest_now_no_feeds_sends_card", code == 200 and data.get("result", {}).get("ok") and bool(dg_imgs) and len(h.outbox(qq_port, G2)) == 1, (data, h.outbox(qq_port, G2)))

    # ---- 实时通用配置生效：min_items / 保鲜期 / max_items / 每小时上限 / 免打扰 / group_preferences ----
    h.clear_mock(qq_port)
    h.action("reset_seen")
    h.rows("DELETE FROM kv WHERE feature='ai_news' AND key LIKE 'rt_hour:%'")
    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, min_items=4, forward_threshold_chars=20000))
    SITE["items"] = [make_item(i, "minit", 40) for i in range(1, 4)]
    _, d = h.action("poll_now", {})
    ok("c.min_items_blocks_small_batch", d.get("result", {}).get("new_items") == 0 and len(h.outbox(qq_port, G1)) == 0, d)

    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, min_items=2, realtime_max_age_minutes=10))
    old_items = [make_item(11, "oldit", 40, published=iso_hours_ago(3)), make_item(12, "oldit", 40, published=iso_hours_ago(2))]
    no_ts_item = {"id": "nots-1", "title": "无发布时间条目也保留", "summary": "没有时间戳", "links": {"aihot": "https://aihot.example/items/nots-1"}, "source": {"name": "s"}}
    fresh_a = make_item(21, "freshit", 40)
    fresh_b = make_item(22, "freshit", 40)
    SITE["items"] = old_items + [no_ts_item, fresh_a, fresh_b]
    h.action("reset_seen")
    _, d = h.action("poll_now", {})
    texts = "".join(m.get("content", "") for m in h.outbox(qq_port, G1))
    ok("c.realtime_max_age_minutes_and_zero_ts", d.get("result", {}).get("new_items") == 3 and "oldit-11" not in texts and "无发布时间条目也保留" in texts, (d, texts[:200]))

    # realtime_max_items 单轮截断与下一轮继续
    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, min_items=1, realtime_max_items=2, realtime_max_age_minutes=1440, forward_threshold_chars=20000))
    h.action("reset_seen")
    SITE["items"] = [make_item(i, "rmax", 40) for i in range(1, 7)]
    _, d1 = h.action("poll_now", {})
    _, d2 = h.action("poll_now", {})
    ok("c.realtime_max_items_limits_per_round", d1.get("result", {}).get("new_items") == 2 and d2.get("result", {}).get("new_items") == 2, (d1, d2))

    # 每小时上限 realtime_max_per_hour
    h.rows("DELETE FROM kv WHERE feature='ai_news' AND key LIKE 'rt_hour:%'")
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, min_items=1, realtime_max_items=10, realtime_max_per_hour=3, forward_threshold_chars=20000))
    SITE["items"] = [make_item(i, "hourcap", 40) for i in range(1, 6)]
    _, h1 = h.action("poll_now", {})
    _, h2 = h.action("poll_now", {})
    ok("c.realtime_max_per_hour_cap", h1.get("result", {}).get("new_items") == 3 and h2.get("result", {}).get("new_items") == 0, (h1, h2))

    # 实时免打扰群 + group_preferences（含优先级 KV prefs > group_preferences）
    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, realtime_muted_groups=[G1], forward_threshold_chars=20000))
    h.action("reset_seen")
    SITE["items"] = [make_item(1, "mute", 40)]
    _, dm = h.action("poll_now", {})
    ok("c.realtime_muted_groups_skips", dm.get("result", {}).get("new_items") == 0, dm)

    gp_key = f"red:group:{G1}"
    SITE["item_queries"].clear()
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, forward_threshold_chars=20000,
                            group_preferences={gp_key: {"realtime": False, "mode": "selected", "category": "模型"}}))
    _, gp1 = h.action("poll_now", {})
    h.configure(base_config(site, targets=[f"red:group:{G1}"], realtime_enabled=True, card_enabled=False, forward_threshold_chars=20000,
                            group_preferences={gp_key: {"realtime": True, "mode": "selected", "category": "模型"}}))
    _, gp2 = h.action("poll_now", {})
    q1 = SITE["item_queries"][-1] if SITE["item_queries"] else {}
    h.mock_event(qq_port, G1, "!ai实时 模式 全部")
    time.sleep(0.8)
    h.action("reset_seen")
    _, gp3 = h.action("poll_now", {})
    q2 = SITE["item_queries"][-1] if SITE["item_queries"] else {}
    ok("c.group_preferences_read_and_priority", gp1.get("result", {}).get("new_items") == 0 and q1.get("category") == "ai-models" and q1.get("mode") == "selected" and q2.get("mode") == "all", {"gp1": gp1.get("result"), "q1": q1, "q2_mode": q2.get("mode")})

    # summary_max_chars 与 show_reason 已在上文 show_reason=True 卡片渲染走过，再验证 summary_max_chars 影响兜底文本
    h.configure(base_config(site, targets=[f"red:group:{G1}"], card_enabled=False, summary_max_chars=20, forward_threshold_chars=20000, show_original_link=False))
    h.action("reset_seen")
    SITE["items"] = [make_item(77, "sumshort", 300)]
    h.action("poll_now", {})
    sum_msg = h.outbox(qq_port, G1)[-1]
    ok("c.summary_max_chars_truncates_fallback", "…" in sum_msg.get("content", "") and "sumshort-77 摘要" in sum_msg["content"] and "orig.example" not in sum_msg["content"], sum_msg.get("content"))

    # ---- 额度重置自动轮询：resets-tick、基线不刷历史、新事件提醒卡片、静默顺延补发 ----
    h.clear_mock(qq_port)
    h.action("reset_seen")
    SITE["extra_resets"] = {}
    h.rows("DELETE FROM kv WHERE feature='ai_news' AND (key LIKE 'reset_ledger:%' OR key='reset_pending')")
    h.configure(base_config(site, targets=[f"red:group:{G4}"], resets_enabled=True, aihot_enabled=True, reset_check_minutes=10, card_enabled=True, card_max_items=6))
    # 确认 resets-tick 已注册且周期 = 10 分钟
    t_rows = wait_until(lambda: (lambda r: r if len(r) == 1 else None)(h.rows("SELECT id FROM tasks WHERE feature='ai_news' AND id='ai_news:resets-tick'")), 20) or []
    ok("c.resets_tick_schedule_registered", len(t_rows) == 1 and "ai_news:resets-tick" in [r[0] for r in t_rows], t_rows)
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id='ai_news:resets-tick'")
    ok("c.resets_baseline_recorded_silently", wait_until(lambda: h.kv_json("reset_ledger:codex", {}).get("initialized") is True and h.kv_json("reset_ledger:minimax", {}).get("initialized") is True, 30) and len(h.outbox(qq_port, G4)) == 0, h.outbox(qq_port, G4))

    # 新增 Claude 确认事件 -> 下轮推送提醒卡片
    SITE["extra_resets"]["claude"] = [{
        "id": "claude-new-101", "type": "direct_reset", "label": "额度重置", "displayLabel": "额度重置",
        "status": "confirmed", "presentation": {"status": "confirmed", "productsZh": "Claude"},
        "title": "Claude 全员额度重置完成", "schedule": {"label": "北京时间今日 18:00 前"},
        "createdAt": iso_now(), "updatedAt": iso_now(), "url": "https://aihot.example/claude-reset#new101",
        "posts": [{"id": "pnew", "publishedAt": iso_now(), "text": "Claude 额度已完成全员重置，可直接使用。", "url": "https://x.example/new101"}],
    }]
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id='ai_news:resets-tick'")
    rem_cards = wait_until(lambda: [m for m in h.outbox(qq_port, G4) if "<img" in m.get("content", "")] or None, 30)
    ok("c.new_reset_event_sends_reminder_card", bool(rem_cards) and len(rem_cards) == 1 and not [m for m in h.outbox(qq_port, G4) if is_plain_text(m)], h.outbox(qq_port, G4))
    # 再次触发不重复提醒
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id='ai_news:resets-tick'")
    time.sleep(4)
    ok("c.reset_reminder_dedupes_same_event", len(h.outbox(qq_port, G4)) == 1, len(h.outbox(qq_port, G4)))

    # 静默期内顺延（入 reset_pending 不发），静默结束后补发
    q_start = bj_hm(-600)
    q_end = bj_hm(1800)
    h.configure(base_config(site, targets=[f"red:group:{G4}"], resets_enabled=True, reset_check_minutes=10, quiet_start=q_start, quiet_end=q_end, card_enabled=True))
    SITE["extra_resets"]["codex"] = [{
        "id": "codex-new-202", "type": "direct_reset", "label": "额度重置", "displayLabel": "额度重置",
        "status": "confirmed", "presentation": {"status": "confirmed", "productsZh": "Codex"},
        "title": "Codex 新一轮额度重置确认", "schedule": {"label": "已生效"},
        "createdAt": iso_now(), "updatedAt": iso_now(), "url": "https://aihot.example/codex-reset#new202",
        "posts": [{"id": "p202", "publishedAt": iso_now(), "text": "Codex 重置已生效。", "url": "https://x.example/new202"}],
    }]
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id='ai_news:resets-tick'")
    ok("c.reset_queued_during_quiet", wait_until(lambda: any("codex-new-202" in str(v) for v in (h.kv_json("reset_pending", {}) or {}).values()), 30) and len(h.outbox(qq_port, G4)) == 1, h.kv_json("reset_pending", {}))
    # 把当前时间调出静默（改 quiet_start/quiet_end 为空模拟静默结束）
    h.configure(base_config(site, targets=[f"red:group:{G4}"], resets_enabled=True, reset_check_minutes=10, quiet_start="", quiet_end="", card_enabled=True))
    h.rows("UPDATE tasks SET next_run = 1 WHERE feature='ai_news' AND id='ai_news:resets-tick'")
    ok("c.reset_pending_delivered_after_quiet", bool(wait_until(lambda: len(h.outbox(qq_port, G4)) >= 2 and not (h.kv_json("reset_pending", {}) or {}), 30)), (h.outbox(qq_port, G4), h.kv_json("reset_pending", {})))
    SITE["extra_resets"] = {}

    # ---- d) 兜底不发文字墙：合并转发 / 分段要点 / 卡片发送失败兜底 ----
    h.clear_mock(qq_port)
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G5}"], card_enabled=False, forward_threshold_chars=600, forward_node_chars=350, summary_max_chars=160, max_items=20, limit=30))
    SITE["items"] = [make_item(i, "fwlong", 200) for i in range(1, 21)]
    h.mock_event(qq_port, G5, "!ai资讯")
    fwd_msg = wait_until(lambda: next((m for m in h.outbox(qq_port, G5) if "forward='true'" in m.get("content", "") or "<message forward" in m.get("content", "")), None), 30)
    ok("d.over_threshold_uses_forward_xml", bool(fwd_msg) and "<author" in fwd_msg["content"] and "01." in fwd_msg["content"] and "20." in fwd_msg["content"], (fwd_msg or {}).get("content", "")[:200])
    ok("d.forward_xml_under_20k", bool(fwd_msg) and len(fwd_msg["content"]) <= 20000, len(fwd_msg["content"]) if fwd_msg else 0)

    # forward_threshold_chars=0 强制分段文本，每条 ≤ 3800（实际 ≤3000）且不丢首尾链接
    h.clear_mock(qq_port)
    h.configure(base_config(site, targets=[f"red:group:{G5}"], card_enabled=False, forward_threshold_chars=0, forward_node_chars=200, summary_max_chars=280, limit=30))
    SITE["items"] = [make_item(i, "seg", 320) for i in range(1, 31)]
    h.mock_event(qq_port, G5, "!ai资讯")
    segs = wait_until(lambda: (lambda ms: ms if len(ms) >= 2 else None)([m for m in h.outbox(qq_port, G5) if is_plain_text(m)]), 30)
    all_seg_text = "\n".join(m.get("content", "") for m in (segs or []))
    ok("d.segmented_fallback_each_le_3800", bool(segs) and all(len(m["content"]) <= 3800 and len(m["content"]) <= 3050 for m in segs) and all("forward" not in m["content"][:30] for m in segs), [len(m["content"]) for m in (segs or [])])
    ok("d.segmented_fallback_no_item_lost", "seg-1" in all_seg_text and "seg-30" in all_seg_text and "https://aihot.example/items/seg-30" in all_seg_text, len(all_seg_text))

    # card_enabled=true 但图片发送被服务端拒绝（bad_request fault=1）-> 自动走文本兜底并成功
    h.clear_mock(qq_port)
    h.action("reset_seen")
    h.configure(base_config(site, targets=[f"red:group:{G5}"], card_enabled=True, forward_threshold_chars=20000, summary_max_chars=60))
    SITE["items"] = [make_item(i, "cardfail", 60) for i in range(1, 4)]
    h.fault(qq_port, "bad_request", 1)
    code, data = h.action("poll_now", {})
    fb_msgs = wait_until(lambda: [m for m in h.outbox(qq_port, G5) if is_plain_text(m)] or None, 15) or []
    ok("d.card_send_failure_falls_back_cleanly", bool(fb_msgs) and len(fb_msgs) <= 2 and all(len(m["content"]) < 3800 for m in fb_msgs) and "CARDFAIL-1" in fb_msgs[0]["content"], (data, [m.get("content", "")[:80] for m in fb_msgs]))
    h.fault(qq_port, "", 0)

    # 全局纯文本墙检查与 PNG 目录保留上限（≤20 个）
    all_qq = h.all_outbox(qq_port) + h.all_outbox(wx_port)
    long_plain = [len(m.get("content", "")) for m in all_qq if is_plain_text(m) and len(m.get("content", "")) > 3800]
    ok("d.no_long_plain_text_anywhere", not long_plain, long_plain)
    remaining_pngs = list((root / "data/plugins/ai_news/out/cards").glob("*.png"))
    ok("g.card_png_files_capped_at_20", 0 < len(remaining_pngs) <= 20, len(remaining_pngs))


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
    start_mock(qq_port, "red", "satori-qq", "bot-qq", "mock-qq.log")
    start_mock(wx_port, "wechat", "satori-wx", "bot-wx", "mock-wx.log")
    root = WORK / "root"
    mf = json.loads((ROOT / "crates/plugins/ai-news/manifest.json").read_text(encoding="utf-8"))
    mf["platform"] = host_platform()
    CONFIRMS.update({a["id"]: a.get("confirm", "") for p in mf.get("panels", []) for a in p.get("actions", [])})
    staged = WORK / "ai-news.staged.json"
    staged.write_text(json.dumps(mf, ensure_ascii=False, indent=2), encoding="utf-8")
    apkg = WORK / "ai_news.apkg"
    exe = "acumen-ai-news"
    subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(staged), "--binary", str(BIN / exe), "--out", str(apkg)],
                   cwd=ROOT, check=True, capture_output=True)
    res = subprocess.run([str(BIN / "acumen"), "install", str(apkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True, text=True)
    installed = json.loads(res.stdout)
    ok("install.ai_news_manifest_version", installed.get("changed") and installed.get("version") == mf["version"], installed)
    cfg_path = root / "config.toml"
    cfg_path.parent.mkdir(parents=True, exist_ok=True)
    cfg_path.write_text(
        'command_prefix = ["!"]\n\n'
        f'[[bots]]\nid = "qq"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:{qq_port}"\ntoken = "devtoken"\n\n'
        f'[[bots]]\nid = "wx"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:{wx_port}"\ntoken = "devtoken"\n\n'
        f'[console]\nenabled = true\nport = {console_port}\ndev_assets = "{ROOT / "res/console"}"\n',
        encoding="utf-8")
    h = Harness(root, qq_port, wx_port, console_port)
    report = {"started_at": time.time()}
    try:
        h.start()
        ok("runtime.host_up", True)
        run_all_checks(h, site, qq_port, wx_port, root)
    finally:
        h.close()
        for name, proc, log in PROCS:
            if proc.poll() is None:
                try:
                    proc.terminate()
                    proc.wait(timeout=3)
                except Exception:
                    try:
                        proc.kill()
                    except Exception:
                        pass
            try:
                log.close()
            except Exception:
                pass
        try:
            site_server.shutdown()
        except Exception:
            pass
    report["finished_at"] = time.time()
    report["checks"] = len(RESULTS)
    report["passed"] = sum(1 for r in RESULTS if r["ok"])
    report["results"] = RESULTS
    out = PREFIX / "tmp" / "ai-news-cards-results.json"
    out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"OK {report['passed']}/{report['checks']} -> {out}")


if __name__ == "__main__":
    main()