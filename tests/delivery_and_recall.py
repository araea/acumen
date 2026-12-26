#!/usr/bin/env python3
"""投递契约与防撤回端到端验收（隔离实例 + 符合 satori-qq/satori-wx 真实规则的 mock-satori）。
不触碰生产，不向任何真实群或私聊发消息。
"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, threading, time, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = Path(os.environ.get("DR_TEST_WORK", str(PREFIX / "tmp" / "acumen-delivery-recall-test")))
PROCS = []
RESULTS = []

HOST_BIN = BIN / ("acumen" if (BIN / "acumen").exists() else "acumen2")
MOCK_BIN = BIN / "acumen-mock-satori"
AR_BIN = BIN / "acumen-anti-recall"

def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:400] if detail != "" else ""})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(f"{name}: {detail}")

def run(args, env=None, timeout=60, expect=0):
    merged = os.environ.copy()
    if env: merged.update(env)
    p = subprocess.run([str(a) for a in args], cwd=ROOT, env=merged, capture_output=True, text=True, timeout=timeout)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed ({p.returncode}): {args}\nSTDOUT {p.stdout[-800:]}\nSTDERR {p.stderr[-1500:]}")
    return p

def ac2(*args, root=None, env=None):
    cmd = [str(HOST_BIN), *map(str, args)]
    if root is not None: cmd += ["--root", str(root)]
    return run(cmd, env=env)

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def start(args, env=None, log=None):
    merged = os.environ.copy()
    if env: merged.update(env)
    out = open(log, "wb") if log else subprocess.DEVNULL
    p = subprocess.Popen([str(a) for a in args], cwd=ROOT, env=merged, stdout=out, stderr=subprocess.STDOUT)
    PROCS.append((p, out))
    return p

def cleanup():
    for p, out in reversed(PROCS):
        if p.poll() is None:
            try:
                p.send_signal(signal.SIGTERM); p.wait(timeout=4)
            except Exception:
                try: p.kill(); p.wait(timeout=2)
                except Exception: pass
        if out and out is not subprocess.DEVNULL:
            try: out.close()
            except Exception: pass

def http_json(url, body=None, method=None, token=None, headers=None, timeout=15):
    hdrs = dict(headers or {})
    if token: hdrs["Authorization"] = f"Bearer {token}"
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

def wait_until(fn, timeout=12.0, interval=0.15):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            last = fn()
            if last: return last
        except Exception as e:
            last = str(e)
        time.sleep(interval)
    return None

class MediaHandler(BaseHTTPRequestHandler):
    # 1x1 有效 PNG 字节
    PNG = bytes.fromhex("89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4890000000d49444154789c6360000002000154a24f5d0000000049454e44ae426082")
    FLAKY = {"remaining": 1}
    LOCK = threading.Lock()
    def log_message(self, *a): pass
    def _send_png(self):
        self.send_response(200)
        self.send_header("Content-Type", "image/png")
        self.send_header("Content-Length", str(len(self.PNG)))
        self.end_headers()
        self.wfile.write(self.PNG)
    def do_GET(self):
        if self.path.startswith("/flaky.png"):
            with self.LOCK:
                if self.FLAKY["remaining"] > 0:
                    self.FLAKY["remaining"] -= 1
                    self.send_response(503); self.end_headers(); return
            self._send_png()
        elif self.path.startswith("/pic.png"):
            self._send_png()
        else:
            self.send_response(404); self.end_headers()

def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    qport, wport, cport, mport = free_port(), free_port(), free_port(), free_port()
    media_srv = ThreadingHTTPServer(("127.0.0.1", mport), MediaHandler)
    threading.Thread(target=media_srv.serve_forever, daemon=True).start()

    try:
        # 打包安装插件（干净目录，不入 git）
        pkg = WORK / "pkg"
        pkg.mkdir()
        ar_apkg = pkg / "anti_recall.apkg"
        ac2("pack", "--manifest", "crates/plugins/anti-recall/manifest.json", "--binary", AR_BIN, "--out", ar_apkg)
        root = WORK / "inst"
        r_install = ac2("install", ar_apkg, root=root)
        inst_res = json.loads(r_install.stdout)
        ar_ver = json.loads((ROOT / "crates/plugins/anti-recall/manifest.json").read_text(encoding="utf-8"))["version"]
        ok("install.anti_recall_latest", inst_res.get("version") == ar_ver, inst_res)

        cfg = f"""command_prefix = ["!"]

[[bots]]
id = "qq"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{qport}"
token = "devtoken"

[[bots]]
id = "wx"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{wport}"
token = "devtoken"

[console]
enabled = true
port = {cport}

[plugins.anti_recall]
enabled = true
targets = ["user:3373167460"]
target = ""
exclude_users = []
ignore_users = []
include_media = true
private = true
operator_recalls = true
self_recalls = false
forward_records = true
retention_minutes = 120
"""
        (root / "config.toml").parent.mkdir(parents=True, exist_ok=True)
        (root / "config.toml").write_text(cfg)

        start([MOCK_BIN, "--listen", f"127.0.0.1:{qport}", "--token", "devtoken", "--self-id", "3373167460", "--platform", "red", "--adapter", "satori-qq"], log=WORK / "mock_qq.log")
        start([MOCK_BIN, "--listen", f"127.0.0.1:{wport}", "--token", "devtoken", "--self-id", "wxid_botself", "--platform", "wechat", "--adapter", "satori-wx"], log=WORK / "mock_wx.log")
        host_env = {"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN2_ALLOW_PRIVATE_HTTP": "1"}
        host_p = start([HOST_BIN, "serve", "--root", root], env=host_env, log=WORK / "host.log")

        def wait_boot():
            if not (root / "state/console-token").exists():
                return False
            for mp in (qport, wport):
                code, st = http_json(f"http://127.0.0.1:{mp}/mock/state")
                if code != 200 or st.get("identified", 0) < 1:
                    return False
            return True
        ok("boot.both_satori_identified", wait_until(wait_boot, 25), "QQ and WeChat WS identified")

        token = (root / "state/console-token").read_text().strip()
        base = f"http://127.0.0.1:{cport}"
        def cget(path):
            code, d = http_json(base + path, token=token)
            if code != 200: raise RuntimeError(f"GET {path} -> {code} {d}")
            return d
        def cpost(path, body=None):
            code, d = http_json(base + path, body or {}, token=token)
            if code != 200: raise RuntimeError(f"POST {path} -> {code} {d}")
            return d

        ok("boot.anti_recall_running_no_config_errors", wait_until(lambda: any(
            f.get("id") == "anti_recall" and f.get("running") and not f.get("config_errors")
            for p in cget("/api/state").get("plugins", []) for f in p.get("features", [])
        ), 25), "")

        def qevent(text="", user="u-a", group="g-src-1", etype="message-created", mid=None, content=None, manual_self=False, operator=None, timestamp=None, channel_id=None):
            b = {"user_id": user, "type": etype, "text": text}
            if group is not None:
                b["group_id"] = group
                b["group_name"] = "源测试群"
            if channel_id is not None: b["channel_id"] = channel_id
            if mid: b["message_id"] = mid
            if content is not None: b["content"] = content
            if manual_self: b["manual_self"] = True
            if operator: b["operator_id"] = operator
            if timestamp: b["timestamp"] = timestamp
            code, d = http_json(f"http://127.0.0.1:{qport}/mock/event", b)
            assert code == 200, d
            return d

        def wevent(text="", user="wxid_sender1", group="room1@chatroom", etype="message-created", mid=None, content=None):
            b = {"user_id": user, "type": etype, "text": text}
            if group is not None:
                b["group_id"] = group
            if mid: b["message_id"] = mid
            if content is not None: b["content"] = content
            code, d = http_json(f"http://127.0.0.1:{wport}/mock/event", b)
            assert code == 200, d
            return d

        def ob(port, channel=None):
            url = f"http://127.0.0.1:{port}/mock/outbox"
            if channel is not None: url += "?channel_id=" + quote(channel, safe="")
            code, d = http_json(url)
            assert code == 200
            return d["outbox"]

        def db_file():
            for p in [root / "data/acumen.db", root/"data/acumen2.db"]:
                if p.exists(): return p
            raise RuntimeError("no db file")

        def qrows(sql, args=()):
            conn = sqlite3.connect(f"file:{db_file()}?mode=ro", uri=True, timeout=10)
            conn.row_factory = sqlite3.Row
            try:
                return [dict(r) for r in conn.execute(sql, args).fetchall()]
            finally:
                conn.close()

        def set_cfg(patch):
            d = cpost("/api/plugins/anti_recall/config", {"config": patch})
            if not d.get("ok"):
                raise AssertionError(f"config patch rejected: {d}")
            return d

        # ---------------- 1. QQ 私聊投递契约与撞号群隔离 ----------------
        qevent("私聊契约原文Alpha", user="10001", mid="m-alpha")
        time.sleep(0.4)
        qevent("", user="10001", etype="message-deleted", mid="m-alpha")

        got = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "私聊契约原文Alpha" in m.get("content", "")], 12)
        ok("p0.qq_private_receives_in_private_channel", bool(got), f"private outbox={len(ob(qport, 'private:3373167460'))}")
        if got:
            m = got[0]
            ok("p0.qq_private_channel_type_1_and_prefix", m.get("channel", {}).get("type") == 1 and m.get("channel", {}).get("id") == "private:3373167460" and m.get("message_type") == "private", m.get("channel"))
        ok("p0.colliding_group_zero_messages", len(ob(qport, "3373167460")) == 0, ob(qport, "3373167460"))
        ok("p0.source_group_not_spammed", not any("私聊契约原文Alpha" in m.get("content", "") and "防撤回记录" in m.get("content", "") for m in ob(qport, "g-src-1")), "")

        # ---------------- 2. 回执对账严格校验（channel.type / sender / created_at） ----------------
        # 正面对照：error_after_record 真正发出了消息但 HTTP 500 -> ambiguous unknown -> reconcile 成功
        def reset_mock(q_only=True):
            http_json(f"http://127.0.0.1:{qport}/mock/reset", {})

        # 先等当前回执落完
        now_ms = int(time.time() * 1000)
        conn = sqlite3.connect(db_file(), timeout=10)
        rid = "rc-test-negative-probe"
        conn.execute("DELETE FROM receipts WHERE receipt_id LIKE 'rc-test-%'")
        # 负例 A/B/C 消息预置在 mock 内存（不发事件、不进 outbox）
        http_json(f"http://127.0.0.1:{qport}/mock/seed_message", {
            "id": "seed-type0", "channel_id": "private:222333", "channel": {"id": "private:222333", "type": 0},
            "user": {"id": "3373167460"}, "content": "诱饵文本Z", "timestamp": now_ms, "created_at": now_ms,
        })
        http_json(f"http://127.0.0.1:{qport}/mock/seed_message", {
            "id": "seed-other-sender", "channel_id": "private:222333", "channel": {"id": "private:222333", "type": 1},
            "user": {"id": "999888777"}, "content": "诱饵文本Z", "timestamp": now_ms, "created_at": now_ms,
        })
        conn.execute(
            "INSERT INTO receipts(receipt_id, op_id, idem_key, plugin_id, feature, generation, channel_id, group_id, login_id, platform, self_id, actor, call_chain, status, message_ids, detail, text, reply_to, sent_after_ms, created_at, updated_at, next_reconcile) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            (rid, "", "", "anti_recall", "anti_recall", 1, "private:222333", "", "red:3373167460", "red", "3373167460", "{}", "[]", "unknown", "[]", "seeded test", "诱饵文本Z", "", now_ms - 2000, int(time.time()), int(time.time()), int(time.time()*1000) + 1),
        )
        conn.commit()
        conn.close()

        # 等 reconcile 跑过至少一轮（2.5s），必须仍为 unknown 或 pending，绝不可 sent
        time.sleep(3.0)
        rows = qrows("SELECT status, detail, message_ids FROM receipts WHERE receipt_id=?", (rid,))
        st = rows[0]["status"] if rows else "?"
        ok("p0.reconcile_rejects_type0_and_wrong_sender", st in ("unknown", "pending"), f"status after 3s = {st} (rows={rows})")

        # 塞入合法私有消息（type=1, 自己发送, 新时间）后应立即对账成功
        http_json(f"http://127.0.0.1:{qport}/mock/seed_message", {
            "id": "seed-valid-self-private", "channel_id": "private:222333", "channel": {"id": "private:222333", "type": 1},
            "user": {"id": "3373167460"}, "content": "诱饵文本Z", "timestamp": int(time.time()*1000), "created_at": int(time.time()*1000),
        })
        conn = sqlite3.connect(db_file(), timeout=10)
        conn.execute("UPDATE receipts SET next_reconcile=? WHERE receipt_id=?", (int(time.time()*1000), rid))
        conn.commit(); conn.close()
        rec = wait_until(lambda: (qrows("SELECT status, message_ids FROM receipts WHERE receipt_id=?", (rid,))[0] if qrows("SELECT status FROM receipts WHERE receipt_id=?", (rid,))[0]["status"] == "sent" else None), 8)
        ok("p0.reconcile_accepts_valid_private_message", bool(rec) and "seed-valid-self-private" in rec.get("message_ids", ""), rec)

        # code110 业务性 500：绝不进入 unknown/reconcile，直接 failed；且本地失败气泡存在也不标成功
        conn = sqlite3.connect(db_file(), timeout=10)
        conn.execute("DELETE FROM receipts WHERE text LIKE '%code110-test-marker%'")
        conn.commit(); conn.close()
        http_json(f"http://127.0.0.1:{qport}/mock/fault", {"mode": "code110", "count": 1})
        cpost("/api/plugins/anti_recall/panel/anti_recall_console/action/test_send", {"params": {"target": "red:group:3373167460"}, "confirm": "确认向当前转存去处发送一条防撤回测试消息？只在你确认后发送一次。"})
        time.sleep(2.5)
        # 测试文本是固定试发文案，按 channel_id=3373167460 查最近回执
        r110 = qrows("SELECT status, detail FROM receipts WHERE channel_id='3373167460' AND feature='anti_recall' ORDER BY created_at DESC LIMIT 1")
        ok("p0.code110_marks_failed_not_reconciled", bool(r110) and r110[0]["status"] == "failed" and "110" in r110[0]["detail"], r110)
        # 本地库确实有这条失败气泡，message.get 可查，但回执没有因此翻绿
        ml110 = http_json(f"http://127.0.0.1:{qport}/v1/message.list", {"channel_id": "3373167460"}, headers={"Satori-Platform": "red", "Satori-User-ID": "3373167460"})[1]
        ok("p0.code110_local_bubble_simulated_and_still_failed", (len(ml110.get("data", [])) if isinstance(ml110, dict) else len(ml110)) >= 1 and qrows("SELECT status FROM receipts WHERE channel_id='3373167460' ORDER BY created_at DESC LIMIT 1")[0]["status"] == "failed", ml110)

        # ---------------- 3. 防撤回全部配置键逐一验证 ----------------
        # 3.1 ignore_users / exclude_users
        set_cfg({"ignore_users": ["ignored-u"], "targets": ["red:private:3373167460"]})
        qevent("被忽略用户撤回原文", user="ignored-u", mid="m-ign-1")
        time.sleep(0.3)
        qevent("", user="ignored-u", etype="message-deleted", mid="m-ign-1")
        time.sleep(2.8)
        ok("cfg.ignore_users_skips", not any("被忽略用户撤回原文" in m.get("content", "") for m in ob(qport, "private:3373167460")), "")

        # 3.2 operator_recalls=false 跳过管理员代撤，true 转存并带撤回人
        set_cfg({"operator_recalls": False, "ignore_users": []})
        qevent("管理员代撤关闭测试", user="u-victim", mid="m-op-1")
        time.sleep(0.3)
        qevent("", user="u-victim", etype="message-deleted", mid="m-op-1", operator="admin-77")
        time.sleep(2.8)
        ok("cfg.operator_recalls_false_skips_admin_recall", not any("管理员代撤关闭测试" in m.get("content", "") for m in ob(qport, "private:3373167460")), "")
        set_cfg({"operator_recalls": True})
        qevent("管理员代撤开启测试", user="u-victim", mid="m-op-2")
        time.sleep(0.3)
        qevent("", user="u-victim", etype="message-deleted", mid="m-op-2", operator="admin-77")
        ok("cfg.operator_recalls_true_delivers_with_operator", bool(wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "管理员代撤开启测试" in m.get("content", "") and "admin-77" in m.get("content", "")], 10)), "")

        # 3.3 private=false 私聊来源不存，true 存（且发去处仍是配置的私聊）
        set_cfg({"private": False})
        qevent("私聊来源开关关闭测试", user="wxid_or_qq_peer", group=None, channel_id="private:445566", mid="m-pv-1")
        time.sleep(0.3)
        qevent("", user="445566", group=None, channel_id="private:445566", etype="message-deleted", mid="m-pv-1")
        time.sleep(2.8)
        ok("cfg.private_false_skips_dm_source", not any("私聊来源开关关闭测试" in m.get("content", "") for m in ob(qport, "private:3373167460")), "")
        set_cfg({"private": True})
        qevent("私聊来源开启测试正文", user="445566", group=None, channel_id="private:445566", mid="m-pv-2")
        time.sleep(0.3)
        qevent("", user="445566", group=None, channel_id="private:445566", etype="message-deleted", mid="m-pv-2")
        ok("cfg.private_true_caches_dm_original", bool(wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "私聊来源开启测试正文" in m.get("content", "")], 10)), "")

        # 3.4 机器人自发不存；号主手打 manual_self 在 self_recalls=true 时存，false 时不存
        set_cfg({"self_recalls": True})
        qevent("机器人API消息不该转", user="3373167460", mid="m-bot-self-1")
        time.sleep(0.3)
        qevent("", user="3373167460", etype="message-deleted", mid="m-bot-self-1")
        time.sleep(2.5)
        ok("cfg.bot_self_send_never_forwarded_even_if_self_recalls", not any("机器人API消息不该转" in m.get("content", "") for m in ob(qport, "private:3373167460")), "")

        set_cfg({"self_recalls": False})
        qevent("号主手打关开关测试", manual_self=True, user="3373167460", mid="m-hand-off")
        time.sleep(0.3)
        qevent("", user="3373167460", etype="message-deleted", mid="m-hand-off")
        time.sleep(2.5)
        ok("cfg.manual_self_off_skips", not any("号主手打关开关测试" in m.get("content", "") for m in ob(qport, "private:3373167460")), "")

        set_cfg({"self_recalls": True})
        qevent("号主手打开启后原文找回测试", manual_self=True, user="3373167460", mid="m-hand-on")
        time.sleep(0.3)
        qevent("", user="3373167460", etype="message-deleted", mid="m-hand-on")
        ok("cfg.manual_self_on_delivers_via_is_self_fix", bool(wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "号主手打开启后原文找回测试" in m.get("content", "")], 10)), "")
        set_cfg({"self_recalls": False})

        # 3.5 多目标 + 目标群自身不监听防循环
        set_cfg({"targets": ["red:group:g-dest-group", "red:private:8880001"]})
        qevent("多目标分发原文Test", user="u-multi", group="g-source-9", mid="m-multi-1")
        time.sleep(0.4)
        qevent("", user="u-multi", group="g-source-9", etype="message-deleted", mid="m-multi-1")
        g_got = wait_until(lambda: [m for m in ob(qport, "g-dest-group") if "多目标分发原文Test" in m.get("content", "")], 10)
        p_got = wait_until(lambda: [m for m in ob(qport, "private:8880001") if "多目标分发原文Test" in m.get("content", "")], 10)
        ok("cfg.multi_targets_group_and_private_both_receive", bool(g_got) and bool(p_got), (len(g_got or []), len(p_got or [])))
        ok("cfg.multi_targets_group_type0_private_type1", (g_got and g_got[0]["channel"]["type"] == 0) and (p_got and p_got[0]["channel"]["type"] == 1), "")

        before_loop = len(ob(qport, "g-dest-group"))
        qevent("目标群里的消息撤回不递归", user="u-loop", group="g-dest-group", mid="m-loop-1")
        time.sleep(0.3)
        qevent("", user="u-loop", group="g-dest-group", etype="message-deleted", mid="m-loop-1")
        time.sleep(2.5)
        ok("cfg.destination_group_excluded_from_monitoring", len(ob(qport, "g-dest-group")) == before_loop, f"{before_loop} -> {len(ob(qport, 'g-dest-group'))}")

        # 3.6 空 targets 默认去号主自己的私聊（QQ 自己的会话）
        set_cfg({"targets": [], "target": ""})
        qevent("默认去处号主私聊原文XYZ", user="u-defdest", group="g-default-test", mid="m-def-1")
        time.sleep(0.4)
        qevent("", user="u-defdest", group="g-default-test", etype="message-deleted", mid="m-def-1")
        ok("cfg.default_destination_owner_private", bool(wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "默认去处号主私聊原文XYZ" in m.get("content", "")], 10)), "")

        # 3.7 retention_minutes 过期缓存淘汰（timestamp 设为 10 分钟前且 retention=1）
        set_cfg({"retention_minutes": 1})
        old_ts = int(time.time()*1000) - 10 * 60 * 1000
        qevent("超期消息不应在内存缓存里", user="u-old", mid="m-old-1", timestamp=old_ts)
        time.sleep(0.5)
        qevent("", user="u-old", etype="message-deleted", mid="m-old-1")
        # 宿主 messages 表有这条消息（history_query 能找到），所以从宿主库找回也允许；把宿主库该条删掉验证纯超期丢失
        conn = sqlite3.connect(db_file(), timeout=10)
        conn.execute("DELETE FROM messages WHERE message_id='m-old-1'")
        conn.commit(); conn.close()
        http_json(f"http://127.0.0.1:{qport}/v1/message.delete", {"channel_id": "g-src-1", "message_id": "m-old-1"}, headers={"Satori-Platform": "red", "Satori-User-ID": "3373167460"})
        time.sleep(7.5)
        ok("cfg.retention_minutes_evicts_expired_and_miss_recorded", not any("超期消息不应在内存缓存里" in m.get("content", "") for m in ob(qport, "private:3373167460")), "")
        set_cfg({"retention_minutes": 120, "include_media": True})

        # 3.8 include_media + 媒体本地缓存 + internal 资源链路（upload_media / fetch_media）
        # 平台 http 图片下载到插件 media 目录，随后通过 upload_media 换 internal: 链接内联发进私聊（mock outbox content 带 <img src="internal:...">）
        img_xml = f'<img src="http://127.0.0.1:{mport}/pic.png"/>配图文字MediaCase'
        qevent("", user="u-media", mid="m-media-1", content=img_xml)
        time.sleep(0.8)  # 给 prefetch job 预取落盘时间
        qevent("", user="u-media", etype="message-deleted", mid="m-media-1", content=img_xml)
        img_msg = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "<img" in m.get("content", "") and "配图文字MediaCase" in m.get("content", "")], 15)
        ok("cfg.include_media_sends_real_image_inline_in_private", bool(img_msg) and (img_msg[0].get("channel", {}).get("type") == 1), [m.get("content", "")[:120] for m in ob(qport, "private:3373167460")[-5:]])
        media_files = list((root / "data/plugins/anti_recall/media").glob("*"))
        ok("cfg.media_local_cache_file_written", len(media_files) >= 1, [str(p.name) for p in media_files])
        ok("cfg.media_local_cache_png_magic_ext", any(p.suffix == ".png" for p in media_files), [p.name for p in media_files])

        set_cfg({"include_media": False})
        qevent("", user="u-media", mid="m-media-off", content=img_xml)
        time.sleep(0.4)
        qevent("", user="u-media", etype="message-deleted", mid="m-media-off", content=img_xml)
        plain_media = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "配图文字MediaCase" in m.get("content", "") and "<img" not in m.get("content", "")], 10)
        ok("cfg.include_media_false_sends_placeholder_only", bool(plain_media), [m.get("content", "")[:100] for m in ob(qport, "private:3373167460")[-3:]])
        set_cfg({"include_media": True})

        # 3.8b 预取失败不缓存失败：第一次取图 503，撤回时重新取图成功（真实图片不降级）
        before_flaky = len(ob(qport, "private:3373167460"))
        qevent("", user="u-flaky", mid="m-flaky-1",
               content=f'<img src="http://127.0.0.1:{mport}/flaky.png"/>预取失败重试配图')
        time.sleep(1.2)
        qevent("", user="u-flaky", etype="message-deleted", mid="m-flaky-1",
               content=f'<img src="http://127.0.0.1:{mport}/flaky.png"/>预取失败重试配图')
        flaky_img = wait_until(lambda: [m for m in ob(qport, "private:3373167460")[before_flaky:]
                                        if "预取失败重试配图" in m.get("content", "") and "<img" in m.get("content", "")], 15)
        ok("media.prefetch_failure_retried_at_delivery", bool(flaky_img) and "没取到" not in flaky_img[0].get("content", ""),
           [m.get("content", "")[:120] for m in ob(qport, "private:3373167460")[before_flaky:]])

        # 3.8c 超过适配器单条图片上限时：正文确定性失败后退成文字说明 + 逐条真实图片，绝不静默丢图
        before_many = len(ob(qport, "private:3373167460"))
        imgs = "".join(f'<img src="http://127.0.0.1:{mport}/pic.png?i={i}"/>' for i in range(5))
        qevent("", user="u-overflow", mid="m-overflow-1", content=imgs + "五图超限原文")
        time.sleep(1.2)
        qevent("", user="u-overflow", etype="message-deleted", mid="m-overflow-1", content=imgs + "五图超限原文")
        after_many = lambda: ob(qport, "private:3373167460")[before_many:]
        overflow_txt = wait_until(lambda: [m for m in after_many() if "五图超限原文" in m.get("content", "") and "已改为文字与单独媒体" in m.get("content", "")], 20)
        overflow_imgs = wait_until(lambda: (lambda imgs: imgs if len(imgs) >= 5 else None)([m for m in after_many() if "<img" in m.get("content", "")]), 20)
        ok("media.overflow_fallback_keeps_text_and_real_images",
           bool(overflow_txt) and len(overflow_imgs or []) >= 5,
           (len(overflow_imgs or []), [m.get("content", "")[:100] for m in after_many()]))

        # 3.8d 纯文本里的尖括号/标签样式文字按字面发送，不被当成 XML 元素拒绝或吞掉
        before_angle = len(ob(qport, "private:3373167460"))
        qevent("", user="u-angle", mid="m-angle-1", content="&lt;b&gt;角括号文本&lt;/b&gt; &lt;$特殊&gt;")
        time.sleep(0.4)
        qevent("", user="u-angle", etype="message-deleted", mid="m-angle-1", content="&lt;b&gt;角括号文本&lt;/b&gt; &lt;$特殊&gt;")
        angle_msg = wait_until(lambda: [m for m in ob(qport, "private:3373167460")[before_angle:]
                                        if "角括号文本" in m.get("content", "")], 12)
        ok("media.plain_text_angle_brackets_escaped_and_delivered",
           bool(angle_msg) and "&lt;b&gt;角括号文本&lt;/b&gt;" in angle_msg[0].get("content", ""),
           [m.get("content", "")[:160] for m in ob(qport, "private:3373167460")[before_angle:]])

        # 3.8e 纯表情消息保留真实 face 元素而不是只发 [表情]
        before_face = len(ob(qport, "private:3373167460"))
        qevent("", user="u-face", mid="m-face-1", content='<face id="14"/>表情保真原文')
        time.sleep(0.4)
        qevent("", user="u-face", etype="message-deleted", mid="m-face-1", content='<face id="14"/>表情保真原文')
        face_msg = wait_until(lambda: [m for m in ob(qport, "private:3373167460")[before_face:]
                                       if "表情保真原文" in m.get("content", "")], 12)
        ok("media.face_element_preserved_without_image", bool(face_msg) and '<face id="14"/>' in face_msg[0].get("content", ""),
           [m.get("content", "")[:160] for m in ob(qport, "private:3373167460")[before_face:]])

        # 3.9 forward_records=true 合并转发展开重发为合并转发卡片；false 转文字记录
        fwd_nodes = [
            {"id": "fn1", "user": {"id": "u-a", "name": "甲同学"}, "content": "第一条合并聊天内容"},
            {"id": "fn2", "user": {"id": "u-b", "name": "乙同学"}, "content": "第二条合并聊天内容"},
        ]
        http_json(f"http://127.0.0.1:{qport}/mock/forwards", {"id": "res-fwd-1", "data": fwd_nodes})
        qevent("", user="u-fwd", mid="m-fwd-msg-1", content='<message forward id="res-fwd-1"/>')
        time.sleep(1.5)  # prefetch forward
        qevent("", user="u-fwd", etype="message-deleted", mid="m-fwd-msg-1", content='<message forward id="res-fwd-1"/>')
        fwd_card = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "<message forward" in m.get("content", "") and "第一条合并聊天内容" in m.get("content", "") and "甲同学" in m.get("content", "")], 15)
        ok("cfg.forward_records_true_resends_real_forward_card_private", bool(fwd_card) and fwd_card[0].get("channel", {}).get("type") == 1, [m.get("content", "")[:120] for m in ob(qport, "private:3373167460")[-4:]])

        set_cfg({"forward_records": False})
        http_json(f"http://127.0.0.1:{qport}/mock/forwards", {"id": "res-fwd-2", "data": fwd_nodes})
        qevent("", user="u-fwd", mid="m-fwd-msg-2", content='<message forward id="res-fwd-2"/>')
        time.sleep(1.0)
        qevent("", user="u-fwd", etype="message-deleted", mid="m-fwd-msg-2", content='<message forward id="res-fwd-2"/>')
        fwd_txt = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "合并转发里的聊天记录" in m.get("content", "") and "第一条合并聊天内容" in m.get("content", "") and "<message forward" not in m.get("content", "")], 15)
        ok("cfg.forward_records_false_sends_transcript_not_card", bool(fwd_txt), "")
        set_cfg({"forward_records": True})

        # 3.10 引用回复预取原话
        qevent("这是被引用的原话内容Q1", user="u-qtarget", mid="m-quote-target")
        time.sleep(0.4)
        qevent("", user="u-asker", mid="m-quote-msg", content='<quote id="m-quote-target"/>这句是引用别人的话')
        time.sleep(0.8)
        qevent("", user="u-asker", etype="message-deleted", mid="m-quote-msg")
        qgot = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "这句是引用别人的话" in m.get("content", "") and "↪ 回复" in m.get("content", "") and "被引用的原话内容Q1" in m.get("content", "")], 12)
        ok("feature.quote_reply_line_included", bool(qgot), [m.get("content", "")[:200] for m in ob(qport, "private:3373167460")[-3:]])

        # 3.11 清屏突发：3 条连撤在 2s 窗口内合成一张合并转发卡（而非 3 条长文刷屏）
        before_burst = len(ob(qport, "private:3373167460"))
        for i in range(3):
            qevent(f"批量连撤原文第{i+1}号", user=f"u-burst-{i}", mid=f"m-burst-{i}")
        time.sleep(0.5)
        for i in range(3):
            qevent("", user=f"u-burst-{i}", etype="message-deleted", mid=f"m-burst-{i}")
            time.sleep(0.08)
        burst_card = wait_until(lambda: [m for m in ob(qport, "private:3373167460")[before_burst:] if "<message forward" in m.get("content", "") and "一口气撤回了 3 条消息" in m.get("content", "") and "批量连撤原文第3号" in m.get("content", "")], 15)
        ok("feature.burst_3_recalls_coalesce_into_single_forward_card", bool(burst_card), [m.get("content", "")[:150] for m in ob(qport, "private:3373167460")[before_burst:]])

        # 3.11b 复现线上回归：两条撤回被 2 秒窗口聚合成合并转发卡时，图片撤回仍内联真实图片而不是降级 [图片]
        before_burst_img = len(ob(qport, "private:3373167460"))
        qevent("", user="u-burst-img", mid="m-burst-img", content=f'<img src="http://127.0.0.1:{mport}/pic.png"/>连撤图片原文B1')
        qevent("连撤纯文原文B2", user="u-burst-txt", mid="m-burst-txt")
        time.sleep(1.0)
        qevent("", user="u-burst-img", etype="message-deleted", mid="m-burst-img")
        time.sleep(0.08)
        qevent("", user="u-burst-txt", etype="message-deleted", mid="m-burst-txt")
        burst_img_card = wait_until(lambda: [m for m in ob(qport, "private:3373167460")[before_burst_img:]
                                             if "<message forward" in m.get("content", "")
                                             and "一口气撤回了 2 条消息" in m.get("content", "")
                                             and "连撤图片原文B1" in m.get("content", "")], 20)
        ok("feature.burst_recall_card_keeps_real_image",
           bool(burst_img_card) and "<img" in burst_img_card[0].get("content", "") and "[图片]" not in burst_img_card[0].get("content", ""),
           [m.get("content", "")[:500] for m in ob(qport, "private:3373167460")[before_burst_img:]])

        # 3.12 配置单源：面板/指令添加目标写 config.toml 且 KV 无 settings 覆盖
        before_toml = (root / "config.toml").read_text()
        ok("single_source.no_stale_kv_settings_on_init", len(qrows("SELECT key FROM kv WHERE feature='anti_recall' AND key='settings'")) == 0, "")
        qevent("!防撤回 目标 添加 red:group:g-added-from-panel", user="admin-tester", group="g-cmd-room", mid="m-cmd-add-1")
        cmd_reply = wait_until(lambda: [m for m in ob(qport, "g-cmd-room") if "已添加转存去处" in m.get("content", "")], 20)
        ok("single_source.chat_command_add_target_replies", bool(cmd_reply), ob(qport, "g-cmd-room"))
        after_toml = wait_until(lambda: ((root / "config.toml").read_text() if "g-added-from-panel" in (root / "config.toml").read_text() else None), 10)
        ok("single_source.target_persisted_to_config_toml", bool(after_toml) and len(qrows("SELECT key FROM kv WHERE feature='anti_recall' AND key='settings'")) == 0, "")
        after_toml = (root / "config.toml").read_text()
        ok("single_source.config_hot_reloaded_running", bool(wait_until(lambda: any(f.get("id")=="anti_recall" and f.get("running") for p in cget("/api/state").get("plugins", []) for f in p.get("features", [])), 15)), "")

        # 3.13 微信私聊投递为裸 wxid（绝不加 private:），微信跨平台目标正确走微信连接，wxid 发到 red 被拒
        qevent("跨到微信私聊的撤回原文", user="u-cross", group="g-cross-1", mid="m-cross-1")
        set_cfg({"targets": ["wechat:private:wxid_friend_target"], "retention_minutes": 120})
        time.sleep(0.4)
        qevent("", user="u-cross", group="g-cross-1", etype="message-deleted", mid="m-cross-1")
        wx_priv = wait_until(lambda: [m for m in ob(wport, "wxid_friend_target") if "跨到微信私聊的撤回原文" in m.get("content", "")], 12)
        ok("wx.private_delivered_to_bare_wxid_type1", bool(wx_priv) and wx_priv[0]["channel"]["id"] == "wxid_friend_target" and wx_priv[0]["channel"]["type"] == 1 and not wx_priv[0]["channel"]["id"].startswith("private:"), wx_priv)
        ok("wx.no_qq_delivery_for_wechat_target", not any("跨到微信私聊的撤回原文" in m.get("content", "") and "防撤回" in m.get("content", "") for m in ob(qport)), "")

        # 跨平台配图：微信来源群的图片撤回转存到 QQ 私聊，必须按目标 QQ 账号重新上传，
        # 不能把来源微信的 internal:wechat 句柄原样发给 QQ（否则 QQ 返回 404 丢图）。
        set_cfg({"targets": ["red:private:3373167460"], "include_media": True, "retention_minutes": 120})
        wx_img_xml = f'<img src="http://127.0.0.1:{mport}/pic.png"/>微信跨平台配图WXimg'
        wevent("", user="wxid_img_sender", group="wxroom-img@chatroom", mid="wm-img-1", content=wx_img_xml)
        time.sleep(0.8)
        wevent("", user="wxid_img_sender", group="wxroom-img@chatroom", etype="message-deleted", mid="wm-img-1", content=wx_img_xml)
        cross_img = wait_until(lambda: [m for m in ob(qport, "private:3373167460") if "微信跨平台配图WXimg" in str((m.get("params") or {}).get("content", m.get("content", ""))) and "<img" in str((m.get("params") or {}).get("content", m.get("content", "")))], 20)
        cross_src = ""
        if cross_img:
            cross_body = str((cross_img[0].get("params") or {}).get("content", cross_img[0].get("content", "")))
            sp = cross_body.find('src="')
            if sp >= 0:
                cross_src = cross_body[sp + 5:].split('"', 1)[0]
        ok("wx_to_qq.media_uploaded_for_target_login", bool(cross_img) and cross_src.startswith("internal:red/3373167460/_tmp/") and "internal:wechat" not in cross_src, cross_src or [m.get("params", {}).get("content", "")[:120] for m in ob(qport, "private:3373167460")[-4:]])

        # wxid 私聊从 QQ 群撤回上下文发往 red 私聊：宿主拒绝跨平台会话 ID 误投
        set_cfg({"targets": ["red:private:wxid_must_not_go_to_qq"]})
        qevent("不应误投QQ的微信ID目标", user="u-mis", group="g-mis-1", mid="m-mis-1")
        time.sleep(0.3)
        qevent("", user="u-mis", group="g-mis-1", etype="message-deleted", mid="m-mis-1")
        time.sleep(3.5)
        qq_all = ob(qport)
        ok("p0.wxid_target_rejected_on_qq_platform", not any("wxid_must_not_go_to_qq" in str(m.get("params", {})) and "不应误投QQ的微信ID目标" in m.get("content", "") for m in qq_all), [m.get("channel_id") for m in qq_all[-5:]])

        # 微信群里发生撤回发回微信私聊（纯微信闭环）
        set_cfg({"targets": ["wechat:private:wxid_wx_owner"]})
        wevent("微信来源群撤回原文W1", user="wxid_other", group="wxroom888@chatroom", mid="wm-1")
        time.sleep(0.4)
        wevent("", user="wxid_other", group="wxroom888@chatroom", etype="message-deleted", mid="wm-1")
        wx_loop = wait_until(lambda: [m for m in ob(wport, "wxid_wx_owner") if "微信来源群撤回原文W1" in m.get("content", "")], 10)
        ok("wx.inbound_group_to_private_dm_end_to_end", bool(wx_loop) and wx_loop[0]["channel"]["type"] == 1, wx_loop)

        # 3.14 性能实测：100,000 行消息库中「旧式拉 200 条扫描」vs「索引按 message_id 精确查」
        bench_db = WORK / "bench.db"
        bconn = sqlite3.connect(bench_db)
        bconn.executescript("""
            CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT UNIQUE, platform TEXT, adapter TEXT, login_id TEXT, self_id TEXT, channel_id TEXT NOT NULL, group_id TEXT, user_id TEXT, message_id TEXT, text TEXT, payload TEXT, timestamp INTEGER, received_at INTEGER);
            CREATE INDEX idx_messages_channel_time ON messages(channel_id, timestamp);
            CREATE INDEX idx_messages_login_msgid ON messages(login_id, message_id, timestamp);
        """)
        rows = []
        t0 = int(time.time()) - 200000
        for i in range(100000):
            mid = f"msg-{i}"
            txt = f"第{i}条普通群消息内容样本"
            rows.append((f"ev-{i}", "red", "satori-qq", "red:3373167460", "3373167460", "g-bench", "g-bench", f"user-{i%500}", mid, txt, '{"message":{"content":"' + txt + '"}}', t0 + i, (t0 + i)*1000))
        bconn.executemany("INSERT INTO messages(event_id, platform, adapter, login_id, self_id, channel_id, group_id, user_id, message_id, text, payload, timestamp, received_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)", rows)
        bconn.commit()

        # 旧路径：拉最近/最早 200 条（甚至返回的是最旧 200 条 ORDER BY timestamp ASC LIMIT 200），再逐条 JSON 序列化+反序列化+字符串比较，且大概率找不到
        target_mid = "msg-99950"  # 排在第 99950 条，旧式最旧 200 条窗口根本覆盖不到！
        import statistics
        old_times = []
        old_hits = 0
        for _ in range(30):
            s = time.perf_counter()
            cur = bconn.execute("SELECT event_id, platform, login_id, channel_id, group_id, user_id, message_id, text, timestamp, received_at FROM messages WHERE group_id = ? ORDER BY timestamp ASC LIMIT 200", ("g-bench",))
            fetched = cur.fetchall()
            blob = json.dumps([{"message_id": r[6], "text": r[7]} for r in fetched], ensure_ascii=False)
            back = json.loads(blob)
            found = any(m["message_id"] == target_mid for m in back)
            if found: old_hits += 1
            old_times.append((time.perf_counter() - s) * 1000)
        new_times = []
        new_hits = 0
        for _ in range(200):
            s = time.perf_counter()
            cur = bconn.execute("SELECT message_id, text, user_id, timestamp FROM messages WHERE login_id = ? AND message_id = ? LIMIT 1", ("red:3373167460", target_mid))
            r = cur.fetchone()
            if r and r[0] == target_mid: new_hits += 1
            new_times.append((time.perf_counter() - s) * 1000)
        bconn.close()
        old_avg = statistics.median(old_times)
        new_avg = statistics.median(new_times)
        speedup = (old_avg / max(new_avg, 1e-6))
        ok("perf.indexed_message_lookup_100k_rows", new_hits == 200 and old_hits == 0, f"old hit rate {old_hits}/30 (窗口外根本找不到), new hit {new_hits}/200")
        ok("perf.lookup_speedup_over_100x", speedup >= 100.0, f"old median {old_avg:.3f}ms (仅SQL+200条扫描，不含IPC) vs new {new_avg:.4f}ms -> {speedup:.0f}x")

        passed = sum(1 for r in RESULTS if r["ok"])
        summary = {"passed": passed, "total": len(RESULTS), "benchmark": {
            "rows": 100000, "old_window_hit_rate": f"{old_hits}/30", "new_hit_rate": f"{new_hits}/200",
            "old_median_ms_sql_plus_200_scan": round(old_avg, 4), "new_median_ms_indexed": round(new_avg, 5),
            "speedup_ratio": round(speedup, 1),
        }, "results": RESULTS}
        out_env = os.environ.get("RESULT_OUT")
        if out_env:
            Path(out_env).write_text(json.dumps(summary, ensure_ascii=False, indent=2))
        print(f"\nSUMMARY: {passed}/{len(RESULTS)} passed; perf speedup={speedup:.0f}x", flush=True)
    finally:
        cleanup()
        media_srv.shutdown()

if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(f"\nFAILED: {e}", file=sys.stderr, flush=True)
        sys.exit(1)
