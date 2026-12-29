#!/usr/bin/env python3
"""stats 2.2.0 端到端验收：昵称/头像资料、本群/跨群/所有群/我的、位次与占比、互动/禁言、走势与卡片。"""
import base64, http.client as http_client, json, os, shutil, socket, subprocess, sys, threading, time, urllib.request
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = Path(os.environ.get("ACUMEN_STATS_V2_WORK", str(PREFIX / "tmp" / "ac3-stats-v2")))
BJ = timezone(timedelta(hours=8))
RESULTS = []
PROCS = []
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=")


def ok(name, cond, detail=""):
    RESULTS.append((name, bool(cond), str(detail)[:800]))
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http(port, path, body=None, timeout=20):
    c = http_client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    data = json.dumps(body, ensure_ascii=False).encode() if body is not None else None
    c.request("POST" if body is not None else "GET", path, body=data,
              headers={"Content-Type": "application/json"} if body is not None else {})
    r = c.getresponse(); raw = r.read(); c.close()
    try:
        return r.status, json.loads(raw)
    except Exception:
        return r.status, {"raw": raw.decode("utf-8", "replace")}


class AvatarHandler(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        if self.path.startswith("/avatar"):
            self.send_response(200); self.send_header("content-type", "image/png")
            self.send_header("content-length", str(len(PNG))); self.end_headers(); self.wfile.write(PNG)
        else:
            self.send_response(404); self.end_headers()


def wait_until(fn, timeout=20.0, interval=0.08):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def run_cli(*args, timeout=120):
    env = os.environ.copy(); env["PYTHONDONTWRITEBYTECODE"] = "1"
    p = subprocess.run([str(BIN / "acumen"), *map(str, args)], cwd=ROOT, capture_output=True, text=True, timeout=timeout, env=env)
    if p.returncode != 0:
        raise RuntimeError(f"acumen {args} rc={p.returncode}\n{p.stdout[-500:]}\n{p.stderr[-800:]}")
    return p


def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    os_name = {"linux": "linux"}.get(platform.system().lower(), platform.system().lower())
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-stats", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    av_port = free_port()
    srv = ThreadingHTTPServer(("127.0.0.1", av_port), AvatarHandler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    av = f"http://127.0.0.1:{av_port}/avatar.png"
    root = WORK / "root"
    mport, cport = free_port(), free_port()
    (root / "data").mkdir(parents=True)
    (root / "logs").mkdir(parents=True)
    cfg = f'''command_prefix = ["!"]
[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mport}"
token = "devtoken"
[console]
enabled = true
port = {cport}
[plugins.stats]
enabled = true
platform = "red"
targets = []
daily_report = false
chat_charts = false
ranking_limit = 20
ranking_max_limit = 100
push_min_messages = 0
push_group_gap_min_seconds = 0
push_group_gap_max_seconds = 0
'''
    (root / "config.toml").write_text(cfg, encoding="utf-8")
    # 打包并安装 stats 2.2.0
    manifest = json.loads((ROOT / "crates/plugins/stats/manifest.json").read_text(encoding="utf-8"))
    manifest["platform"] = host_platform()
    mp = WORK / "stats-manifest.json"
    mp.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
    run_cli("pack", "--manifest", mp, "--binary", BIN / "acumen-stats", "--out", WORK / "stats.apkg")
    run_cli("install", WORK / "stats.apkg", "--root", root)
    env = os.environ.copy(); env["ACUMEN_ALLOW_PRIVATE_HTTP"] = "1"
    mock_log = open(root / "logs/mock.log", "wb"); host_log = open(root / "logs/host.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mport}", "--token", "devtoken", "--self-id", "bot-1"],
                            cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT, env=env)
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, stdout=host_log, stderr=subprocess.STDOUT, env=env)
    PROCS.extend([mock, host])

    def outbox(group):
        st, d = http(mport, f"/mock/outbox?channel_id={group}")
        return [m.get("content", "") for m in d.get("outbox", [])]

    def send(group, text="", user="u1", uname="", uid=None, mid=None, content=None, extra=None, etype=None, ts=None):
        body = {"group_id": group, "channel_id": group, "user_id": user or "u1", "text": text}
        if uid: body["message_id"] = uid
        if mid: body["message_id"] = mid
        if content is not None: body["content"] = content
        if etype: body["type"] = etype
        if ts is not None: body["timestamp"] = ts
        ex = dict(extra or {})
        ex.setdefault("user", {"id": user or "u1", "name": uname or (user or "u1"), "avatar": f"http://127.0.0.1:{av_port}/avatar.png?u={user or 'u1'}"})
        ex.setdefault("member", {"name": uname or (user or "u1")})
        ex.setdefault("guild", {"id": group, "name": "一群" if group == "g1" else "二群", "avatar": f"http://127.0.0.1:{av_port}/avatar.png?g={group}"})
        body["extra"] = ex
        st, r = http(mport, "/mock/event", body)
        assert st == 200, r

    def wait_out(group, pred, timeout=15.0, start=0):
        return wait_until(lambda: next((m for m in outbox(group)[start:] if pred(m)), None), timeout)

    old_ts = int((datetime.now(BJ).replace(hour=0, minute=0, second=0, microsecond=0) - timedelta(days=30)).timestamp() * 1000)

    def query(group, text, user="u_cmd", prefixed=True):
        # 查询指令本身也是消息：放在 30 天前，避免污染今日统计口径。
        # 自然语言统计现已纳入全局 command_prefix 管理，默认带 "!" 前缀。
        uname = {"u_cmd": "指令员", "u1": "甲甲", "u2": "乙乙"}.get(user, user)
        if prefixed and not text.startswith(("!", "！", "/")):
            text = "!" + text
        send(group, text, user=user, uname=uname, ts=old_ts)

    try:
        assert wait_until(lambda: http(mport, "/mock/state")[1].get("identified") == 1, 25), "mock not identified"
        assert wait_until(lambda: (root / "state/console-token").exists(), 25), "console not ready"
        token = (root / "state/console-token").read_text().strip()

        def cpost(path, body):
            c = http_client.HTTPConnection("127.0.0.1", cport, timeout=20)
            c.request("POST", path, body=json.dumps(body, ensure_ascii=False).encode(),
                      headers={"Content-Type": "application/json", "Authorization": "Bearer " + token})
            r = c.getresponse(); raw = r.read(); c.close()
            try: return r.status, json.loads(raw)
            except Exception: return r.status, {"raw": raw.decode("utf-8", "replace")}
        assert wait_until(lambda: outbox("g1") is not None and any(True for _ in [1]), 2), "outbox"
        # 等 stats worker 就绪
        assert wait_until(lambda: "stats ready" in (root / "logs/plugin-stats.log").read_text(errors="replace") if (root / "logs/plugin-stats.log").exists() else False, 20), "stats not ready"
        now = datetime.now(BJ)
        day0 = now.replace(hour=0, minute=0, second=0, microsecond=0)
        ts_now = int((now - timedelta(seconds=60)).timestamp() * 1000)
        ts_old = int((day0 - timedelta(days=2) + timedelta(hours=10)).timestamp() * 1000)
        # 造数据：g1 今日 甲 3 条（含字数）、乙 1 条；一条 艾特乙、一条回复甲；g1 前天 乙 2 条；g2 甲 2 条
        send("g1", "今天天气真不错呀", user="u1", uname="甲甲", mid="m1", ts=ts_now)
        send("g1", "第二条消息 hello", user="u1", uname="甲甲", mid="m2", ts=ts_now + 100)
        send("g1", "", user="u1", uname="甲甲", mid="m3", content='<at id="u2"/> 看这里', ts=ts_now + 200)
        send("g1", "我也回一句", user="u2", uname="乙乙", mid="m4", ts=ts_now + 300)
        send("g1", "", user="u2", uname="乙乙", mid="m5", content='<quote id="m1"/> 收到', ts=ts_now + 400)
        send("g1", "前天的一条", user="u2", uname="乙乙", mid="m6", ts=ts_old)
        send("g1", "前天的二条", user="u2", uname="乙乙", mid="m7", ts=ts_old + 100)
        send("g2", "二群消息一", user="u1", uname="甲甲", mid="n1", ts=ts_now + 100)
        send("g2", "二群消息二", user="u1", uname="甲甲", mid="n2", ts=ts_now + 200)
        send("g2", "二群乙", user="u2", uname="乙乙", mid="n3", ts=ts_now + 300)
        # 禁言通知：u-admin 禁言 u2 10 分钟
        ban_ms = int(min(now.timestamp(), max(now.timestamp() - 1200, day0.timestamp() + 1)) * 1000)
        send("g1", etype="guild-member-updated", user="u2", ts=ban_ms,
             extra={"operator": {"id": "u-admin"}, "user": {"id": "u2", "name": "乙乙", "avatar": av},
                    "_type": "satori-qq/mute", "_data": {"duration": 600000}})
        time.sleep(0.8)

        # 0) 全局前缀管理：无前缀自然语言不触发
        before = len(outbox("g1"))
        query("g1", "本群今日发言排行榜", prefixed=False)
        time.sleep(0.8)
        ok("v2.natural_prefix_required", len(outbox("g1")) == before, outbox("g1")[before:])
        # 1) 本群今日发言排行榜（文本）
        query("g1", "本群今日发言排行榜")
        m = wait_out("g1", lambda x: "本群 今日 发言 排行榜" in x)
        ok("v2.rank_names", bool(m) and "甲甲（u1）：3" in m and "乙乙（u2）：2" in m and "总计：5 条消息" in m, m)
        # 2) 本群我的位次卡
        query("g1", "本群我的今日发言排行榜", user="u1")
        m = wait_out("g1", lambda x: "本群今日发言排行榜" in x and "你排第" in x)
        ok("v2.mine_rank_card", bool(m) and "第 1 / 2 人" in m and "3 条" in m and "占全群 60.0%" in m, m)
        # 3) 跨群我的参与榜
        query("g1", "我的今日发言排行榜", user="u1")
        m = wait_out("g1", lambda x: "我的 今日 发言 排行榜" in x and "参与群排行" in x)
        ok("v2.mine_guild_rank", bool(m) and "一群" in m and "二群" in m, m)
        # 4) 所有群：按群排行
        query("g1", "所有群今日发言排行榜")
        m = wait_out("g1", lambda x: "所有群 今日 发言 排行榜" in x and "分群" not in x)
        ok("v2.all_groups_guild_rank", bool(m) and "一群" in m and "二群" in m and "总计：8 条消息" in m and "5" in m and "3" in m, m)
        # 5) 发言字数榜
        query("g1", "本群今日发言字数排行榜")
        m = wait_out("g1", lambda x: "本群 今日 发言字数 排行榜" in x)
        ok("v2.chars_rank", bool(m) and "甲甲" in m and "乙乙" in m, m)
        # 6) 消息类型
        query("g1", "本群今日消息类型排行榜")
        m = wait_out("g1", lambda x: "消息类型分布" in x)
        ok("v2.message_types", bool(m) and "文本" in m, m)
        # 7) 被艾特榜（去重，按昵称）
        query("g1", "本群今日被艾特排行榜")
        m = wait_out("g1", lambda x: "被艾特排行榜" in x)
        ok("v2.mention_received_name", bool(m) and "乙乙（u2）：1" in m, m)
        # 8) 互动走势（按小时，不报错）
        query("g1", "本群今日被艾特走势")
        m = wait_out("g1", lambda x: "本群 今日 被艾特 走势" in x)
        ok("v2.mention_trend", bool(m) and "按日走势" in m and m.count("：") >= 1, m)
        # 9) 禁言榜
        query("g1", "本群今日管理员禁言时长排行榜")
        m = wait_out("g1", lambda x: "管理员禁言榜" in x)
        ok("v2.ban_operator", bool(m) and "10分钟" in m and "u-admin" in m, m)
        query("g1", "本群今日禁言时长排行榜")
        m = wait_out("g1", lambda x: "被禁言榜" in x and "10分钟" in x)
        ok("v2.ban_member_duration", bool(m) and "乙乙" in m and "10分钟" in m, m)
        # 10) 禁言走势引导拒绝
        query("g1", "本群今日禁言时长走势")
        m = wait_out("g1", lambda x: "禁言榜只支持排行榜" in x or "禁言榜按次数" in x)
        ok("v2.ban_trend_refusal", bool(m), m)
        # 11) 所有群走势（多线卡片走图；文本兜底说明）
        query("g1", "所有群今日发言走势")
        m = wait_out("g1", lambda x: "所有群 今日 发言 走势" in x and "statistics" not in x)
        # chat_charts=true -> 可能直接出图（<img ...>）；都接受
        ok("v2.all_groups_trend_reply", bool(m), m)
        # 12) 卡片出图 + 头像缓存
        st, r = cpost("/api/plugins/stats/config", {"config": {"chat_charts": True}})
        ok("v2.chat_charts_toggle", st == 200 and r.get("ok") is True, r)
        time.sleep(0.4)
        before = len(outbox("g1"))
        query("g1", "本群今日发言排行榜 5")
        m = wait_out("g1", lambda x: "<img" in x and "统计报告" in x, start=before)
        ok("v2.rank_card_image", bool(m), m)
        cache_dir = root / "data/plugins/stats/cache/avatars"
        files = list(cache_dir.glob("h_*.jpg")) if cache_dir.exists() else []
        ok("v2.avatar_cache_populated", len(files) >= 2 and all(f.stat().st_size > 200 for f in files), [f.name for f in files][:8])
        # CDP 整页截图内容寻址缓存：同内容第二次查询命中同一缓存文件（不重复渲染）
        card_dir = root / "data/plugins/stats/out/cards"
        cards1 = sorted(card_dir.glob("stats-*")) if card_dir.exists() else []
        mtimes1 = {p.name: p.stat().st_mtime_ns for p in cards1}
        ok("v2.card_cache_written", len(cards1) >= 1 and all(p.stat().st_size > 400 for p in cards1), [(p.name, p.stat().st_size) for p in cards1])
        before = len(outbox("g1"))
        query("g1", "本群今日发言排行榜 5")
        m = wait_out("g1", lambda x: "<img" in x and "统计报告" in x, start=before)
        cards2 = sorted(card_dir.glob("stats-*")) if card_dir.exists() else []
        mtimes2 = {p.name: p.stat().st_mtime_ns for p in cards2}
        ok("v2.card_cache_hit_reuses_file", bool(m) and len(cards2) == len(cards1) and mtimes1 == mtimes2, (len(cards1), len(cards2)))
        # 13) 我的走势卡片
        before = len(outbox("g1"))
        query("g1", "本群我的今日发言走势", user="u1")
        m = wait_out("g1", lambda x: "<img" in x and "统计报告" in x, start=before)
        ok("v2.mine_trend_card_image", bool(m), m)
        # 14) 来源群边界：g2 数据不污染 g1
        cpost("/api/plugins/stats/config", {"config": {"chat_charts": False}})
        time.sleep(0.3)
        before = len(outbox("g1"))
        query("g1", "本群今日发言排行榜 10")
        m = wait_out("g1", lambda x: "总计：5 条消息" in x and "二群" not in x, start=before)
        ok("v2.group_scope_isolated", bool(m) and "甲甲（u1）：3" in m, m)
    finally:
        for p in PROCS:
            if p.poll() is None:
                try: p.terminate(); p.wait(timeout=5)
                except Exception:
                    try: p.kill()
                    except Exception: pass
        srv.shutdown()
        mock_log.close(); host_log.close()
    passed = sum(1 for _, c, _ in RESULTS if c)
    print(f"\nSUMMARY {passed}/{len(RESULTS)} passed")
    return 0 if passed == len(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
