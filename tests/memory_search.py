#!/usr/bin/env python3
"""长期记忆检索验收：FTS5 增量索引、作用域/筛选/上下文/分面 API、CLI 与真实 Chromium 记忆搜索页。"""
import json, os, shutil, signal, socket, sqlite3, subprocess, time, urllib.error, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-memory-search"
RESULTS = []
HOST = {"proc": None}

def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:900]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:420]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def http(url, method="GET", body=None, headers=None, timeout=20):
    data = None
    h = dict(headers or {})
    if body is not None:
        data = json.dumps(body).encode(); h["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            text = r.read().decode("utf-8", errors="replace")
            try: return r.status, json.loads(text)
            except Exception: return r.status, text
    except urllib.error.HTTPError as e:
        text = e.read().decode("utf-8", errors="replace")
        try: return e.code, json.loads(text)
        except Exception: return e.code, text

def wait_until(fn, timeout=15.0, interval=0.08):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None

def start_host(root, log_name):
    log = open(WORK / log_name, "wb")
    p = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    HOST["proc"] = p
    url = wait_until(lambda: (root / "state/console-url.txt").read_text().strip() if (root / "state/console-url.txt").exists() and (root / "state/console-url.txt").read_text().strip() else "", 20)
    if not url:
        raise AssertionError("host console url not ready")
    base, _, rest = url.partition("?")
    base = base.rstrip("/")
    token = rest.split("t=", 1)[1] if "t=" in rest else ""
    wait_until(lambda: http(base + "/api/state?t=" + token)[0] == 200, 10)
    return p, base, token, url

def stop_host():
    p = HOST.get("proc")
    if not p: return
    p.send_signal(signal.SIGTERM)
    try: p.wait(timeout=8)
    except Exception:
        p.kill(); p.wait(timeout=5)
    HOST["proc"] = None

def build_payload(platform, channel, group, sender, uid, text, chan_name, group_name):
    if group:
        if platform == "wechat":
            return {"channel": {"id": channel, "name": chan_name, "type": 0}, "guild": {"id": channel, "name": group_name}, "member": {"name": sender}, "user": {"id": uid, "name": sender, "nick": sender}, "message": {"content": text}}
        return {"channel": {"id": channel, "name": chan_name, "type": 0}, "guild": {"id": channel, "name": group_name}, "member": {"name": sender, "nick": sender}, "user": {"id": uid, "name": sender}, "message": {"content": text}}
    if platform == "wechat":
        return {"channel": {"id": channel, "type": 1}, "user": {"id": uid, "name": sender}, "message": {"content": text}}
    return {"channel": {"id": channel, "type": 1}, "user": {"id": uid, "name": sender, "nick": sender}, "message": {"content": text}}

def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-mock-satori", "acumen-oai", "acumen-ambient"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    root = WORK / "root"
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    console_port = free_port()
    (root / "config.toml").write_text(f'instance_name = "知微"\ncommand_prefix = ["!"]\n\n[console]\nenabled = true\nbind = "127.0.0.1"\nport = {console_port}\ndev_assets = "{ROOT / "res/console"}"\n', encoding="utf-8")
    # 先启动一次建立消息库表结构
    start_host(root, "init-host.log")
    stop_host()

    now = int(time.time())
    A, B = "1001", "1002"
    WXG = "wxgrp@chatroom"
    PRIV = "private:3373167460"
    rows = []
    def add(ev, platform, login, channel, group, uid, sender, text, ts, chan_name="", group_name="", **kw):
        rows.append({"ev": ev, "platform": platform, "login": login, "channel": channel, "group": group, "uid": uid, "sender": sender,
                     "text": text, "ts": ts, "chan_name": chan_name, "group_name": group_name, **kw})
    add("ev-m1", "red", "red:bot", A, A, "u1", "小明", "今天天气真好，知微记忆搜索上线了", now - 100200, "测试群甲", "测试群甲")
    add("ev-m2", "red", "red:bot", A, A, "u2", "小红", "猫猫表情包太可爱了，Sona交流群里发的", now - 100100, "测试群甲", "测试群甲", image_count=1)
    add("ev-imgonly", "red", "red:bot", A, A, "u1", "小明", "", now - 100080, "测试群甲", "测试群甲", image_count=1)
    add("ev-m3", "red", "red:bot", A, A, "u1", "小明", "明天一起去看猫", now - 100050, "测试群甲", "测试群甲")
    add("ev-m4", "red", "red:bot", B, B, "u3", "阿杰", "知微 火锅 哪个更好吃", now - 100040, "测试群乙", "测试群乙")
    add("ev-m5", "red", "red:bot", B, B, "u3", "阿杰", "知微又更新了，今天有空吗", now - 100030, "测试群乙", "测试群乙")
    add("ev-m6", "wechat", "wechat:w1", WXG, WXG, "wx1", "阿伟", "Python memory search benchmark 猫猫", now - 10020, "微信测试群", "微信测试群", image_count=2)
    add("ev-wx2", "wechat", "wechat:w1", WXG, WXG, "wx2", "小美", "这是微信群里的一句普通聊天", now - 10015, "微信测试群", "微信测试群")
    add("ev-m7", "red", "red:bot", PRIV, "", "3373167460", "小明", "这是私聊里的猫猫照片", now - 10010, "", "", image_count=1)
    add("ev-old1", "red", "red:bot", A, A, "u2", "小红", "很久以前聊过的服务器迁移计划", now - 100 * 86400, "测试群甲", "测试群甲")
    add("ev-ancient", "red", "red:bot", A, A, "u1", "小明", "最古老的猫猫约定", now - 400 * 86400, "测试群甲", "测试群甲")
    add("ev-voice", "red", "red:bot", A, A, "u1", "小明", "语音转写的一段话", now - 20000, "测试群甲", "测试群甲", is_voice=1)
    add("ev-reply", "red", "red:bot", A, A, "u2", "小红", "回复你的那句话", now - 15000, "测试群甲", "测试群甲", reply_user="u1")
    add("ev-mention", "red", "red:bot", A, A, "u1", "小明", "@小红 来看看这个", now - 12000, "测试群甲", "测试群甲", mention_count=1)
    for i in range(16):
        u = ("u1", "小明") if i % 2 == 0 else ("u2", "小红")
        add(f"ev-fa-{i}", "red", "red:bot", A, A, u[0], u[1], f"群聊记录编号 {i} 提到猫猫和日常", now - (i + 3) * 1800, "测试群甲", "测试群甲")
    for i in range(8):
        add(f"ev-fb-{i}", "red", "red:bot", B, B, "u3", "阿杰", f"乙群记录编号 {i} 也提到猫猫", now - (i + 3) * 1900, "测试群乙", "测试群乙")

    con = sqlite3.connect(str(root / "data/acumen.db"))
    for idx, r in enumerate(rows):
        payload = build_payload(r["platform"], r["channel"], r["group"], r["sender"], r["uid"], r["text"], r["chan_name"], r["group_name"])
        reply_user = r.get("reply_user", "")
        con.execute(
            "INSERT INTO messages(event_id,platform,adapter,login_id,self_id,channel_id,group_id,user_id,message_id,text,payload,timestamp,received_at,msg_chars,image_count,is_anim,is_voice,is_video,face_count,mention_count,reply_user) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (r["ev"], r["platform"], None, r["login"], "bot", r["channel"], r["group"], r["uid"], f"mid-{idx}",
             r["text"], json.dumps(payload, ensure_ascii=False), r["ts"], r["ts"], len(r["text"]),
             r.get("image_count", 0), r.get("is_anim", 0), r.get("is_voice", 0), r.get("is_video", 0),
             r.get("face", 0), r.get("mention_count", 0), reply_user))
    con.commit(); con.close()
    expected_indexed = sum(1 for r in rows if r["text"].strip())
    total_rows = len(rows)
    max_id = con = sqlite3.connect(str(root / "data/acumen.db")).execute("SELECT MAX(id) FROM messages").fetchone()[0]
    con.close() if hasattr(con, "close") else None

    p, base, token, console_url = start_host(root, "host.log")
    try:
        def api(path, method="GET", body=None, auth=True):
            url = base + path + (("&" if "?" in path else "?") + "t=" + token if auth else "")
            return http(url, method=method, body=body)
        # 鉴权
        code, _ = http(base + "/api/search?q=" + urllib.parse.quote("猫猫"))
        ok("api.search_requires_auth", code == 401, code)
        ok("api.context_requires_auth", http(base + "/api/search/context?id=1")[0] == 401)
        # 等待后台增量索引追平
        def status_ready():
            code, d = api("/api/search/status")
            if code != 200: return False
            idx = d.get("index") or {}
            return idx.get("indexed_rows") == expected_indexed and idx.get("pending_estimate") == 0 and idx.get("building") is False and idx.get("ready") is True
        ok("index.background_ready", wait_until(status_ready, 20), api("/api/search/status")[1])
        code, st = api("/api/search/status")
        idx = st["index"]
        ok("index.status_fields", code == 200 and idx["source_max_id"] == max_id and idx["schema"] == "2" and idx["size_bytes"] > 0, {k: idx.get(k) for k in ("indexed_rows", "high_water", "source_max_id", "pending_estimate", "building", "ready", "size_bytes")})

        # 搜索与片段
        q = lambda **kw: api("/api/search?" + urllib.parse.urlencode(kw))
        code, cat = q(q="猫猫")
        ok("search.cat_first_page", code == 200 and cat["count"] == 20 and cat["has_more"] is True and cat["relaxed"] is False, {k: cat.get(k) for k in ("count", "has_more", "elapsed_ms", "terms")})
        ok("search.cat_snippets", all(any(p.get("hit") for p in r["snippet"]) for r in cat["results"]) and "猫猫" in "".join(p["text"] for p in cat["results"][0]["snippet"]), cat["results"][0]["snippet"])
        ok("search.result_fields", all(r.get("id") and r.get("sender") and r.get("ts") and (r.get("channel_name") or r.get("channel_id")) for r in cat["results"][:8]), {k: cat["results"][0].get(k) for k in ("id", "sender", "channel_name", "ts", "flags")})
        # AND 与 OR 回退
        code, both = q(q="知微 搜索", limit=50)
        ok("search.and_terms", code == 200 and both["count"] == 1 and both["relaxed"] is False and "知微记忆搜索" in both["results"][0]["text"], {k: both.get(k) for k in ("count", "relaxed", "terms")})
        code, cn = q(q="知微 火锅", limit=20)
        ok("search.and_group_b", code == 200 and cn["count"] >= 1 and cn["relaxed"] is False and all("火锅" in r["text"] for r in cn["results"]), cn.get("count"))
        code, relaxed = q(q="服务器 猫猫", limit=50)
        ok("search.or_relaxed", code == 200 and relaxed["relaxed"] is True and relaxed["count"] >= 10 and any("服务器" in r["text"] for r in relaxed["results"]) and any("猫猫" in r["text"] for r in relaxed["results"]), {"count": relaxed.get("count"), "relaxed": relaxed.get("relaxed")})
        # 大小写/前缀
        code, sona = q(q="sona", limit=10)
        ok("search.case_insensitive", code == 200 and any("Sona" in r["text"] for r in sona["results"]), sona.get("count"))
        code, pref = q(q="服务", limit=10)
        ok("search.prefix_chinese", code == 200 and any("服务器" in r["text"] for r in pref["results"]), pref.get("count"))
        # 筛选
        code, fc = q(q="猫猫", channel="1001", limit=50)
        ok("filter.channel", code == 200 and fc["count"] == 18 and all(r["channel_id"] == "1001" for r in fc["results"]), fc.get("count"))
        code, fu = q(q="猫猫", user="u2", limit=50)
        ok("filter.user", code == 200 and fu["count"] == 9 and all(r["user_id"] == "u2" and r["sender"] == "小红" for r in fu["results"]), fu.get("count"))
        code, fk = q(q="猫猫", kind="image", limit=20)
        ok("filter.kind_image", code == 200 and fk["count"] == 3 and all((r["flags"] & 1) != 0 and r["image_count"] >= 1 for r in fk["results"]), [(r["channel_id"], r["image_count"]) for r in fk["results"]])
        code, fv = q(q="语音", kind="voice", limit=10)
        ok("filter.kind_voice", code == 200 and fv["count"] == 1 and (fv["results"][0]["flags"] & 4) != 0, fv.get("count"))
        code, fr = q(q="回复", kind="reply", limit=10)
        ok("filter.kind_reply", code == 200 and fr["count"] == 1 and (fr["results"][0]["flags"] & 2) != 0, fr.get("count"))
        code, fm = q(q="小红", kind="mention", limit=10)
        ok("filter.kind_mention", code == 200 and fm["count"] == 1 and (fm["results"][0]["flags"] & 64) != 0, fm.get("count"))
        code, fp = q(q="猫猫", platform="wechat", limit=10)
        ok("filter.platform", code == 200 and fp["count"] == 1 and fp["results"][0]["platform"] == "wechat", fp.get("count"))
        # 时间筛选
        code, old_miss = q(q="服务器", since=now - 30 * 86400, limit=10)
        ok("filter.since_excludes_old", code == 200 and old_miss["count"] == 0, old_miss.get("count"))
        code, old_hit = q(q="服务器", since=now - 200 * 86400, until=now - 50 * 86400, limit=10)
        ok("filter.date_window_hits", code == 200 and old_hit["count"] == 1 and "服务器迁移" in old_hit["results"][0]["text"], old_hit.get("count"))
        code, ancient = q(q="猫猫", until=now - 300 * 86400, limit=10)
        ok("filter.until_exclusive", code == 200 and ancient["count"] == 1 and "古老" in ancient["results"][0]["text"], ancient.get("count"))
        # 分页与空态
        code, page2 = q(q="猫猫", limit=20, offset=20)
        ok("search.pagination", code == 200 and page2["count"] > 0 and page2["count"] < 20 and page2["offset"] == 20 and not any(r["id"] == c["id"] for r in page2["results"] for c in cat["results"]), page2.get("count"))
        code, none = q(q="绝对不存在的词zzzz", limit=10)
        ok("search.empty_result", code == 200 and none["count"] == 0 and none["has_more"] is False, none.get("count"))
        code, bad = q(q="猫猫", kind="weird")
        ok("search.bad_kind_rejected", code == 400, code)
        # 上下文
        code, m2r = q(q="猫猫", channel="1001", user="u2", kind="image", limit=5)
        m2_id = m2r["results"][0]["id"]
        code, ctx = api("/api/search/context?id=" + str(m2_id) + "&before=5&after=8")
        msgs = ctx.get("messages") or []
        ok("context.neighbors", code == 200 and ctx["anchor_id"] == m2_id and sum(1 for m in msgs if m["hit"]) == 1 and len(msgs) >= 4 and msgs == sorted(msgs, key=lambda m: (m["ts"], m["id"])), len(msgs))
        ok("context.includes_image_only", any(m["text"] == "" and (m["flags"] & 1) and m["image_count"] == 1 for m in msgs), [(m["id"], m["text"], m["flags"]) for m in msgs[:6]])
        ok("context.sender_names", any(m["sender"] == "小明" for m in msgs) and any(m["sender"] == "小红" for m in msgs), [m["sender"] for m in msgs])
        # 分面
        code, facets = api("/api/search/facets")
        names = {g["name"] for g in facets["groups"]}
        ok("facets.groups", code == 200 and len(facets["groups"]) == 4 and {"测试群甲", "测试群乙", "微信测试群"}.issubset(names) and len(facets["groups"][0]["channel_id"]) > 0, facets["groups"])
        code, fu2 = api("/api/search/facets?channel_id=1001")
        unames = {u["name"] for u in fu2["users"]}
        ok("facets.users_by_channel", code == 200 and {"小明", "小红"}.issubset(unames) and all(u["user_id"] for u in fu2["users"]), fu2["users"][:5])
        ok("facets.users_empty_without_channel", len(facets["users"]) == 0)
        # 热查询延迟（进程内已加载分词器）
        warm = []
        for _ in range(10):
            t0 = time.time(); code, d = q(q="猫猫", limit=20); warm.append(time.time() - t0)
            if code != 200: break
        ok("search.warm_latency", max(warm) < 1.0 and len(warm) == 10, f"max={round(max(warm)*1000,1)}ms avg={round(sum(warm)/len(warm)*1000,1)}ms")

        # CLI 与单测索引
        def cli(*args):
            return subprocess.run([str(BIN / "acumen")] + list(args), cwd=ROOT, capture_output=True, text=True, timeout=60)
        c = cli("history", "search", "猫猫", "--group", "1001", "--limit", "5", "--json", "--root", str(root))
        cj = json.loads(c.stdout) if c.returncode == 0 else {}
        ok("cli.search_json_filters", c.returncode == 0 and cj.get("count") == 5 and cj.get("has_more") is True and all(r["channel_id"] == "1001" for r in cj.get("results", [])), (c.returncode, c.stderr[:160]))
        c2 = cli("history", "search", "知微", "搜索", "--root", str(root))
        ok("cli.search_human", c2.returncode == 0 and "测试群甲" in c2.stdout and "小明" in c2.stdout and "知微" in c2.stdout and "已索引" in c2.stdout, c2.stdout[:300])
        c3 = cli("history", "index", "--root", str(root))
        cj3 = json.loads(c3.stdout) if c3.returncode == 0 else {}
        ok("cli.index_incremental_noop", c3.returncode == 0 and cj3.get("scanned") == 0 and cj3.get("indexed_rows") == expected_indexed, (c3.returncode, cj3))

        # 真实 Chromium 记忆页端到端
        node = shutil.which("node")
        chrome = os.environ.get("CHROME", "/data/data/com.termux/files/usr/bin/chromium-browser")
        ui_count = 0
        ui_ok = True
        ui_failed = []
        ui_out = ROOT / "docs/memory-ui-results.json"
        if node and Path(chrome).exists():
            proc = subprocess.run([node, str(ROOT / "scripts/ui_memory_e2e.mjs"), console_url, str(ROOT / "docs/screenshots"), str(ui_out)], cwd=ROOT, capture_output=True, text=True, timeout=180)
            try:
                uj = json.loads(ui_out.read_text(encoding="utf-8"))
                ui_count = uj.get("count", 0)
                ui_failed = [k for k, v in (uj.get("results") or {}).items() if not v.get("ok")]
                ui_ok = proc.returncode == 0 and uj.get("ok") and not ui_failed
            except Exception as e:
                ui_ok = False; ui_failed = [str(e)]
            ok("ui.memory_e2e", ui_ok, {"count": ui_count, "failed": ui_failed, "out": (proc.stdout or "")[-300:], "err": (proc.stderr or "")[-200:]})
        else:
            ok("ui.memory_e2e_skipped", False, "node or chromium missing")
    finally:
        stop_host()

    # 离线重建索引
    c = subprocess.run([str(BIN / "acumen"), "history", "index", "--rebuild", "--root", str(root)], cwd=ROOT, capture_output=True, text=True, timeout=120)
    try:
        rj = json.loads(c.stdout)
    except Exception:
        rj = {}
    ok("cli.index_rebuild_offline", c.returncode == 0 and rj.get("indexed_rows") == expected_indexed and rj.get("high_water") == max_id, (c.returncode, rj, c.stderr[:160]))
    docs = {"generated_at": int(time.time()), "total_seed_rows": total_rows, "expected_indexed": expected_indexed, "results": RESULTS, "count": len(RESULTS), "all_ok": all(r["ok"] for r in RESULTS)}
    (ROOT / "docs/memory-search-results.json").write_text(json.dumps(docs, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"WROTE docs/memory-search-results.json ({len(RESULTS)} checks)", flush=True)

if __name__ == "__main__":
    main()
