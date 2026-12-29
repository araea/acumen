#!/usr/bin/env python3
"""stats 插件 1.1.0 配置接通、历史承接与归档后可见性、北京时区口径的隔离验收。

全部实例与端口位于 $PREFIX/tmp 与随机空闲端口，不触碰生产与真实 Satori。
"""
import http.client as http_client, json, os, re, shutil, socket, sqlite3, subprocess, sys, time
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = Path(os.environ.get("ACUMEN_STATS_TEST_WORK", str(PREFIX / "tmp" / "ac3-stats-history")))
BJ = timezone(timedelta(hours=8))
RESULTS = []
PROCS = []
sys.dont_write_bytecode = True


def bj_ts(dt):
    return int(dt.timestamp())


def now_bj():
    return datetime.now(BJ)


def ok(name, cond, detail=""):
    RESULTS.append((name, bool(cond), detail))
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def run_cli(*args, expect=0, timeout=120):
    env = os.environ.copy()
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    p = subprocess.run([str(BIN / "acumen"), *map(str, args)], cwd=ROOT, capture_output=True, text=True, timeout=timeout, env=env)
    if expect is not None and p.returncode != expect:
        raise RuntimeError(f"acumen {args} rc={p.returncode}\nstdout={p.stdout[-800:]}\nstderr={p.stderr[-1000:]}")
    return p


def http(method, port, path, body=None, token=None, timeout=15):
    conn = http_client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    headers = {"content-type": "application/json"} if body is not None else {}
    if token:
        headers["Authorization"] = "Bearer " + token
    data = json.dumps(body, ensure_ascii=False).encode() if body is not None else None
    conn.request(method, path, body=data, headers=headers)
    r = conn.getresponse()
    raw = r.read()
    conn.close()
    try:
        return r.status, json.loads(raw.decode("utf-8", errors="replace"))
    except Exception:
        return r.status, {"raw": raw.decode("utf-8", errors="replace")}


def wait_until(fn, timeout=15.0, interval=0.1):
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


MSG_DDL = """CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT UNIQUE, platform TEXT NOT NULL, adapter TEXT,
    login_id TEXT, self_id TEXT, channel_id TEXT NOT NULL, group_id TEXT, user_id TEXT, message_id TEXT,
    text TEXT, payload TEXT, timestamp INTEGER, received_at INTEGER)"""
DAILY_DDL = """CREATE TABLE IF NOT EXISTS daily_stats (
    day TEXT NOT NULL, platform TEXT NOT NULL, channel_id TEXT NOT NULL, group_id TEXT, user_id TEXT NOT NULL,
    count INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (day, platform, channel_id, user_id))"""
META_DDL = "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)"

MSG_RECORDS_DDL = """CREATE TABLE message_records (
    id INTEGER PRIMARY KEY AUTOINCREMENT, platform varchar NOT NULL, self_id varchar NOT NULL,
    message_id varchar NOT NULL, channel_id varchar NOT NULL, channel_type INTEGER NOT NULL,
    guild_id varchar NOT NULL, guild_name varchar NOT NULL, guild_avatar varchar NOT NULL,
    user_id varchar NOT NULL, user_name varchar NOT NULL, member_nick varchar NOT NULL,
    user_avatar varchar NOT NULL, member_role varchar NOT NULL, content_rich varchar NOT NULL,
    is_reply boolean NOT NULL, length INTEGER NOT NULL, time INTEGER NOT NULL,
    time_hour INTEGER NOT NULL, time_weekday INTEGER NOT NULL, has_image boolean NOT NULL,
    image_count INTEGER NOT NULL, is_anim_emoji boolean NOT NULL, has_at boolean NOT NULL,
    at_count INTEGER NOT NULL, face_count INTEGER NOT NULL, is_voice boolean NOT NULL,
    is_video boolean NOT NULL, is_music boolean NOT NULL, is_rps boolean NOT NULL,
    is_dice boolean NOT NULL, is_poke boolean NOT NULL, is_forward boolean NOT NULL)"""
USER_DAILY_DDL = """CREATE TABLE message_user_stats_daily (
    guild_id TEXT NOT NULL, stat_date TEXT NOT NULL, user_id TEXT NOT NULL, member_nick TEXT NOT NULL DEFAULT '',
    user_avatar TEXT NOT NULL DEFAULT '', guild_name TEXT NOT NULL DEFAULT '', msg_count INTEGER NOT NULL DEFAULT 0,
    anim_emoji_count INTEGER NOT NULL DEFAULT 0, text_chars INTEGER NOT NULL DEFAULT 0, text_msg_count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (guild_id, stat_date, user_id))"""


def insert_record(con, *, platform="red", self_id="bot-1", mid, ch, ctype, guild, uid, text, ts):
    dt = datetime.fromtimestamp(ts, tz=BJ)
    row = {
        "platform": platform, "self_id": self_id, "message_id": mid, "channel_id": ch,
        "channel_type": ctype, "guild_id": guild, "guild_name": "测试群" if guild else "",
        "guild_avatar": "", "user_id": uid, "user_name": uid, "member_nick": "",
        "user_avatar": "", "member_role": "", "content_rich": text, "is_reply": 0,
        "length": len(text), "time": ts, "time_hour": dt.hour, "time_weekday": dt.weekday(),
        "has_image": 0, "image_count": 0, "is_anim_emoji": 0, "has_at": 0, "at_count": 0,
        "face_count": 0, "is_voice": 0, "is_video": 0, "is_music": 0, "is_rps": 0,
        "is_dice": 0, "is_poke": 0, "is_forward": 0,
    }
    cols = list(row.keys())
    con.execute(f"INSERT INTO message_records({','.join(cols)}) VALUES({','.join(['?'] * len(cols))})", tuple(row.values()))


def build_legacy_db(path, *, include_native_overlap=False):
    path.parent.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(path))
    con.execute(MSG_RECORDS_DDL)
    con.execute(USER_DAILY_DDL)
    today = now_bj().date()
    day_a = today - timedelta(days=10)
    day_b = today - timedelta(days=9)
    a0 = datetime(day_a.year, day_a.month, day_a.day, 0, 30, tzinfo=BJ)
    a10 = datetime(day_a.year, day_a.month, day_a.day, 10, 0, tzinfo=BJ)
    b9 = datetime(day_b.year, day_b.month, day_b.day, 9, 0, tzinfo=BJ)
    # day A: u_h1 8 条（2 条在 00:30 北京时间测日界）、u_h2 4 条，共 12 条
    for i in range(2):
        insert_record(con, mid=f"a-early-{i}", ch="g-hist", ctype=0, guild="g-hist", uid="u_h1", text=f"凌晨历史消息{i}", ts=int((a0 + timedelta(minutes=i)).timestamp()))
    for i in range(6):
        insert_record(con, mid=f"a-h1-{i}", ch="g-hist", ctype=0, guild="g-hist", uid="u_h1", text=f"上午历史消息甲{i}", ts=int((a10 + timedelta(minutes=i)).timestamp()))
    for i in range(4):
        insert_record(con, mid=f"a-h2-{i}", ch="g-hist", ctype=0, guild="g-hist", uid="u_h2", text=f"上午历史消息乙{i}", ts=int((a10 + timedelta(minutes=6 + i)).timestamp()))
    # day B: u_h2 6 条 + u_h3/u_h4/u_h5 各 1 条 = 9 条
    for i in range(6):
        insert_record(con, mid=f"b-h2-{i}", ch="g-hist", ctype=0, guild="g-hist", uid="u_h2", text=f"次日乙消息{i}", ts=int((b9 + timedelta(minutes=i)).timestamp()))
    for idx, u in enumerate(["u_h3", "u_h4", "u_h5"]):
        insert_record(con, mid=f"b-extra-{idx}", ch="g-hist", ctype=0, guild="g-hist", uid=u, text=f"次日其他成员{idx}", ts=int((b9 + timedelta(minutes=10 + idx)).timestamp()))
    # 私聊（裸 QQ channel_id，channel_type=1, guild_id=''），不能污染群统计
    for i in range(2):
        insert_record(con, mid=f"priv-{i}", ch="888001", ctype=1, guild="", uid="888001", text=f"私聊内容不可入群榜{i}", ts=int((a10 + timedelta(minutes=30 + i)).timestamp()))
    # 昨天群消息：供早安回顾（昨日窗口）测试，u_y1=5、u_y2=3
    yd = today - timedelta(days=1)
    y14 = datetime(yd.year, yd.month, yd.day, 14, 0, tzinfo=BJ)
    for i in range(5):
        insert_record(con, mid=f"y-y1-{i}", ch="g-hist", ctype=0, guild="g-hist", uid="u_y1", text=f"昨日发言甲{i}", ts=int((y14 + timedelta(minutes=i)).timestamp()))
    for i in range(3):
        insert_record(con, mid=f"y-y2-{i}", ch="g-hist", ctype=0, guild="g-hist", uid="u_y2", text=f"昨日发言乙{i}", ts=int((y14 + timedelta(minutes=10 + i)).timestamp()))
    urows = [
        ("g-hist", day_a.isoformat(), "u_h1", 8),
        ("g-hist", day_a.isoformat(), "u_h2", 4),
        ("g-hist", day_b.isoformat(), "u_h2", 6),
        ("g-hist", day_b.isoformat(), "u_h3", 1),
        ("g-hist", day_b.isoformat(), "u_h4", 1),
        ("g-hist", day_b.isoformat(), "u_h5", 1),
        ("g-hist", yd.isoformat(), "u_y1", 5),
        ("g-hist", yd.isoformat(), "u_y2", 3),
    ]
    if include_native_overlap:
        # 额外群 g-native 两条，其中一条 message_id 与目标已有 V3 原生消息相同；日聚合写 50 用来检验绝不覆盖原生计数
        nb = datetime(day_b.year, day_b.month, day_b.day, 20, 0, tzinfo=BJ)
        insert_record(con, mid="native-live-1", ch="g-native", ctype=0, guild="g-native", uid="u_n1", text="交界旧库重复行", ts=int(nb.timestamp()))
        insert_record(con, mid="n-only-1", ch="g-native", ctype=0, guild="g-native", uid="u_n1", text="旧库独有行", ts=int((nb + timedelta(minutes=1)).timestamp()))
        urows.append(("g-native", day_b.isoformat(), "u_n1", 50))
    for r in urows:
        con.execute("INSERT INTO message_user_stats_daily(guild_id,stat_date,user_id,msg_count) VALUES(?,?,?,?)", r)
    con.commit()
    con.close()
    return {
        "day_a": day_a.isoformat(), "day_b": day_b.isoformat(), "yesterday": yd.isoformat(),
        "hist_expected": 31 + (1 if include_native_overlap else 0),  # 源 31 或 33 行减去与原生重叠去重的 1 行
        "g_hist_total": 12 + 9 + 8,  # dayA 12 + dayB 9 + yesterday 8 = 29
        "private_total": 2,
    }


def test_manifest():
    m = json.loads((ROOT / "crates/plugins/stats/manifest.json").read_text(encoding="utf-8"))
    ok("statsm.version_epoch_proto", bool(re.fullmatch(r"\d+\.\d+\.\d+", str(m.get("version", "")))) and m.get("version_epoch") == 1 and m.get("protocol") == {"min": 2, "max": 2}, (m.get("version"), m.get("version_epoch")))
    blob = json.dumps(m, ensure_ascii=False)
    ok("statsm.no_legacy_migration_wording", not any(w in blob for w in ["Acumen 2.0", "2.0 迁移", "迁移包", "兼容 1.x", "1.x 全量键"]), "")
    keys = {f["key"] for f in m["config"]}
    deleted = {"width", "height", "font_family", "font_path", "ranking_grid_over_bars", "ranking_value_follows_bar"}
    kept_wired = {"ranking_limit", "ranking_max_limit", "push_min_messages", "push_text_enabled", "push_group_gap_min_seconds", "push_group_gap_max_seconds"}
    for p in ["morning_recap", "noon_brief", "daily_push", "weekly_recap", "monthly_recap"]:
        kept_wired.add(f"{p}_enabled")
        kept_wired.add(f"{p}_time")
    ok("statsm.six_chart_only_keys_removed", len(keys & deleted) == 0, sorted(keys & deleted))
    ok("statsm.sixteen_other_writeonly_keys_present", kept_wired <= keys, sorted(kept_wired - keys))
    ok("statsm.friendly_labels_and_sections", all(f.get("label") and f["label"] != f["key"] and f.get("section") and f.get("description") for f in m["config"]), [f["key"] for f in m["config"] if f["label"] == f["key"]])
    ok("statsm.time_depends_metadata", all(next(f for f in m["config"] if f["key"] == f"{p}_time").get("depends") == {"key": f"{p}_enabled", "equals": True} for p in ["morning_recap", "noon_brief", "daily_push", "weekly_recap", "monthly_recap"]), "")


def test_history_archive_flow():
    root = WORK / "hist-cli"
    ldb = root / "data/legacy/bot.db"
    info = build_legacy_db(ldb, include_native_overlap=True)
    # 预置目标 acumen.db 原生消息与原生 daily_stats（含 message_id=native-live-1 的交界重叠）
    dbp = root / "data/acumen.db"
    con = sqlite3.connect(str(dbp))
    con.execute(MSG_DDL)
    con.execute(DAILY_DDL)
    con.execute(META_DDL)
    day_b_start = int(datetime.fromisoformat(info["day_b"]).replace(tzinfo=BJ).timestamp())
    con.execute("INSERT INTO messages(event_id,platform,login_id,self_id,channel_id,group_id,user_id,message_id,text,payload,timestamp,received_at) VALUES('native-evt-1','red','red:bot-1','bot-1','g-native','g-native','u_live','native-live-1','原生实时消息','{}',?,?)", (day_b_start + 100, (day_b_start + 100) * 1000))
    con.execute("INSERT INTO daily_stats(day,platform,channel_id,group_id,user_id,count) VALUES(?,?,?,?,?,1)", (info["day_b"], "red", "g-native", "g-native", "u_live"))
    con.commit()
    con.close()
    ldb_bytes_before = ldb.read_bytes()

    # 1) 未完成导入前 archive 必须拒绝且不移动源库
    ref = run_cli("history", "archive", "--root", root, expect=None)
    ok("hist.archive_refuses_before_import", ref.returncode != 0 and ldb.exists(), ref.stderr[-120:])

    # 2) --max-rows 部分导入 -> 游标断点续跑 -> 再跑幂等；源库本身未被写入
    part = json.loads(run_cli("history", "import", "--root", root, "--batch", "5", "--max-rows", "7").stdout)
    ok("hist.partial_import_cursor", part.get("inserted") == 7 and part.get("processed_this_run") == 7 and part.get("complete") is False, part.get("cursor"))
    rest = json.loads(run_cli("history", "import", "--root", root, "--batch", "4").stdout)
    ok("hist.resume_from_watermark", rest.get("complete") is True and rest.get("resumed") is True and rest.get("resume_from") == part["cursor"] and rest.get("inserted") == info["hist_expected"] - 7, (rest.get("resume_from"), rest.get("inserted")))

    con = sqlite3.connect(str(dbp))
    gh_cnt = con.execute("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'hist:%' AND group_id='g-hist'").fetchone()[0]
    priv_hist = con.execute("SELECT channel_id, group_id FROM messages WHERE event_id LIKE 'hist:%' AND group_id='' ORDER BY channel_id").fetchall()
    ds_gh = con.execute("SELECT COALESCE(SUM(count),0) FROM daily_stats WHERE channel_id='g-hist'").fetchone()[0]
    ds_gn = con.execute("SELECT COALESCE(SUM(count),0) FROM daily_stats WHERE channel_id='g-native'").fetchone()[0]
    overlap_cnt = con.execute("SELECT COUNT(*) FROM messages WHERE message_id='native-live-1'").fetchone()[0]
    ds_all_1 = con.execute("SELECT COALESCE(SUM(count),0), COUNT(*) FROM daily_stats").fetchone()
    priv_ds_bad = con.execute("SELECT COUNT(*) FROM daily_stats WHERE channel_id LIKE 'private:%' AND COALESCE(group_id,'') != ''").fetchone()[0]
    con.close()
    ok("hist.private_not_polluting_groups", gh_cnt == info["g_hist_total"] and len(priv_hist) == 2 and all(c == "private:888001" and g == "" for c, g in priv_hist), (gh_cnt, priv_hist))
    ok("hist.native_overlap_dedup_and_daily_preserved", overlap_cnt == 1 and ds_gh == info["g_hist_total"] and ds_gn == 1, (overlap_cnt, ds_gh, ds_gn))
    ok("hist.private_daily_group_id_empty", priv_ds_bad == 0, priv_ds_bad)

    run_cli("history", "daily", "--root", root)
    con = sqlite3.connect(str(dbp))
    ds_all_2 = con.execute("SELECT COALESCE(SUM(count),0), COUNT(*) FROM daily_stats").fetchone()
    con.close()
    ok("hist.daily_import_twice_no_double", ds_all_1 == ds_all_2, (ds_all_1, ds_all_2))
    ok("hist.source_botdb_never_modified_by_import", ldb.read_bytes() == ldb_bytes_before)

    # 3) 归档移动到 backups/history-archive，data/legacy 不再留 bot.db；定位顺序自动落到归档库
    arc = json.loads(run_cli("history", "archive", "--root", root).stdout)
    ok("hist.archive_moves_botdb", arc.get("archived") is True and not ldb.exists() and Path(arc["to"]).is_file() and "history-archive" in arc["to"], arc.get("to"))
    arc_again = json.loads(run_cli("history", "archive", "--root", root).stdout)
    ok("hist.archive_already_archived_ok", arc_again.get("already_archived") is True and arc_again.get("ok") is True, arc_again)
    st = json.loads(run_cli("history", "status", "--root", root).stdout)
    ok("hist.status_after_archive", st.get("exists") is True and st.get("archived") is True and st.get("complete") is True and st.get("imported_rows") == info["hist_expected"], (st.get("path"), st.get("imported_rows")))
    ver = json.loads(run_cli("history", "verify", "--root", root).stdout)
    ok("hist.verify_after_archive", ver.get("ok") is True and ver.get("private_group_mismatches") == 0, ver.get("accounts"))
    q = json.loads(run_cli("history", "query", "--root", root, "--login", "red:bot-1", "--group", "g-hist", "--keyword", "凌晨历史消息", "--order", "asc").stdout)
    ok("hist.query_after_archive", q.get("count") == 2 and q["messages"][0]["text"] == "凌晨历史消息0", q.get("messages"))

    # 4) import --archive-after 一步导入核验并归档
    root2 = WORK / "hist-archive-after"
    build_legacy_db(root2 / "data/legacy/bot.db", include_native_overlap=False)
    r2 = json.loads(run_cli("history", "import", "--root", root2, "--archive-after").stdout)
    ok("hist.import_archive_after", r2.get("complete") is True and r2.get("archived") is True and not (root2 / "data/legacy/bot.db").exists() and Path(r2["archive"]["to"]).is_file(), r2.get("archive"))
    st2 = json.loads(run_cli("history", "status", "--root", root2).stdout)
    ok("hist.archive_after_status_usable", st2.get("archived") is True and st2.get("imported_rows") == info["g_hist_total"] + info["private_total"], st2.get("imported_rows"))
    return info


class LiveEnv:
    def __init__(self, root, info, stats_cfg):
        self.root = Path(root)
        self.mport = free_port()
        self.cport = free_port()
        cfg_lines = [
            'command_prefix = ["!"]',
            "",
            "[[bots]]",
            'id = "mock"',
            "enabled = true",
            'protocol = "satori"',
            f'url = "http://127.0.0.1:{self.mport}"',
            'token = "devtoken"',
            "",
            "[console]",
            "enabled = true",
            f"port = {self.cport}",
            "",
            "[plugins.stats]",
        ]
        merged = {"enabled": True, **stats_cfg}
        for k, v in merged.items():
            if isinstance(v, bool):
                val = "true" if v else "false"
            elif isinstance(v, int):
                val = str(v)
            elif isinstance(v, list):
                val = json.dumps(v, ensure_ascii=False)
            else:
                val = json.dumps(v, ensure_ascii=False)
            cfg_lines.append(f"{k} = {val}")
        (self.root / "config.toml").write_text("\n".join(cfg_lines) + "\n", encoding="utf-8")
        for stale in [self.root / "state/console-token", self.root / "state/console-url.txt"]:
            if stale.exists():
                stale.unlink()
        (self.root / "logs").mkdir(exist_ok=True)
        self.mock_log = open(self.root / "logs/test-mock.log", "wb")
        self.host_log = open(self.root / "logs/test-host.log", "wb")
        env = os.environ.copy()
        env["ACUMEN_ALLOW_PRIVATE_HTTP"] = "1"
        self.mock = subprocess.Popen(
            [str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{self.mport}", "--token", "devtoken", "--self-id", "bot-1", "--platform", "red", "--adapter", "satori-qq"],
            cwd=ROOT, stdout=self.mock_log, stderr=subprocess.STDOUT, env=env,
        )
        PROCS.append(self.mock)
        self.host = subprocess.Popen(
            [str(BIN / "acumen"), "serve", "--root", str(self.root)],
            cwd=ROOT, stdout=self.host_log, stderr=subprocess.STDOUT, env=env,
        )
        PROCS.append(self.host)
        tok_file = self.root / "state/console-token"
        if not wait_until(lambda: tok_file.exists() and len(tok_file.read_text().strip()) > 8, 25):
            raise RuntimeError("console token timeout: " + (self.root / "logs/test-host.log").read_text(errors="replace")[-600:])
        self.token = tok_file.read_text().strip()
        if not wait_until(lambda: http("GET", self.mport, "/mock/state")[1].get("identified") == 1, 25):
            raise RuntimeError("mock identify timeout: " + (self.root / "logs/test-host.log").read_text(errors="replace")[-600:])
        # 等 stats worker 完成 init 并登记任务
        if not wait_until(lambda: self.stat_tasks(), 20):
            raise RuntimeError("stats tasks not registered: " + (self.root / "logs/test-host.log").read_text(errors="replace")[-800:])

    def stat_tasks(self):
        db = self.root / "data/acumen.db"
        if not db.exists():
            return []
        con = sqlite3.connect(str(db), timeout=5)
        try:
            return con.execute("SELECT id, channel_id, payload FROM tasks WHERE feature='stats' AND active=1").fetchall()
        except Exception:
            return []
        finally:
            con.close()

    def cget(self, path):
        return http("GET", self.cport, path, token=self.token)[1]

    def cpost(self, path, body):
        return http("POST", self.cport, path, body=body, token=self.token)[1]

    def outbox(self, channel=None):
        path = "/mock/outbox" + (f"?channel_id={channel}" if channel else "")
        st, data = http("GET", self.mport, path)
        return data.get("outbox", []) if isinstance(data, dict) else []

    def texts(self, channel):
        return [m.get("content", "") for m in self.outbox(channel)]

    def send_group(self, group, text, user="u_sender"):
        return http("POST", self.mport, "/mock/event", {"group_id": group, "channel_id": group, "user_id": user, "text": text})

    def run_group_tasks(self):
        db = self.root / "data/acumen.db"
        con = sqlite3.connect(str(db), timeout=5)
        con.execute("UPDATE tasks SET next_run = 1 WHERE feature = 'stats' AND active = 1 AND channel_id = 'g-hist'")
        con.commit()
        con.close()

    def push_jobs(self):
        db = self.root / "data/acumen.db"
        con = sqlite3.connect(str(db), timeout=5)
        rows = con.execute("SELECT status, result FROM jobs WHERE feature='stats' AND kind='push' ORDER BY created_at ASC").fetchall()
        con.close()
        out = []
        for st, res in rows:
            try:
                out.append((st, json.loads(res) if res else {}))
            except Exception:
                out.append((st, {}))
        return out

    def close(self):
        for p in (self.host, self.mock):
            if p.poll() is None:
                try:
                    p.terminate()
                    p.wait(timeout=6)
                except Exception:
                    try:
                        p.kill()
                        p.wait(timeout=3)
                    except Exception:
                        pass
        for f in (self.host_log, self.mock_log):
            try:
                f.close()
            except Exception:
                pass


def pack_and_install_stats(root):
    mpath = WORK / "stats-manifest.json"
    mpath.write_text(json.dumps(json.loads((ROOT / "crates/plugins/stats/manifest.json").read_text(encoding="utf-8")), ensure_ascii=False), encoding="utf-8")
    apkg = WORK / "stats.apkg"
    run_cli("pack", "--manifest", mpath, "--binary", BIN / "acumen-stats", "--out", apkg)
    run_cli("install", apkg, "--root", root)


def test_stats_live(info):
    root = WORK / "stats-live"
    root.mkdir(parents=True, exist_ok=True)
    ldb = root / "data/legacy/bot.db"
    info2 = build_legacy_db(ldb, include_native_overlap=False)
    pack_and_install_stats(root)
    # 先导入并一步归档：随后 data/legacy/bot.db 不存在，stats 仍必须能统计到全部历史
    imp = json.loads(run_cli("history", "import", "--root", root, "--archive-after").stdout)
    ok("live.import_archive_after_ok", imp.get("complete") is True and imp.get("archived") is True and not ldb.exists(), imp.get("archive_error"))

    cfg = {
        "platform": "red",
        "targets": ["g-hist"],
        "daily_report": False,
        "report_hour": 9,
        "top_n": 10,
        "ranking_limit": 1,
        "ranking_max_limit": 3,
        "push_min_messages": 0,
        "push_text_only": True,
        "chat_charts": False,
        "push_group_gap_min_seconds": 0,
        "push_group_gap_max_seconds": 0,
        "morning_recap_enabled": False,
        "noon_brief_enabled": False,
    }
    env = LiveEnv(root, info2, cfg)
    try:
        tasks = env.stat_tasks()
        ok("live.bare_target_registered_as_group", any(r[1] == "g-hist" and "red:group:g-hist" in r[2] for r in tasks), tasks)

        env.send_group("g-hist", "!统计 20", user="u_sender")
        found = wait_until(lambda: next((t for t in env.texts("g-hist") if "近20天统计" in t), None), 15)
        ok("live.history_visible_in_command_after_archive", bool(found) and "u_h1：8" in found and "u_h2：10" in found and f"{info2['day_a']}：12" in found and f"{info2['day_b']}：9" in found and "888001" not in found and "私聊内容不可入群榜" not in found, found)

        env.send_group("g-hist", "!排行 20 50", user="u_sender")
        rk = wait_until(lambda: next((t for t in env.texts("g-hist") if "近20天排行" in t), None), 15)
        rank_lines = [ln for ln in (rk or "").splitlines() if re.match(r"^\d+\.\s", ln)]
        ok("live.ranking_max_limit_clamps_manual_arg", bool(rk) and len(rank_lines) == 3 and rank_lines[0].startswith("1. u_h2") and "10" in rank_lines[0], rank_lines)

        # 早安回顾（昨日窗口完整覆盖 u_y1=5, u_y2=3）：push_text_only=true 走完整纯文本报告，ranking_limit=1 只展示第 1 名
        now_min = now_bj().strftime("%H:%M")
        cfg_up = env.cpost("/api/plugins/stats/config", {"config": {"morning_recap_enabled": True, "morning_recap_time": now_min, "push_text_only": True, "ranking_limit": 1}})
        ok("live.config_hot_update_ok", cfg_up.get("ok") is True, str(cfg_up)[:200])
        time.sleep(0.6)
        before_jobs = len(env.push_jobs())
        env.run_group_tasks()
        mr = wait_until(lambda: next((t for t in env.texts("g-hist") if "早安回顾（" in t), None), 20)
        ok("live.morning_recap_text_and_ranking_limit", bool(mr) and f"早安回顾（{info2['yesterday']}）" in mr and "总计：8 条" in mr and "1. u_y1：5" in mr and "2. u_y2" not in mr, mr)
        # 再次触发同槽位不重复发送
        time.sleep(0.5)
        env.run_group_tasks()
        time.sleep(2.0)
        mr_cnt = sum(1 for t in env.texts("g-hist") if "早安回顾（" in t)
        ok("live.morning_recap_dedup_same_day", mr_cnt == 1, mr_cnt)

        # push_min_messages 阈值过滤：设极高阈值，午间速览 job 应执行但跳过且不写出已发送 KV
        now_min2 = now_bj().strftime("%H:%M")
        env.cpost("/api/plugins/stats/config", {"config": {"morning_recap_enabled": False, "noon_brief_enabled": True, "noon_brief_time": now_min2, "push_min_messages": 999999, "push_text_only": True}})
        time.sleep(0.6)
        n0 = len(env.push_jobs())
        env.run_group_tasks()
        skipped = wait_until(lambda: next((r for r in env.push_jobs()[n0:] if r[0] == "done" and r[1].get("skipped_min_messages") is True), None), 15)
        ok("live.push_min_messages_skips_cold_slot", bool(skipped) and not any("午间速览" in t for t in env.texts("g-hist")), skipped)

        # push_text_only=false 走卡片图（Chromium 真出图）-> 午间速览补发并落 KV
        now_min3 = now_bj().strftime("%H:%M")
        env.cpost("/api/plugins/stats/config", {"config": {"push_min_messages": 0, "push_text_only": False, "noon_brief_time": now_min3}})
        time.sleep(0.6)
        n1 = len(env.push_jobs())
        env.run_group_tasks()
        card_job = wait_until(lambda: next((r for r in env.push_jobs()[n1:] if r[0] == "done" and r[1].get("sent") is True), None), 30)
        card_img = wait_until(lambda: next((t for t in env.texts("g-hist") if "<img" in t and "统计报告" in t), None), 5)
        card_fallback = next((t for t in env.texts("g-hist") if "午间速览" in t), None)
        mode = (card_job or (None, {}))[1].get("mode")
        ok("live.card_image_or_fallback_delivered_and_recorded", bool(card_job) and (mode == "image" and bool(card_img) or mode == "text" and bool(card_fallback)), {"mode": mode, "has_img": bool(card_img), "job": card_job})
        if card_img:
            ok("live.card_image_no_duplicate_text_fallback", card_fallback is None, "出图成功时不应补等价文字")
        time.sleep(0.5)
        jobs_before_repeat = len(env.push_jobs())
        env.run_group_tasks()
        time.sleep(2.0)
        ok("live.noon_brief_slot_dedup", len(env.push_jobs()) == jobs_before_repeat and sum(1 for t in env.texts("g-hist") if "午间速览" in t) <= 1, (jobs_before_repeat, len(env.push_jobs())))

        # 显式 targets 解析与去重（放最后避免 wechat 目标 tick 干扰）
        env.cpost("/api/plugins/stats/config", {"config": {"morning_recap_enabled": False, "noon_brief_enabled": False, "daily_report": False, "targets": ["123456", "user:wxid_auto1", "wechat:private:wxid_auto1", "group:777", "wxid_auto1"]}})
        view = wait_until(lambda: (lambda d: d if d.get("targets") and "red:group:777" in d.get("targets", []) else None)(env.cget("/api/plugins/stats/panel/stats_console").get("data", {})), 10) or {}
        tlist = view.get("targets", [])
        ok("live.targets_explicit_formats_dedup", "red:group:123456" in tlist and "red:group:777" in tlist and tlist.count("wechat:private:wxid_auto1") == 1, tlist)
    finally:
        env.close()


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True, exist_ok=True)
    try:
        test_manifest()
        info = test_history_archive_flow()
        test_stats_live(info)
    finally:
        for p in PROCS:
            if p.poll() is None:
                try:
                    p.kill()
                except Exception:
                    pass
        (WORK / "stats-history-results.json").write_text(json.dumps([{"name": n, "ok": c, "detail": str(d)[:400]} for n, c, d in RESULTS], ensure_ascii=False, indent=2), encoding="utf-8")
    passed = sum(1 for _, c, _ in RESULTS if c)
    print(f"\nSUMMARY {passed}/{len(RESULTS)} passed")
    return 0 if passed == len(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
