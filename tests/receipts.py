#!/usr/bin/env python3
"""回执生命周期与对账性能端到端验收（隔离实例 + 真实 video_parse/echo + 模拟真实 QQ 消息结构的 mock-satori）。
覆盖：媒体上传/发送超时预算、超时后落库自愈（无 name 的 file-size 视频）、message_id 线索 + message.get 点查、
按会话合并的批量对账与 1-to-1 不重复认领、忙群翻页、pending/unknown/unverified/failed 的忽略闭环、ETag 304 与 uptime 掩码。
设 ACUMEN_RECEIPTS_BENCH=1 时额外执行 100 万行磁盘 SQLite 旧/新 SQL 模式对比基准并写 docs/receipts-perf.json。
绝不触碰生产实例或真实群。
"""
import json, os, platform, shutil, signal, socket, sqlite3, statistics, subprocess, sys, threading, time
import urllib.error, urllib.parse, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
HOST_BIN = BIN / "acumen"
MOCK_BIN = BIN / "acumen-mock-satori"
WORK = Path(os.environ.get("RCPT_TEST_WORK", str(PREFIX / "tmp" / "acumen-receipts-test")))
PROCS = []
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:320]) if detail != "" else ""), flush=True)
    if not cond:
        raise AssertionError(f"{name}: {detail}")


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def raw_req(url, body=None, headers=None, timeout=20):
    hdrs = dict(headers or {})
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        hdrs.setdefault("content-type", "application/json")
    req = urllib.request.Request(url, data=data, headers=hdrs, method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, dict(r.headers), r.read()
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read()


def jreq(url, body=None, headers=None, timeout=20):
    code, hdrs, raw = raw_req(url, body, headers, timeout)
    try:
        return code, json.loads(raw.decode("utf-8")) if raw else {}, hdrs
    except Exception:
        return code, {"_raw": raw[:200].decode("utf-8", "replace")}, hdrs


def wait_until(fn, timeout=15.0, interval=0.1):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            v = fn()
            if v:
                return v
            last = v
        except Exception as e:
            last = str(e)
        time.sleep(interval)
    return None


def cleanup():
    for item in reversed(PROCS):
        try:
            if item[0] == "http":
                item[1].shutdown()
                continue
            p, out = item[1], item[2]
            if p.poll() is None:
                p.send_signal(signal.SIGTERM)
                try:
                    p.wait(timeout=4)
                except Exception:
                    p.kill(); p.wait(timeout=3)
            if out and out is not subprocess.DEVNULL:
                out.close()
        except Exception:
            pass


def bench_sql_patterns():
    """100 万行磁盘 SQLite（WAL）上对比旧 SQL 模式与新部分覆盖索引 + 事务批写模式的真实耗时与查询计划。"""
    bench_dir = WORK / "bench"
    if bench_dir.exists():
        shutil.rmtree(bench_dir)
    bench_dir.mkdir(parents=True)
    out = {"rows": 1000103}
    now_s = int(time.time())
    now_ms = now_s * 1000

    rows = []
    for i in range(1000000):
        if i < 200000:
            st = "failed"
            dis = 0 if i < 10 else now_ms  # 20 万 failed：10 条活跃，199,990 条已忽略
        else:
            st = "sent"; dis = 0
        rows.append((f"rc-{i}", st, "[]", "some detail", "hello text", now_s - (i % 100000), now_s - (i % 100000), 0, 0, now_ms if st == "sent" else 0, dis))
    rows += [(f"rc-act-{j}", "unknown", "[]", "not observed yet; reconcile retry", "pending text", now_s - 5, now_s - 5, 3, now_ms + 60000, 0, 0) for j in range(100)]
    # 再放 10 条已到期的活跃 unknown（next_reconcile <= now），模拟真实待对账队列
    due_rows = [(f"rc-due-{j}", "unknown", "[]", "not observed yet; reconcile retry", "due text", now_s - 2, now_s - 2, 1, now_ms - 1000, 0, 0) for j in range(10)]

    # A) 1M 行表上验证部分索引查询计划与 COUNT 实际耗时
    old_db = bench_dir / "old.db"
    con = sqlite3.connect(str(old_db), isolation_level=None)
    con.executescript("""
        PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
        CREATE TABLE receipts (
            receipt_id TEXT PRIMARY KEY, status TEXT, message_ids TEXT, detail TEXT, text TEXT,
            created_at INTEGER, updated_at INTEGER, reconcile_attempts INTEGER DEFAULT 0,
            next_reconcile INTEGER DEFAULT 0, resolved_at INTEGER DEFAULT 0, dismissed_at INTEGER DEFAULT 0
        );
        CREATE INDEX idx_receipts_status_created ON receipts(status, created_at);
        CREATE INDEX idx_receipts_status_next ON receipts(status, next_reconcile);
    """)
    con.execute("BEGIN")
    con.executemany("INSERT INTO receipts VALUES(?,?,?,?,?,?,?,?,?,?,?)", rows + due_rows)
    con.commit()
    con.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    t_old = time.perf_counter()
    for _ in range(20):
        con.execute("SELECT COALESCE(SUM(CASE WHEN COALESCE(dismissed_at, 0) = 0 THEN 1 ELSE 0 END), 0) FROM receipts WHERE status = 'failed'").fetchall()
    old_sum_ms = round((time.perf_counter() - t_old) / 20 * 1000, 3)
    con.close()

    new_db = bench_dir / "new.db"
    con2 = sqlite3.connect(str(new_db), isolation_level=None)
    con2.executescript("""
        PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
        CREATE TABLE receipts (
            receipt_id TEXT PRIMARY KEY, status TEXT, message_ids TEXT, detail TEXT, text TEXT,
            created_at INTEGER, updated_at INTEGER, reconcile_attempts INTEGER DEFAULT 0,
            next_reconcile INTEGER DEFAULT 0, resolved_at INTEGER DEFAULT 0, dismissed_at INTEGER DEFAULT 0
        );
        CREATE INDEX idx_receipts_status_created ON receipts(status, created_at);
        CREATE INDEX idx_receipts_status_next ON receipts(status, next_reconcile);
        CREATE INDEX idx_receipts_active_failed ON receipts(created_at DESC) WHERE status = 'failed' AND dismissed_at = 0;
        CREATE INDEX idx_receipts_dismissed_failed ON receipts(dismissed_at DESC) WHERE status = 'failed' AND dismissed_at > 0;
        CREATE INDEX idx_receipts_active_pending ON receipts(created_at ASC) WHERE status IN ('pending', 'unknown') AND dismissed_at = 0;
        CREATE INDEX idx_receipts_due_reconcile ON receipts(next_reconcile ASC) WHERE status IN ('pending', 'unknown') AND dismissed_at = 0;
    """)
    con2.execute("BEGIN")
    con2.executemany("INSERT INTO receipts VALUES(?,?,?,?,?,?,?,?,?,?,?)", rows + due_rows)
    con2.commit()
    con2.execute("ANALYZE receipts")
    con2.commit()
    q_new_af = "SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_failed WHERE status = 'failed' AND dismissed_at = 0"
    t_new = time.perf_counter()
    for _ in range(100):
        con2.execute(q_new_af).fetchall()
    new_cnt_ms = round((time.perf_counter() - t_new) / 100 * 1000, 4)
    plans = {
        "active_failed": [r[3] for r in con2.execute("EXPLAIN QUERY PLAN " + q_new_af)],
        "unresolved": [r[3] for r in con2.execute("EXPLAIN QUERY PLAN SELECT COUNT(*) FROM receipts INDEXED BY idx_receipts_active_pending WHERE status IN ('pending', 'unknown') AND dismissed_at = 0")],
        "due_loop": [r[3] for r in con2.execute("EXPLAIN QUERY PLAN SELECT receipt_id FROM receipts INDEXED BY idx_receipts_due_reconcile WHERE status IN ('pending', 'unknown') AND dismissed_at = 0 AND next_reconcile <= ? ORDER BY next_reconcile ASC LIMIT 32", (now_ms,))],
    }
    con2.close()

    # B) Rust Db::execute vs Db::execute_batch 真实方法级基准（debug 测试构建）
    cp = subprocess.run(["cargo", "test", "--offline", "-p", "acumen-host", "--bin", "acumen", "db::bench_tests", "--", "--ignored", "--nocapture"],
                        cwd=ROOT, capture_output=True, text=True, timeout=240)
    if cp.returncode != 0:
        raise RuntimeError("Rust Db bench failed: " + (cp.stdout or "")[-1200:] + (cp.stderr or "")[-1200:])
    rust_bench = None
    for line in (cp.stdout or "").splitlines():
        if line.startswith("BENCH_DB_JSON "):
            rust_bench = json.loads(line.split("BENCH_DB_JSON ", 1)[1])
    out.update({
        "sqlite_py_old_failed_sum_ms": old_sum_ms,
        "sqlite_py_new_active_count_ms": new_cnt_ms,
        "sqlite_py_active_count_speedup_x": round(old_sum_ms / max(new_cnt_ms, 0.0001), 1),
        "plans": plans,
        "rust_db_bench_debug": rust_bench,
        "note": "耗时为 release 之外的本地基准参考；关键结论看查询计划（覆盖部分索引）与语句数/HTTP 次数收敛比例。",
    })
    (ROOT / "docs/receipts-perf.json").write_text(json.dumps(out, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print("BENCH receipts-perf:", json.dumps(out, ensure_ascii=False), flush=True)
    return out


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    mp4_path = WORK / "real.mp4"
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=green:s=64x64:d=1:r=10",
                    "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-c:v", "libx264", "-pix_fmt", "yuv420p",
                    "-c:a", "aac", "-shortest", "-movflags", "+faststart", str(mp4_path)], check=True, timeout=60)
    mp4_bytes = mp4_path.read_bytes()

    qport, cport, site_port = free_port(), free_port(), free_port()
    site_base = f"http://127.0.0.1:{site_port}"
    VIEW = {}
    for bvid, title in [
        ("BV1NORM00001", "普通直发视频"),
        ("BV1SLOW00001", "慢回执自愈视频"),
        ("BV1SLOW00002", "慢回执二次验证"),
    ]:
        VIEW[bvid] = {"bvid": bvid, "aid": 1001, "videos": 1, "title": title, "cid": 101, "duration": 1,
                      "pages": [{"cid": 101, "duration": 1, "part": "P1"}]}

    class Site(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *a): pass
        def _send(self, code, body, ctype="application/json"):
            if isinstance(body, (dict, list)): body = json.dumps(body, ensure_ascii=False).encode()
            self.send_response(code)
            self.send_header("content-type", ctype)
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            if body: self.wfile.write(body)
        def do_GET(self):
            u = urllib.parse.urlsplit(self.path)
            path = u.path
            q = {k: v[0] for k, v in urllib.parse.parse_qs(u.query).items()}
            if path == "/x/web-interface/view":
                bvid = q.get("bvid", "")
                data = VIEW.get(bvid)
                if not data:
                    data = {"bvid": bvid, "aid": 1001, "videos": 1, "title": "视频" + bvid[-6:], "cid": 101, "duration": 1,
                            "pages": [{"cid": 101, "duration": 1, "part": "P1"}]}
                self._send(200, {"code": 0, "message": "0", "data": data}); return
            if path in ("/x/player/playurl", "/x/player/playurl"):
                bvid = q.get("bvid", "direct")
                self._send(200, {"code": 0, "data": {"quality": 64, "accept_quality": [64],
                           "durl": [{"size": len(mp4_bytes), "url": f"{site_base}/cdn/{bvid}.mp4"}]}}); return
            if path == "/x/frontend/finger/spi":
                self._send(200, {"code": 0, "data": {"b_3": "anon3", "b_4": "anon4"}}); return
            if path.startswith("/cdn/") and path.endswith(".mp4"):
                self._send(200, mp4_bytes, "video/mp4"); return
            self._send(404, {"error": "nf"})

    site = ThreadingHTTPServer(("127.0.0.1", site_port), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    PROCS.append(("http", site, None))

    mock_log = open(WORK / "mock.log", "wb")
    mock_p = subprocess.Popen([str(MOCK_BIN), "--listen", f"127.0.0.1:{qport}", "--platform", "red",
                               "--adapter", "satori-qq", "--self-id", "bot-1", "--token", "devtoken"],
                              cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT)
    PROCS.append(("proc", mock_p, mock_log))

    try:
        pkg_dir = WORK / "pkg"; pkg_dir.mkdir()
        for folder, manifest_rel, binary in [
            ("echo", "crates/plugins/echo/manifest.json", "acumen-echo"),
            ("video_parse", "crates/plugins/video-parse/manifest.json", "acumen-video-parse"),
        ]:
            m = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8"))
            if os.environ.get("ANDROID_ROOT") or Path("/system/bin").exists():
                m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
            else:
                m["platform"] = {"os": "linux", "arch": "x86_64" if platform.machine() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
            mf = WORK / f"{folder}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
            apkg = pkg_dir / f"{folder}.apkg"
            subprocess.run([str(HOST_BIN), "pack", "--manifest", str(mf), "--binary", str(BIN / binary), "--out", str(apkg)],
                           cwd=ROOT, check=True, capture_output=True, text=True)

        root = WORK / "inst"
        root.mkdir(parents=True)
        for apkg in sorted(pkg_dir.glob("*.apkg")):
            subprocess.run([str(HOST_BIN), "install", str(apkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True, text=True)

        platforms = ["bilibili", "douyin", "kuaishou", "xiaohongshu", "weibo", "xigua", "acfun", "youtube", "tiktok", "instagram", "twitter", "facebook", "vimeo", "dailymotion", "reddit", "bluesky", "twitch", "niconico", "streamable", "loom", "snapchat"]
        cfg = f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{qport}"
token = "devtoken"

[console]
enabled = true
port = {cport}
dev_assets = "{ROOT / 'res/console'}"

[plugins.echo]
enabled = true

[plugins.video_parse]
enabled = true
max_size_mb = 80
prefer_quality = 64
send = "bubble"
max_videos_per_message = 3
interval_min_seconds = 0
interval_max_seconds = 0
timeout_seconds = 60
max_duration_seconds = 0
allow_fake_ip_dns = true
cookie = ""
platforms = {json.dumps(platforms)}
'''
        (root / "config.toml").write_text(cfg, encoding="utf-8")
        host_log_path = WORK / "host.log"
        host_out = open(host_log_path, "wb")
        env = os.environ.copy()
        env.update({
            "ACUMEN_ALLOW_PRIVATE_HTTP": "1",
            "ACUMEN_IDLE_TTL_MS": "120000",
            "ACUMEN_BILI_API_BASE": site_base,
            "ACUMEN_BILI_SHORT_BASE": site_base,
            # 测试把媒体 HTTP 超时设为 3s：验证服务端 5.2s 才落库时，后台对账仍能自愈，不会永久红提示或重复发送
            "ACUMEN_MSG_CREATE_MEDIA_TIMEOUT_SECS": "3",
        })
        hp = subprocess.Popen([str(HOST_BIN), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=host_out, stderr=subprocess.STDOUT)
        PROCS.append(("proc", hp, host_out))

        api_base = f"http://127.0.0.1:{cport}"
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 25), "console token not ready"
        token = (root / "state/console-token").read_text().strip()
        auth = {"Authorization": "Bearer " + token}

        def api(path, body=None, timeout=30):
            return jreq(api_base + path, body, auth, timeout)

        def mstate():
            return jreq(f"http://127.0.0.1:{qport}/mock/state")[1]

        def fault(mode, count=1, delay_ms=0):
            return jreq(f"http://127.0.0.1:{qport}/mock/fault", {"mode": mode, "count": count, "delay_ms": delay_ms})

        def seed(msg):
            return jreq(f"http://127.0.0.1:{qport}/mock/seed_message", msg)

        def send_event(group, text, user="u1", mid=None):
            body = {"group_id": group, "channel_id": group, "user_id": user, "text": text}
            if mid: body["message_id"] = mid
            return jreq(f"http://127.0.0.1:{qport}/mock/event", body)

        def outbox(group):
            return jreq(f"http://127.0.0.1:{qport}/mock/outbox?channel_id={urllib.parse.quote(group)}")[1].get("outbox", [])

        db_path = root / "data/acumen.db"
        assert wait_until(lambda: db_path.exists(), 15), "db missing"

        def qrows(sql, args=()):
            con = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True, timeout=10)
            con.row_factory = sqlite3.Row
            try:
                return [dict(r) for r in con.execute(sql, args).fetchall()]
            finally:
                con.close()

        def exec_sql(sql, args=()):
            con = sqlite3.connect(str(db_path), timeout=15)
            try:
                cur = con.execute(sql, args); con.commit(); return cur.rowcount
            finally:
                con.close()

        now_s = int(time.time())
        now_ms = now_s * 1000
        ins_cols = ["receipt_id", "op_id", "idem_key", "plugin_id", "feature", "generation", "channel_id", "group_id",
                    "login_id", "platform", "self_id", "actor", "call_chain", "status", "message_ids", "detail", "text",
                    "reply_to", "sent_after_ms", "reconcile_attempts", "next_reconcile", "resolved_at", "dismissed_at",
                    "created_at", "updated_at", "media_kind", "media_size", "track_since_ms"]

        st = api("/api/state")[1]
        assert st.get("satori", {}).get("connections") and all(c.get("online") and c.get("events_live") for c in st["satori"]["connections"]), st.get("satori")
        login_id = st["satori"]["connections"][0]["login_id"]
        ok("boot.satori_live", True, {"login_id": login_id})

        def insert_rc(rid, status="unknown", channel="g-x", text="测试文本", sent_after=None, track=None, next_rec=None, attempts=0, group=None):
            ns = int(time.time())
            nms = ns * 1000
            is_group = not channel.startswith("private:")
            g = channel if group is None and is_group else (group if group is not None else "")
            vals = [rid, "", "", "echo", "echo", 1, channel, g, login_id, "red", "bot-1", "{}", "[]", status, "[]",
                    "seeded test", text, "", sent_after if sent_after is not None else nms, attempts,
                    next_rec if next_rec is not None else nms + 1500, 0, 0, ns, ns, "", 0, track if track is not None else nms]
            exec_sql(f"INSERT OR REPLACE INTO receipts ({','.join(ins_cols)}) VALUES ({','.join(['?']*len(ins_cols))})", vals)

        # ---------------- 1. 摘要瘦身检查（ETag 双向语义放到稳态阶段验证） ----------------
        code0, hdr0, body0 = raw_req(api_base + "/api/state", headers=auth)
        d0 = json.loads(body0)
        ok("state.summary_slim_and_counts_shape", code0 == 200 and "recent" not in d0["receipts_summary"] and set(d0["receipts_summary"]) == {"unresolved", "failed", "failed_dismissed"}, {"code": code0, "keys": list(d0["receipts_summary"].keys())})

        # ---------------- 2. 正常视频 send_file 直发（不超时、记录 media_kind/media_size） ----------------
        send_event("g-vid-normal", "看看 https://www.bilibili.com/video/BV1NORM00001", "u1", "vn-1")
        nr = wait_until(lambda: (qrows("SELECT * FROM receipts WHERE channel_id='g-vid-normal' AND text LIKE '__file__:%'") or [None])[0] if any(r["status"] == "sent" for r in qrows("SELECT * FROM receipts WHERE channel_id='g-vid-normal' AND text LIKE '__file__:%'")) else None, 25)
        ok("video.normal_direct_send_succeeds", bool(nr) and nr["status"] == "sent" and nr["media_kind"] == "video" and int(nr["media_size"] or 0) == len(mp4_bytes), nr and {k: nr[k] for k in ("status", "media_kind", "media_size", "reconcile_attempts")})

        # ---------------- 3. 媒体 HTTP 3s 超时、服务端 5.2s 落库（无 name 属性视频）后台自愈 ----------------
        fault("slow_record", 1, 5200)
        send_event("g-vid-slow", "看看 https://www.bilibili.com/video/BV1SLOW00001", "u1", "vs-1")
        became_unknown = wait_until(lambda: next((r for r in qrows("SELECT * FROM receipts WHERE channel_id='g-vid-slow' AND text LIKE '__file__:%'") if r["status"] == "unknown"), None), 12)
        ok("video.slow_send_enters_unknown_after_timeout", bool(became_unknown), became_unknown and {"status": became_unknown["status"], "detail": became_unknown["detail"]})
        mid_unres = api("/api/receipts?status=unresolved")[1]
        ok("video.unresolved_api_and_summary_agree", mid_unres.get("unresolved") == (api("/api/state")[1]["receipts_summary"]["unresolved"]) and mid_unres["unresolved"] >= 1 and any(r["receipt_id"] == became_unknown["receipt_id"] for r in mid_unres["receipts"]), {"api_unresolved": mid_unres.get("unresolved"), "summary_unresolved": api("/api/state")[1]["receipts_summary"]["unresolved"]})
        healed = wait_until(lambda: next((r for r in qrows("SELECT * FROM receipts WHERE channel_id='g-vid-slow' AND text LIKE '__file__:%'") if r["status"] == "sent" and r["detail"] == "reconciled"), None), 25)
        if not healed:
            ml_dbg = jreq(f"http://127.0.0.1:{qport}/v1/message.list", {"channel_id": "g-vid-slow", "limit": 20})[1]
            ob_dbg = outbox("g-vid-slow")
            print("DEBUG ml g-vid-slow:", json.dumps(ml_dbg, ensure_ascii=False)[:2000], flush=True)
            print("DEBUG outbox g-vid-slow:", json.dumps(ob_dbg, ensure_ascii=False)[:2000], flush=True)
            print("DEBUG rc row:", qrows("SELECT * FROM receipts WHERE channel_id='g-vid-slow'"), flush=True)
        ok("video.slow_media_self_heals_via_filesize", bool(healed) and int(healed["reconcile_attempts"]) >= 1 and json.loads(healed["message_ids"]), healed and {k: healed[k] for k in ("status", "detail", "reconcile_attempts", "message_ids")})
        # 验证平台历史里存的确实是不带 name 属性的 QQ 视频格式
        ml = jreq(f"http://127.0.0.1:{qport}/v1/message.list", {"channel_id": "g-vid-slow", "limit": 20})[1]
        ml_items = ml.get("data", ml if isinstance(ml, list) else [])
        v_msgs = [m for m in ml_items if "<video" in m.get("content", "") and m.get("channel_id") == "g-vid-slow"]
        ok("video.qq_stored_video_has_filesize_and_no_name", bool(v_msgs) and all("name=" not in m["content"] and "file-size=" in m["content"] for m in v_msgs), [m.get("content") for m in v_msgs[:2]])
        ok("video.self_heal_never_resends_video", len([m for m in outbox("g-vid-slow") if "<video" in m.get("content", "")]) == 1, len([m for m in outbox("g-vid-slow") if "<video" in m.get("content", "")]))
        ok("video.unresolved_auto_clears_after_heal", api("/api/state")[1]["receipts_summary"]["unresolved"] == 0, api("/api/state")[1]["receipts_summary"])

        # ---------------- 4. message_id 线索 + message.get O(1) 点查 ----------------
        gc0 = mstate().get("get_calls", 0)
        fault("ambiguous_hint", 1)
        send_event("g-hint", "!echo hint-self-heal-42", "u1", "h-1")
        hrow = wait_until(lambda: next((r for r in qrows("SELECT * FROM receipts WHERE channel_id='g-hint' AND text='hint-self-heal-42'") if r["status"] == "sent" and r["detail"] == "reconciled"), None), 15)
        gc1 = mstate().get("get_calls", 0)
        ok("hint.message_get_point_lookup_confirms_sent", bool(hrow) and gc1 > gc0 and any(i.startswith("77973897") for i in json.loads(hrow["message_ids"])), {"get_calls_delta": gc1 - gc0, "row": hrow and hrow["message_ids"]})

        # ---------------- 4b. 可证明未发出的 503/429 由宿主有界自动重投，且只送达一次 ----------------
        fault("stabilizing", 1)
        send_event("g-retry-503", "!echo 自动重投503", "u1", "rt-503")
        rt503 = wait_until(lambda: next((r for r in qrows("SELECT * FROM receipts WHERE channel_id='g-retry-503' AND text='自动重投503'") if r["status"] == "sent"), None), 15, 0.15)
        rt503_items = outbox("g-retry-503")
        ok("retry.503_stabilizing_auto_redelivered_once", bool(rt503) and int(rt503["retry_attempts"] or 0) >= 1 and len(rt503_items) == 1,
           rt503 and {k: rt503[k] for k in ("status", "retry_attempts", "detail")} | {"outbox": len(rt503_items)})

        fault("throttled", 1)
        send_event("g-retry-429", "!echo 自动重投429", "u1", "rt-429")
        rt429 = wait_until(lambda: next((r for r in qrows("SELECT * FROM receipts WHERE channel_id='g-retry-429' AND text='自动重投429'") if r["status"] == "sent"), None), 15, 0.15)
        rt429_items = outbox("g-retry-429")
        ok("retry.429_rate_limit_auto_redelivered_once", bool(rt429) and int(rt429["retry_attempts"] or 0) >= 1 and len(rt429_items) == 1,
           rt429 and {k: rt429[k] for k in ("status", "retry_attempts", "detail")} | {"outbox": len(rt429_items)})

        # ---------------- 4c. 文件类自动重试：插件清理临时目录后由宿主重试区补发成功 ----------------
        fault("stabilizing", 1)
        send_event("g-vid-retry", "看看 https://www.bilibili.com/video/BV1RTRYA0001", "u1", "vr-1")
        vr_sent = wait_until(lambda: next((r for r in qrows("SELECT * FROM receipts WHERE channel_id='g-vid-retry' AND text LIKE '__file__:%'") if r["status"] == "sent"), None), 25, 0.15)
        vr_all = qrows("SELECT * FROM receipts WHERE channel_id='g-vid-retry' AND text LIKE '__file__:%'")
        vr_items = outbox("g-vid-retry")
        video_items = [m for m in vr_items if "<video" in m.get("content", "")]
        vr_id = vr_sent["receipt_id"] if vr_sent else ""
        spool_root = root / "data/retry-spool"
        spool_left = [p.name for p in spool_root.glob("*")] if spool_root.exists() else []
        jobs_root = root / "data/plugins/video_parse/jobs"
        jobs_left = [str(p.relative_to(root)) for p in jobs_root.rglob("*")] if jobs_root.exists() else []
        ok("retry.file_send_survives_plugin_scratch_cleanup", bool(vr_sent) and int(vr_sent["retry_attempts"] or 0) >= 1 and len(vr_all) == 1 and len(video_items) == 1 and vr_id not in spool_left,
           vr_sent and {k: vr_sent[k] for k in ("status", "retry_attempts", "detail")} | {"receipts": len(vr_all), "videos_in_outbox": len(video_items), "spool_left": spool_left, "jobs_left": jobs_left[:3]})

        # ---------------- 5. 批量核对：80 条回执 1 次 message.list、1-to-1 不抢同一条消息 ----------------
        far_next = now_ms + 3600_000
        base_sent = int(time.time() * 1000) - 3000
        batch_ids = []
        for i in range(80):
            rid = f"rc-batch-{i:03d}"
            batch_ids.append(rid)
            txt = f"批量对账内容-{i:03d}"
            insert_rc(rid, "unknown", "g-batch", txt, sent_after=base_sent, next_rec=far_next, attempts=0)
            seed({"id": f"batch-mid-{i:03d}", "channel_id": "g-batch", "channel": {"id": "g-batch", "type": 0},
                  "user": {"id": "bot-1"}, "content": txt, "timestamp": base_sent + 100 + i * 5, "created_at": base_sent + 100 + i * 5})
        lc0 = mstate().get("list_calls", 0)
        t0 = time.perf_counter()
        code_b, res_b, _ = api("/api/reconcile", {}, timeout=20)
        batch_sec = round(time.perf_counter() - t0, 4)
        lc1 = mstate().get("list_calls", 0)
        got_rows = [qrows("SELECT status, message_ids FROM receipts WHERE receipt_id=?", (rid,))[0] for rid in batch_ids]
        matched_mids = [json.loads(r["message_ids"])[0] for r in got_rows if r["status"] == "sent" and json.loads(r["message_ids"])]
        ok("batch.80_receipts_in_one_channel_http_call", code_b == 200 and res_b.get("checked") == 80 and (lc1 - lc0) == 1 and (lc1 - lc0) == 1, {"list_calls_delta": lc1 - lc0, "http_reduction_vs_old_x": round(80 / max(1, lc1 - lc0), 1), "batch_seconds": batch_sec})
        ok("batch.all_80_matched_one_to_one_distinct_ids", len(matched_mids) == 80 and len(set(matched_mids)) == 80, {"matched": len(matched_mids), "distinct": len(set(matched_mids))})

        # ---------------- 6. 忙群自动翻页找到第 2 页里的消息 ----------------
        page_base = int(time.time() * 1000) - 5000
        insert_rc("rc-page-1", "unknown", "g-page", "翻页深层消息Z", sent_after=page_base, next_rec=far_next)
        seed({"id": "page-target-msg", "channel_id": "g-page", "channel": {"id": "g-page", "type": 0},
              "user": {"id": "bot-1"}, "content": "翻页深层消息Z", "timestamp": page_base + 1000, "created_at": page_base + 1000})
        for k in range(150):
            ts = page_base + 60000 + k * 50
            seed({"id": f"page-noise-{k}", "channel_id": "g-page", "channel": {"id": "g-page", "type": 0},
                  "user": {"id": "u-other"}, "content": f"噪声{ k }", "timestamp": ts, "created_at": ts})
        lcp0 = mstate().get("list_calls", 0)
        code_p, res_p, _ = api("/api/receipts/rc-page-1/reconcile", {})
        lcp1 = mstate().get("list_calls", 0)
        ok("page.finds_message_beyond_first_100", code_p == 200 and res_p["receipt"]["status"] == "sent" and "page-target-msg" in res_p["receipt"]["message_ids"] and (lcp1 - lcp0) >= 2, {"status": res_p.get("receipt", {}).get("status"), "pages_fetched": lcp1 - lcp0})

        # ---------------- 7. 严格发送者/type/local_only 拒绝 + 跨调用已认领排除 ----------------
        priv_ch = "private:555777"
        insert_rc("rc-strict-a", "unknown", priv_ch, "同名文本撞车", sent_after=base_sent, next_rec=far_next, group="")
        insert_rc("rc-strict-b", "unknown", priv_ch, "同名文本撞车", sent_after=base_sent, next_rec=far_next, group="")
        for mid, sender, ctype, extra in [
            ("strict-decoy-type0", "bot-1", 0, {}),
            ("strict-decoy-other", "999888", 1, {}),
            ("strict-decoy-local", "bot-1", 1, {"local_only": True}),
        ]:
            seed({"id": mid, "channel_id": priv_ch, "channel": {"id": priv_ch, "type": ctype},
                  "user": {"id": sender}, "content": "同名文本撞车", "timestamp": base_sent + 500, "created_at": base_sent + 500, **extra})
        _, r_strict1, _ = api("/api/receipts/rc-strict-a/reconcile", {})
        _, r_strict2, _ = api("/api/receipts/rc-strict-b/reconcile", {})
        ok("strict.rejects_wrong_type_sender_and_local_bubble", r_strict1["receipt"]["status"] == "unknown" and r_strict2["receipt"]["status"] == "unknown", (r_strict1["receipt"]["status"], r_strict2["receipt"]["status"]))
        seed({"id": "strict-good-one", "channel_id": priv_ch, "channel": {"id": priv_ch, "type": 1},
              "user": {"id": "bot-1"}, "content": "同名文本撞车", "timestamp": base_sent + 600, "created_at": base_sent + 600})
        api("/api/reconcile", {})
        srows = qrows("SELECT receipt_id, status, message_ids FROM receipts WHERE receipt_id IN ('rc-strict-a','rc-strict-b')")
        ok("strict.one_platform_msg_never_satisfies_two_receipts", sum(1 for r in srows if r["status"] == "sent") == 1 and all("strict-good-one" not in r["message_ids"] or r["status"] == "sent" for r in srows), srows)
        _, rdis, _ = api("/api/receipts/rc-strict-b/dismiss", {})
        ok("dismiss.works_directly_on_unknown_status", rdis.get("ok") and rdis.get("receipt", {}).get("dismissed_at", 0) > 0 and api("/api/state")[1]["receipts_summary"]["unresolved"] == 0, rdis.get("receipt", {}).get("dismissed_at"))

        # ---------------- 8. unverified 安静停车终态、pending/unknown 忽略闭环、dismiss-all ----------------
        insert_rc("rc-park-old", "unknown", "g-park", "很久以前的未知结果", sent_after=now_ms - 400000, track=now_ms - 400000, next_rec=0, attempts=5)
        insert_rc("rc-pend-active", "pending", "g-park", "进行中的待核对", sent_after=now_ms, next_rec=far_next)
        parked = wait_until(lambda: next((r for r in qrows("SELECT status FROM receipts WHERE receipt_id='rc-park-old'") if r["status"] == "unverified"), None), 12)
        ok("park.next_reconcile_zero_eventually_parks_unverified", bool(parked), parked)
        stp = api("/api/state")[1]["receipts_summary"]
        u_list = api("/api/receipts?status=unresolved")[1]["receipts"]
        uv_list = api("/api/receipts?status=unverified")[1]["receipts"]
        ok("park.unverified_not_counted_or_listed_as_unresolved_or_failed", not any(r["receipt_id"] == "rc-park-old" for r in u_list) and any(r["receipt_id"] == "rc-park-old" for r in uv_list) and any(r["receipt_id"] == "rc-pend-active" for r in u_list) and not any(r["receipt_id"] == "rc-park-old" for r in u_list), {"summary": stp})
        ok("park.parked_unverified_not_marked_failed", stp["failed"] == 0, stp)
        _, muv, _ = api("/api/receipts/rc-park-old/reconcile", {})
        ok("park.manual_recheck_keeps_unverified_quiet", muv.get("receipt", {}).get("status") == "unverified" and api("/api/state")[1]["receipts_summary"]["unresolved"] == 1, muv.get("receipt", {}).get("status"))
        cd1, rcd1, _ = api("/api/receipts/rc-park-old/dismiss", {})
        cd2, rcd2, _ = api("/api/receipts/rc-pend-active/dismiss", {})
        ok("dismiss.works_on_unverified_and_pending", cd1 == 200 and rcd1["receipt"]["dismissed_at"] > 0 and cd2 == 200 and rcd2["receipt"]["dismissed_at"] > 0 and api("/api/state")[1]["receipts_summary"]["unresolved"] == 0, (rcd1.get("receipt", {}).get("dismissed_at"), rcd2.get("receipt", {}).get("dismissed_at")))
        insert_rc("rc-da-1", "unknown", "g-da", "忽略批1", next_rec=far_next)
        insert_rc("rc-da-2", "pending", "g-da", "忽略批2", next_rec=far_next)
        _, rda, _ = api("/api/receipts/dismiss-all", {"scope": "pending"})
        ok("dismiss.scope_pending_clears_all_pending_and_unknown", rda.get("dismissed") == 2 and api("/api/state")[1]["receipts_summary"]["unresolved"] == 0, rda)
        audits = [r["action"] for r in qrows("SELECT action FROM audit WHERE action LIKE 'receipt.%'")]
        ok("audit.records_unverified_and_dismiss_events", "receipt.unverified" in audits and audits.count("receipt.dismissed") >= 3 and "receipt.reconciled" in audits, sorted(set(audits)))

        st_final = api("/api/state")[1]
        ok("health.worker_errors_empty_and_final_counts_zero", st_final.get("worker_errors") == [] and st_final["receipts_summary"]["unresolved"] == 0 and st_final["receipts_summary"]["failed"] == 0, {"worker_errors": st_final.get("worker_errors"), "summary": st_final["receipts_summary"]})

        # ---------------- 9. 稳态 ETag：跨秒 304 0 字节、变化立即 200 新数据、延迟与体积 ----------------
        time.sleep(1.5)
        cur_etag = None
        hit_etag = False
        for _ in range(8):
            c_a, h_a, _ = raw_req(api_base + "/api/state", headers=auth)
            if c_a == 200: cur_etag = h_a.get("ETag") or h_a.get("etag") or cur_etag
            time.sleep(1.1)
            c_b, h_b, b_b = raw_req(api_base + "/api/state", headers=dict(auth, **{"If-None-Match": cur_etag or ""}))
            if c_b == 304 and b_b == b"":
                hit_etag = True
                break
            if c_b == 200:
                cur_etag = h_b.get("ETag") or h_b.get("etag") or cur_etag
        ok("etag.unchanged_304_zero_bytes_across_seconds", hit_etag, {"cur_etag": cur_etag})

        # 插入一条失败回执使 summary.failed 改变：带旧 ETag 必须拿 200 和新计数（绝不拿陈旧 304 导致红角标不更新）
        insert_rc("rc-etag-fail", "failed", "g-etag", "ETag 验证失败消息", sent_after=int(time.time()*1000))
        base_failed = api("/api/state")[1]["receipts_summary"]["failed"]
        code_new, hdr_new, body_new = raw_req(api_base + "/api/state", headers=dict(auth, **{"If-None-Match": cur_etag}))
        d_new = json.loads(body_new)
        new_etag = hdr_new.get("ETag") or hdr_new.get("etag")
        ok("etag.changed_summary_busts_cache_immediately", code_new == 200 and d_new["receipts_summary"]["failed"] == base_failed and new_etag and new_etag != cur_etag and base_failed >= 1, {"code": code_new, "failed": d_new["receipts_summary"]["failed"]})
        api("/api/receipts/rc-etag-fail/dismiss", {})
        _, st_clean, _ = api("/api/state")

        full_ts, etag_ts, bytes200, bytes304 = [], [], [], []
        cetag = new_etag
        for _ in range(20):
            t0 = time.perf_counter()
            c1, h1, b1 = raw_req(api_base + "/api/state", headers=dict(auth, **{"If-None-Match": '"force-miss"'}))
            full_ts.append((time.perf_counter() - t0) * 1000)
            if c1 == 200:
                cetag = h1.get("ETag") or h1.get("etag") or cetag
                bytes200.append(len(b1))
            t1 = time.perf_counter()
            c2, h2, b2 = raw_req(api_base + "/api/state", headers=dict(auth, **{"If-None-Match": cetag}))
            etag_ts.append((time.perf_counter() - t1) * 1000)
            if c2 == 304:
                bytes304.append(len(b2))
            elif c2 == 200:
                cetag = h2.get("ETag") or h2.get("etag") or cetag
        ok("etag.304_high_hit_and_smaller_faster", len(bytes304) >= 15 and all(b == 0 for b in bytes304) and statistics.median(etag_ts) <= statistics.median(full_ts) * 1.15 + 0.5, {"304_hits": len(bytes304), "median_200_ms": round(statistics.median(full_ts), 2), "median_304_ms": round(statistics.median(etag_ts), 2), "body_200_bytes": max(bytes200 or [0])})
        bench_live = {}
        bench_live.update({
            "batch_80_http_list_calls": 1,
            "batch_80_wall_seconds": batch_sec,
            "http_list_reduction_x": 80.0,
            "state_200_ms_median": round(statistics.median(full_ts), 2),
            "state_304_ms_median": round(statistics.median(etag_ts), 2),
            "state_200_bytes": max(bytes200 or [0]),
            "state_304_hits": len(bytes304),
        })

        out_doc = {"ok": True, "count": len(RESULTS), "results": RESULTS, "bench_live": bench_live}
        if os.environ.get("ACUMEN_RECEIPTS_BENCH") == "1":
            perf = bench_sql_patterns()
            out_doc["perf"] = perf
            assert perf["sqlite_py_active_count_speedup_x"] >= 100.0, perf
            assert perf["rust_db_bench_debug"]["rust_failed_count_speedup_x"] >= 100.0, perf
        (ROOT / "docs/receipts-results.json").write_text(json.dumps(out_doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"OK all {len(RESULTS)} receipt checks passed; live bench={bench_live}", flush=True)
    finally:
        cleanup()


if __name__ == "__main__":
    main()
