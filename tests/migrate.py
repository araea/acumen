#!/usr/bin/env python3
"""旧版实例迁移到当前版本的预览、备份、幂等迁移、目标转换、历史承接、校验、失败回退与源保护验收。"""
import json, os, shutil, sqlite3, subprocess, sys, tomllib
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = Path(os.environ.get("ACUMEN_MIGRATE_TEST_WORK", str(PREFIX / "tmp" / "ac3-migrate")))
RESULTS = []
BJ = timezone(timedelta(hours=8))


def bj_ts(y, m, d, hh=0, mm=0, ss=0):
    return int(datetime(y, m, d, hh, mm, ss, tzinfo=BJ).timestamp())


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "arm64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def staged_manifest(src, dest):
    m = json.loads(Path(src).read_text(encoding="utf-8"))
    m["platform"] = host_platform()
    if m["platform"]["os"] == "windows" and not m.get("entry", "").endswith(".exe"):
        m["entry"] = m.get("entry", "") + ".exe"
    Path(dest).write_text(json.dumps(m, ensure_ascii=False, indent=2), encoding="utf-8")
    return Path(dest)


def ac(*args, expect=0, timeout=180):
    p = subprocess.run([str(BIN / "acumen"), *map(str, args)], cwd=ROOT, capture_output=True, text=True, timeout=timeout)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed {p.returncode}: {args}\n{p.stdout[-1200:]}\n{p.stderr[-1500:]}")
    return p


def dir_stats(path):
    files, size = 0, 0
    if path.exists():
        for p in path.rglob("*"):
            if p.is_file():
                files += 1
                size += p.stat().st_size
    return files, size


MSG_DDL = """CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT UNIQUE, platform TEXT NOT NULL, adapter TEXT,
    login_id TEXT, self_id TEXT, channel_id TEXT NOT NULL, group_id TEXT, user_id TEXT, message_id TEXT,
    text TEXT, payload TEXT, timestamp INTEGER, received_at INTEGER)"""
DAILY_DDL = """CREATE TABLE IF NOT EXISTS daily_stats (
    day TEXT NOT NULL, platform TEXT NOT NULL, channel_id TEXT NOT NULL, group_id TEXT, user_id TEXT NOT NULL,
    count INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (day, platform, channel_id, user_id))"""

# V1 生产 bot.db 真实 33 列 schema（来自只读 PRAGMA table_info(message_records)）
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
GROUP_DAILY_DDL = """CREATE TABLE message_stats_daily (
    guild_id TEXT NOT NULL, stat_date TEXT NOT NULL, guild_name TEXT NOT NULL DEFAULT '', guild_avatar TEXT NOT NULL DEFAULT '',
    msg_count INTEGER NOT NULL DEFAULT 0, text_count INTEGER NOT NULL DEFAULT 0, image_count INTEGER NOT NULL DEFAULT 0,
    voice_count INTEGER NOT NULL DEFAULT 0, video_count INTEGER NOT NULL DEFAULT 0, anim_emoji_count INTEGER NOT NULL DEFAULT 0,
    face_count INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (guild_id, stat_date))"""


def insert_record(con, *, platform="red", self_id="bot_self_qq", mid, ch, ctype, guild, uid, text, ts, uname="昵称"):
    dt = datetime.fromtimestamp(ts, tz=BJ)
    row = {
        "platform": platform, "self_id": self_id, "message_id": mid, "channel_id": ch,
        "channel_type": ctype, "guild_id": guild, "guild_name": "群名" if guild else "",
        "guild_avatar": "", "user_id": uid, "user_name": uname, "member_nick": uname,
        "user_avatar": "", "member_role": "", "content_rich": text, "is_reply": 0,
        "length": len(text), "time": ts, "time_hour": dt.hour, "time_weekday": dt.weekday(),
        "has_image": 0, "image_count": 0, "is_anim_emoji": 0, "has_at": 0, "at_count": 0,
        "face_count": 0, "is_voice": 0, "is_video": 0, "is_music": 0, "is_rps": 0,
        "is_dice": 0, "is_poke": 0, "is_forward": 0,
    }
    cols = list(row.keys())
    con.execute(f"INSERT INTO message_records({','.join(cols)}) VALUES({','.join(['?'] * len(cols))})", tuple(row.values()))


def make_source(root, db_name="acumen.db"):
    root.mkdir(parents=True, exist_ok=True)
    pkg = WORK / f"echo-{root.name}.apkg"
    mp = staged_manifest(ROOT / "crates/plugins/echo/manifest.json", WORK / f"echo-manifest-{root.name}.json")
    ac("pack", "--manifest", mp, "--binary", BIN / "acumen-echo", "--out", pkg)
    ac("install", pkg, "--root", root)
    (root / "data/plugins/echo").mkdir(parents=True, exist_ok=True)
    (root / "data/plugins/echo/state.txt").write_text("plugin-state-keep\n")
    (root / "data/plugins/oai").mkdir(parents=True, exist_ok=True)
    (root / "data/plugins/oai/config.json").write_text(json.dumps({"api_key": "sk-secret-in-data", "agents": []}))
    legacy = root / "data/legacy"
    legacy.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(legacy / "bot.db"))
    con.execute("CREATE TABLE message_records (id INTEGER PRIMARY KEY, platform TEXT, self_id TEXT, text TEXT, time INTEGER)")
    for i in range(5):
        con.execute("INSERT INTO message_records(platform,self_id,text,time) VALUES(?,?,?,?)", ("red", "bot1", f"legacy-{i}", 1000 + i))
    con.commit()
    con.close()
    con = sqlite3.connect(str(root / "data" / db_name))
    con.execute(MSG_DDL)
    con.execute("""CREATE TABLE receipts (receipt_id TEXT PRIMARY KEY, op_id TEXT, idem_key TEXT, plugin_id TEXT, feature TEXT, generation INTEGER, channel_id TEXT, group_id TEXT, login_id TEXT, platform TEXT, self_id TEXT, actor TEXT, call_chain TEXT, status TEXT, message_ids TEXT, detail TEXT, text TEXT, reply_to TEXT, sent_after_ms INTEGER DEFAULT 0, reconcile_attempts INTEGER DEFAULT 0, next_reconcile INTEGER DEFAULT 0, resolved_at INTEGER DEFAULT 0, created_at INTEGER, updated_at INTEGER)""")
    con.execute("CREATE TABLE kv (feature TEXT NOT NULL, plugin_id TEXT NOT NULL, key TEXT NOT NULL, value TEXT NOT NULL, updated_at INTEGER NOT NULL, PRIMARY KEY (feature, key))")
    con.execute("CREATE TABLE tasks (id TEXT PRIMARY KEY, plugin_id TEXT NOT NULL, feature TEXT NOT NULL, generation INTEGER NOT NULL, login_id TEXT, channel_id TEXT, payload TEXT, every_seconds INTEGER NOT NULL, next_run INTEGER NOT NULL, active INTEGER NOT NULL DEFAULT 1, last_run INTEGER DEFAULT 0, failures INTEGER DEFAULT 0, last_error TEXT DEFAULT '', created_at INTEGER, updated_at INTEGER)")
    con.execute("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
    con.execute("CREATE TABLE audit (id INTEGER PRIMARY KEY AUTOINCREMENT, ts INTEGER NOT NULL, actor TEXT, action TEXT NOT NULL, detail TEXT)")
    con.execute("INSERT INTO messages(event_id,platform,channel_id,text,timestamp,received_at) VALUES('e1','red','g1','hello',1,1000)")
    con.execute("INSERT INTO receipts(receipt_id,status) VALUES('r1','sent')")
    con.execute("INSERT INTO kv(feature,plugin_id,key,value,updated_at) VALUES('echo','echo','k','{\"a\":1}',1)")
    con.execute("INSERT INTO tasks(id,plugin_id,feature,generation,every_seconds,next_run) VALUES('t1','echo','echo',1,60,1)")
    con.execute("INSERT INTO meta(key,value) VALUES('m1','v1')")
    con.execute("INSERT INTO audit(ts,action) VALUES(1,'init')")
    con.commit()
    con.close()
    (root / "resources").mkdir(exist_ok=True)
    (root / "resources/console").write_text("asset\n")
    (root / "trust").mkdir(exist_ok=True)
    (root / "trust/root.json").write_text('{"trust":1}\n')
    (root / "state/tuf").mkdir(parents=True, exist_ok=True)
    (root / "state/tuf/timestamp.json").write_text('{"version":99,"stale":"from-old-source"}\n')
    (root / "state/tuf/snapshot.json").write_text('{"version":99}\n')
    (root / "state/catalog.json").write_text('{"packages":[]}\n')
    (root / "config.toml").write_text('command_prefix = ["!"]\n\n[plugins.echo]\nenabled = true\ncustom_unknown = 7\n\n[plugins.keep_unknown]\nfoo = "bar"\n')


def test_v2_migration():
    src = WORK / "legacy-host-src"
    dst = WORK / "clean-dst"
    make_source(src)
    src_before = (dir_stats(src / "data"), (src / "config.toml").read_text())
    plan = json.loads(ac("migrate", "--from", src, "--plan", "--root", dst).stdout)
    ok("migrate2.plan_kind", plan.get("kind") == "v2" and plan.get("packages_count") == 1 and plan.get("legacy_records") == 5, {k: plan.get(k) for k in ["kind", "packages_count", "legacy_records"]})
    ok("migrate2.plan_counts", plan.get("acumen_db_counts", {}).get("messages") == 1 and plan.get("acumen_db_counts", {}).get("kv") == 1, plan.get("acumen_db_counts"))
    ok("migrate2.plan_no_conflicts", plan.get("conflicts") == [], plan.get("conflicts"))
    ok("migrate2.plan_does_not_touch_source_or_target_data", not (dst / "config.toml").exists())
    pid = plan["plan_id"]
    applied = json.loads(ac("migrate", "--apply", pid, "--root", dst).stdout)
    ok("migrate2.apply_ok", applied.get("ok") and not applied.get("already_applied") and applied.get("verify", {}).get("ok"), applied.get("verify", {}).get("errors"))
    ok("migrate2.config_exact_copy", (dst / "config.toml").read_text() == (src / "config.toml").read_text() and (dst / "config.toml").stat().st_mode & 0o777 == 0o600)
    ok("migrate2.data_copied", (dst / "data/plugins/echo/state.txt").read_text() == "plugin-state-keep\n" and (dst / "data/plugins/oai/config.json").exists())
    ok("migrate2.legacy_present", (dst / "data/legacy/bot.db").exists() and abs((dst / "data/legacy/bot.db").stat().st_size - (src / "data/legacy/bot.db").stat().st_size) == 0)
    ok("migrate2.target_db_is_acumen_db", (dst / "data/acumen.db").is_file() and not (dst / "data/acumen2.db").exists())
    echo_ver = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())["version"]
    ok("migrate2.packages_and_trust", (dst / f"packages/echo/{echo_ver}").is_dir() and (dst / "state/packages.json").exists() and (dst / "trust/root.json").exists(), echo_ver)
    ok("migrate2.no_stale_tuf_copied", not (dst / "state/tuf").exists(), list((dst / "state").iterdir()))
    again = json.loads(ac("migrate", "--apply", pid, "--root", dst).stdout)
    ok("migrate2.idempotent", again.get("already_applied") is True and again.get("ok") is True, again.get("already_applied"))
    ver = json.loads(ac("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_ok", ver.get("ok") is True and ver.get("integrity") == "ok" and ver.get("legacy_records") == 5 and ver.get("source_intact") is True and ver.get("config_changed") is False, ver.get("errors"))
    (dst / "config.toml").write_text((dst / "config.toml").read_text() + "\n# post-migration setting\n")
    ver2 = json.loads(ac("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_allows_post_migration_config", ver2.get("ok") is True and ver2.get("config_changed") is True, ver2.get("errors"))
    (dst / "data/plugins/echo/state-2.txt").write_text("more-plugin-state\n")
    ver3 = json.loads(ac("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_allows_post_migration_data_growth", ver3.get("ok") is True and any(g.get("name") == "plugins" for g in ver3.get("data_growth", [])), ver3.get("errors"))
    (dst / "state/tuf").mkdir(parents=True, exist_ok=True)
    (dst / "state/tuf/timestamp.json").write_text('{"version":200,"fresh":true}\n')
    ver4 = json.loads(ac("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_allows_new_native_tuf_after_run", ver4.get("ok") is True, ver4.get("errors"))
    ok("migrate2.source_untouched_by_apply", (dir_stats(src / "data"), (src / "config.toml").read_text()) == src_before)

    rb = json.loads(ac("migrate", "--rollback", "--root", dst).stdout)
    ok("migrate2.rollback_ok", rb.get("ok") and rb.get("rolled_back") and not (dst / "config.toml").exists() and not (dst / "data/acumen.db").exists() and not (dst / "packages/echo").exists(), rb)
    ok("migrate2.rollback_source_intact", (dir_stats(src / "data"), (src / "config.toml").read_text()) == src_before)

    ac("migrate", "--apply", pid, "--root", dst)
    con = sqlite3.connect(str(dst / "data/acumen.db"))
    con.execute("INSERT INTO messages(event_id,platform,channel_id,text,timestamp,received_at) VALUES('new-1','red','g1','after-migrate',2,2000)")
    con.commit()
    con.close()
    refused = ac("migrate", "--rollback", "--root", dst, expect=None)
    ok("migrate2.rollback_refuses_written_data", refused.returncode != 0 and "新数据" in refused.stderr, refused.stderr[-120:])
    forced = json.loads(ac("migrate", "--rollback", "--force", "--root", dst).stdout)
    ok("migrate2.rollback_force_stashes", forced.get("ok") and Path(forced["stashed_to"]).exists() and any(Path(forced["stashed_to"]).rglob("acumen.db")))

    ac("migrate", "--apply", pid, "--root", dst)
    (src / "config.toml").write_text((src / "config.toml").read_text() + "\n# changed\n")
    ac("migrate", "--rollback", "--force", "--root", dst)
    bad = ac("migrate", "--apply", pid, "--root", dst, expect=None)
    ok("migrate2.stale_plan_refused", bad.returncode != 0 and "发生变化" in bad.stderr, bad.stderr[-120:])
    (src / "config.toml").write_text((src / "config.toml").read_text().replace("\n# changed\n", ""))


def test_v2_acumen2_source_and_failure_rollback():
    src2 = WORK / "src-old-dbname"
    dst2 = WORK / "dst-old-dbname"
    make_source(src2, db_name="acumen2.db")
    plan2 = json.loads(ac("migrate", "--from", src2, "--plan", "--root", dst2).stdout)
    ok("migrate2.reads_acumen2_source", plan2.get("acumen_db_counts", {}).get("messages") == 1, plan2.get("acumen_db_counts"))
    ac("migrate", "--apply", plan2["plan_id"], "--root", dst2)
    ok("migrate2.acumen2_renamed_to_acumen_in_target", (dst2 / "data/acumen.db").is_file() and not (dst2 / "data/acumen2.db").exists())
    ac("migrate", "--rollback", "--root", dst2)

    src_f = WORK / "src-fail-verify"
    dst_f = WORK / "dst-fail-verify"
    make_source(src_f)
    dst_f.mkdir(parents=True, exist_ok=True)
    pre_cfg = 'instance_name = "目标迁移前"\ncommand_prefix = ["#"]\n'
    (dst_f / "config.toml").write_text(pre_cfg)
    (dst_f / "data").mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(dst_f / "data/acumen.db"))
    con.execute(MSG_DDL)
    con.execute("INSERT INTO messages(event_id,platform,channel_id,text,timestamp,received_at) VALUES('pre-msg','red','g0','pre-existing',5,5000)")
    con.commit()
    con.close()
    plan_f = json.loads(ac("migrate", "--from", src_f, "--plan", "--root", dst_f).stdout)
    pid_f = plan_f["plan_id"]
    echo_ver = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())["version"]
    entry = src_f / f"packages/echo/{echo_ver}/bin/acumen-echo"
    with open(entry, "ab") as f:
        f.write(b"corrupted-by-test")
    p = ac("migrate", "--apply", pid_f, "--root", dst_f, expect=None)
    ok("migrate2.verify_failure_apply_rejected", p.returncode != 0 and "校验失败" in p.stderr, p.stderr[-200:])
    st_state = json.loads((dst_f / "state/migration2.json").read_text())
    ok("migrate2.apply_failed_state_written", st_state.get("status") == "apply_failed" and bool(st_state.get("pre_migration_dir")), st_state)
    ok("migrate2.failed_apply_left_partial_target", (dst_f / "config.toml").read_text() != pre_cfg)
    ver_fail = ac("migrate", "--verify", "--root", dst_f, expect=None)
    ok("migrate2.verify_on_failed_apply_reports_not_ok", ver_fail.returncode == 2 and json.loads(ver_fail.stdout).get("ok") is False)
    rb_f = json.loads(ac("migrate", "--rollback", "--root", dst_f).stdout)
    ok("migrate2.rollback_after_apply_failed_ok", rb_f.get("ok") and rb_f.get("rolled_back") and rb_f.get("status_before") == "apply_failed", rb_f)
    con = sqlite3.connect(str(dst_f / "data/acumen.db"))
    msgs = con.execute("SELECT event_id FROM messages").fetchall()
    con.close()
    ok("migrate2.rollback_restores_pre_target_config_and_data", (dst_f / "config.toml").read_text() == pre_cfg and msgs == [("pre-msg",)] and not (dst_f / "state/migration2.json").exists(), (msgs,))

    src_f2 = WORK / "src-crash-applying"
    dst_f2 = WORK / "dst-crash-applying"
    make_source(src_f2)
    pl2 = json.loads(ac("migrate", "--from", src_f2, "--plan", "--root", dst_f2).stdout)
    ac("migrate", "--apply", pl2["plan_id"], "--root", dst_f2)
    sf = dst_f2 / "state/migration2.json"
    j = json.loads(sf.read_text())
    j["status"] = "applying"
    sf.write_text(json.dumps(j, ensure_ascii=False))
    rb2 = json.loads(ac("migrate", "--rollback", "--root", dst_f2).stdout)
    ok("migrate2.rollback_from_applying_status", rb2.get("ok") and not (dst_f2 / "config.toml").exists() and not (dst_f2 / "state/migration2.json").exists(), rb2)


def build_v1_source(root):
    (root / "data/autoreply").mkdir(parents=True, exist_ok=True)
    (root / "data/gles").mkdir(parents=True, exist_ok=True)
    (root / "data/autoreply/rules.json").write_text(json.dumps({"text": "旧规则"}), encoding="utf-8")
    (root / "data/gles/paper1.txt").write_text("paper-state\n", encoding="utf-8")
    (root / "config.toml").write_text(
        '''command_prefix = ["!"]
browser_path = "/usr/bin/chromium-browser"

[[bots]]
protocol = "satori"
module = "satori_qq"
url = "http://127.0.0.1:13001"
token = "v1-qq-token-secret"

[[bots]]
module = "satori_wx"

[anti_recall]
enabled = true
target = "123456, private:654321, user:wxid_friend1, 778899@chatroom, wxid_boss"
ignore_users = ["u_ignore"]

[ai_news]
enabled = true
groups = ["111", 222]
private_users = ["333", "wxid_wx1"]
targets = ["wechat:private:wxid_wx2", "444"]
target = "private:555"

[stats]
enabled = true
top_n = 8

[ambient]
enabled = false
groups = ["g_keep"]

[meta_filter]
enabled = true
[ctl]
enabled = true
[console]
port = 7802
[logger]
enabled = true
[recorder]
enabled = true
[restart]
enabled = true

[channels.stats]
white = [999001, "999002"]

[mystery_mod]
foo = 1
''',
        encoding="utf-8",
    )
    con = sqlite3.connect(str(root / "data/bot.db"))
    con.execute(MSG_RECORDS_DDL)
    con.execute(USER_DAILY_DDL)
    con.execute(GROUP_DAILY_DDL)
    t1 = bj_ts(2026, 11, 1, 10, 0)
    t2 = bj_ts(2026, 11, 2, 11, 0)
    for i in range(4):
        insert_record(con, mid=f"g-1101-a-{i}", ch="123456", ctype=0, guild="123456", uid="u_a", text=f"群聊早安记录{i}", ts=t1 + i * 60)
    for i in range(2):
        insert_record(con, mid=f"g-1101-b-{i}", ch="123456", ctype=0, guild="123456", uid="u_b", text=f"群友乙发言{i}", ts=t1 + 300 + i * 60)
    for i in range(3):
        insert_record(con, mid=f"g-1102-a-{i}", ch="123456", ctype=0, guild="123456", uid="u_a", text=f"次日甲发言{i}", ts=t2 + i * 60)
    insert_record(con, mid="g-1102-b-0", ch="123456", ctype=0, guild="123456", uid="u_b", text="次日乙发言", ts=t2 + 200)
    insert_record(con, mid="p-qq-1", ch="654321", ctype=1, guild="", uid="654321", text="qq私聊秘密一", ts=t1 + 3600)
    insert_record(con, mid="p-qq-2", ch="private:654321", ctype=1, guild="", uid="654321", text="qq私聊秘密二", ts=t1 + 3700)
    insert_record(con, platform="wechat", self_id="wx_bot", mid="wx-g-1", ch="wxg_1@chatroom", ctype=0, guild="wxg_1@chatroom", uid="wxid_member1", text="微信群消息一", ts=t1 + 4000)
    insert_record(con, platform="wechat", self_id="wx_bot", mid="wx-g-2", ch="wxg_1@chatroom", ctype=0, guild="wxg_1@chatroom", uid="wxid_member2", text="微信群消息二", ts=t1 + 4100)
    insert_record(con, platform="wechat", self_id="wx_bot", mid="wx-p-1", ch="wxid_peer", ctype=1, guild="", uid="wxid_peer", text="微信私聊消息", ts=t1 + 4200)
    t_overlap = bj_ts(2026, 12, 23, 15, 0)
    insert_record(con, mid="overlap-mid-1", ch="123456", ctype=0, guild="123456", uid="u_a", text="交界重叠消息", ts=t_overlap)

    urows = [
        ("123456", "2026-11-01", "u_a", 4),
        ("123456", "2026-11-01", "u_b", 2),
        ("123456", "2026-11-02", "u_a", 3),
        ("123456", "2026-11-02", "u_b", 1),
        ("123456", "2026-12-23", "u_a", 99),
        ("wxg_1@chatroom", "2026-11-01", "wxid_member1", 1),
        ("wxg_1@chatroom", "2026-11-01", "wxid_member2", 1),
    ]
    for r in urows:
        con.execute("INSERT INTO message_user_stats_daily(guild_id,stat_date,user_id,msg_count) VALUES(?,?,?,?)", r)
    con.execute("INSERT INTO message_stats_daily(guild_id,stat_date,msg_count) VALUES('123456','2026-11-01',6),('123456','2026-11-02',4)")
    con.commit()
    con.close()


def make_pre_target(dst):
    dst.mkdir(parents=True, exist_ok=True)
    pre_cfg = 'instance_name = "迁移前目标"\ncommand_prefix = ["/"]\n'
    (dst / "config.toml").write_text(pre_cfg, encoding="utf-8")
    (dst / "data").mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(dst / "data/acumen.db"))
    con.execute(MSG_DDL)
    con.execute(DAILY_DDL)
    t_pre = bj_ts(2026, 12, 23, 15, 5)
    con.execute("INSERT INTO messages(event_id,platform,login_id,channel_id,group_id,user_id,message_id,text,timestamp,received_at) VALUES('pre-native-1','red','red:bot_self_qq','123456','123456','u_a','overlap-mid-1','交界重叠消息',?,?)", (t_pre - 120, (t_pre - 120) * 1000))
    con.execute("INSERT INTO messages(event_id,platform,login_id,channel_id,group_id,user_id,message_id,text,timestamp,received_at) VALUES('pre-native-2','red','red:bot_self_qq','123456','123456','u_c','native-other-2','实时第二条',?,?)", (t_pre, t_pre * 1000))
    con.execute("INSERT INTO daily_stats(day,platform,channel_id,group_id,user_id,count) VALUES('2026-12-23','red','123456','123456','u_a',7)")
    con.commit()
    con.close()
    return pre_cfg


def test_v1_migration():
    src = WORK / "v1-source"
    dst = WORK / "v1-dst"
    build_v1_source(src)
    pre_cfg = make_pre_target(dst)
    src_cfg_before = (src / "config.toml").read_bytes()
    src_db_size_before = (src / "data/bot.db").stat().st_size

    plan = json.loads(ac("migrate", "--from", src, "--plan", "--root", dst).stdout)
    statuses = {f["id"]: f["status"] for f in plan["features"]}
    ok("v1m.plan_feature_kinds", statuses.get("anti_recall") == "migrated" and statuses.get("ai_news") == "migrated" and statuses.get("stats") == "migrated"
       and all(statuses.get(k) == "builtin" for k in ["meta_filter", "ctl", "console", "logger", "recorder", "restart"])
       and statuses.get("mystery_mod") == "preserved_unmigrated", statuses)
    ok("v1m.plan_warnings_plain", any("mystery_mod" in w for w in plan.get("warnings", [])) and any("内置" in w or "宿主" in w for w in plan.get("warnings", [])), plan.get("warnings"))
    ok("v1m.plan_does_not_touch_target", (dst / "config.toml").read_text() == pre_cfg)
    pid = plan["plan_id"]
    applied = json.loads(ac("migrate", "--apply", pid, "--root", dst).stdout)
    ok("v1m.apply_ok", applied.get("ok") and not applied.get("already_applied"), str(applied)[:300])
    rep = applied.get("report", {})
    ok("v1m.apply_imported_and_archived_history", rep.get("history_import", {}).get("complete") is True and (rep.get("history_archive") or {}).get("archived") is True, rep.get("history_archive"))

    cfg = tomllib.loads((dst / "config.toml").read_text(encoding="utf-8"))
    bots = cfg.get("bots", [])
    ok("v1m.bots_default_enabled_and_preserved", len(bots) == 2 and bots[0]["enabled"] is True and bots[0]["protocol"] == "satori"
       and bots[0]["url"] == "http://127.0.0.1:13001" and bots[0]["token"] == "v1-qq-token-secret" and bots[0]["module"] == "satori_qq"
       and bots[1]["enabled"] is True and bots[1]["url"] == "" and bots[1]["token"] == "" and bots[1]["module"] == "satori_wx", [{k: v for k, v in b.items() if k != "token"} for b in bots])

    ar = cfg["plugins"]["anti_recall"]
    want_ar = {"red:group:123456", "red:private:654321", "wechat:private:wxid_friend1", "wechat:group:778899@chatroom", "wechat:private:wxid_boss"}
    ok("v1m.anti_recall_targets_explicit", set(ar.get("targets", [])) == want_ar and ar.get("target") == "" and "u_ignore" in ar.get("exclude_users", []), ar.get("targets"))

    an = cfg["plugins"]["ai_news"]
    want_an = {"red:group:111", "red:group:222", "red:private:333", "wechat:private:wxid_wx1", "wechat:private:wxid_wx2", "red:group:444", "red:private:555"}
    ok("v1m.ai_news_targets_merged_unique", set(an.get("targets", [])) == want_an and len(an.get("targets", [])) == len(want_an)
       and an.get("groups") == [] and an.get("private_users") == [] and an.get("target") == "", an.get("targets"))

    st = cfg["plugins"]["stats"]
    ok("v1m.stats_targets_from_channels_and_no_junk_sections", st.get("targets") == ["red:group:999001", "red:group:999002"] and st.get("top_n") == 8, st)
    ok("v1m.ambient_groups_untouched", cfg["plugins"]["ambient"].get("groups") == ["g_keep"] and cfg["plugins"]["ambient"].get("enabled") is False)
    ok("v1m.no_junk_plugin_sections", all(k not in cfg["plugins"] for k in ["meta_filter", "ctl", "console", "logger", "recorder", "restart", "mystery_mod"]), sorted(cfg["plugins"].keys()))
    ok("v1m.host_keys_and_clean_extra", cfg.get("command_prefix") == ["!"] and cfg.get("browser_path") == "/usr/bin/chromium-browser"
       and cfg.get("channels", {}).get("stats", {}).get("white") == ["999001", "999002"]
       and "legacy_bots_raw" not in cfg and "legacy_migration" not in cfg, list(cfg.keys()))

    ok("v1m.plugin_data_copied_and_archived", (dst / "data/plugins/autoreply/rules.json").is_file() and (dst / "data/legacy/autoreply/rules.json").is_file() and (dst / "data/plugins/gles/paper1.txt").read_text() == "paper-state\n")
    ok("v1m.bot_db_moved_out_of_data_legacy", not (dst / "data/legacy/bot.db").exists() and (dst / "backups/history-archive/bot.db").is_file(), list((dst / "backups/history-archive").glob("*")))
    ok("v1m.target_db_name_clean", (dst / "data/acumen.db").is_file() and not (dst / "data/acumen2.db").exists())

    con = sqlite3.connect(str(dst / "data/acumen.db"))
    hist_total = con.execute("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'hist:%'").fetchone()[0]
    priv_bad = con.execute("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'hist:%' AND COALESCE(group_id,'') != '' AND (channel_id LIKE 'private:%' OR channel_id IN ('wxid_peer','654321'))").fetchone()[0]
    qq_priv_rows = con.execute("SELECT channel_id, group_id FROM messages WHERE event_id LIKE 'hist:%' AND text LIKE 'qq私聊秘密%' ORDER BY message_id").fetchall()
    wx_priv_rows = con.execute("SELECT channel_id, group_id FROM messages WHERE event_id LIKE 'hist:%' AND text='微信私聊消息'").fetchall()
    wx_group_rows = con.execute("SELECT channel_id, group_id FROM messages WHERE event_id LIKE 'hist:%' AND text LIKE '微信群消息%' ORDER BY message_id").fetchall()
    overlap_cnt = con.execute("SELECT COUNT(*) FROM messages WHERE message_id='overlap-mid-1'").fetchone()[0]
    sample_payload = json.loads(con.execute("SELECT payload FROM messages WHERE event_id LIKE 'hist:%' LIMIT 1").fetchone()[0])
    ds_ua_d1 = con.execute("SELECT count FROM daily_stats WHERE day='2026-11-01' AND channel_id='123456' AND user_id='u_a'").fetchone()[0]
    ds_native_overlap_day = con.execute("SELECT count FROM daily_stats WHERE day='2026-12-23' AND channel_id='123456' AND user_id='u_a'").fetchone()[0]
    daily_sum_before = con.execute("SELECT COALESCE(SUM(count),0) FROM daily_stats").fetchone()[0]
    con.close()

    ok("v1m.history_counts_and_private_clean", hist_total == 15 and priv_bad == 0 and len(qq_priv_rows) == 2 and all(r == ("private:654321", "") for r in qq_priv_rows), (hist_total, qq_priv_rows))
    ok("v1m.wx_private_and_group_conventions", wx_priv_rows == [("wxid_peer", "")] and wx_group_rows == [("wxg_1@chatroom", "wxg_1@chatroom"), ("wxg_1@chatroom", "wxg_1@chatroom")], (wx_priv_rows, wx_group_rows))
    ok("v1m.overlap_dedup_with_native_messages", overlap_cnt == 1, overlap_cnt)
    ok("v1m.payload_source_and_fields", sample_payload.get("source") == "history-v1" and "user_name" in sample_payload, sample_payload)
    ok("v1m.daily_stats_imported_exact", ds_ua_d1 == 4, ds_ua_d1)
    ok("v1m.daily_stats_skips_native_covered_day", ds_native_overlap_day == 7, ds_native_overlap_day)

    h_verify = ac("history", "verify", "--root", dst)
    ok("v1m.history_verify_after_archive", json.loads(h_verify.stdout).get("ok") is True)
    h_status = json.loads(ac("history", "status", "--root", dst).stdout)
    ok("v1m.history_status_locates_archive", h_status.get("exists") is True and h_status.get("archived") is True and h_status.get("complete") is True and h_status.get("imported_rows") == 15, {k: h_status.get(k) for k in ["path", "exists", "archived", "complete", "imported_rows"]})
    h_q = json.loads(ac("history", "query", "--root", dst, "--login", "red:bot_self_qq", "--keyword", "私聊秘密", "--limit", "10").stdout)
    ok("v1m.history_query_from_archive", h_q.get("count") == 2 and all(m["text"].startswith("qq私聊秘密") for m in h_q["messages"]), h_q.get("count"))
    again_imp = json.loads(ac("history", "import", "--root", dst).stdout)
    con = sqlite3.connect(str(dst / "data/acumen.db"))
    daily_sum_after = con.execute("SELECT COALESCE(SUM(count),0) FROM daily_stats").fetchone()[0]
    con.close()
    ok("v1m.reimport_after_archive_idempotent", again_imp.get("inserted") == 0 and daily_sum_after == daily_sum_before, (again_imp.get("inserted"), daily_sum_before, daily_sum_after))

    ver = json.loads(ac("migrate", "--verify", "--root", dst).stdout)
    ok("v1m.verify_ok", ver.get("ok") is True, ver.get("checks"))
    again = json.loads(ac("migrate", "--apply", pid, "--root", dst).stdout)
    ok("v1m.apply_idempotent", again.get("already_applied") is True)

    pre_backups = sorted(p.name for p in (dst / "backups").glob("pre-migration-*"))
    rb = json.loads(ac("migrate", "--rollback", "--root", dst).stdout)
    ok("v1m.rollback_ok_without_force", rb.get("ok") and rb.get("rolled_back_plan") == pid, rb)
    ok("v1m.rollback_restores_clean_pre_state", (dst / "config.toml").read_text(encoding="utf-8") == pre_cfg
       and not (dst / "state/migration.json").exists() and not (dst / "data/legacy").exists(), "config/state/legacy mismatch")
    con = sqlite3.connect(str(dst / "data/acumen.db"))
    post_rb_msgs = sorted(r[0] for r in con.execute("SELECT event_id FROM messages").fetchall())
    con.close()
    ok("v1m.rollback_restores_pre_db_rows", post_rb_msgs == ["pre-native-1", "pre-native-2"], post_rb_msgs)
    ok("v1m.rollback_keeps_pre_backups_and_source", all((dst / "backups" / name).is_dir() for name in pre_backups) and len(pre_backups) >= 1
       and (src / "config.toml").read_bytes() == src_cfg_before and (src / "data/bot.db").stat().st_size == src_db_size_before)

    src_arr = WORK / "v1-source-arr"
    (src_arr / "data").mkdir(parents=True, exist_ok=True)
    (src_arr / "config.toml").write_text('[[bots]]\nmodule = "satori_qq"\nurl = "http://127.0.0.1:13001"\n[anti_recall]\ntarget = ["private:111", "222", "wxid_arr"]\n', encoding="utf-8")
    dst_arr = WORK / "v1-dst-arr"
    pl_arr = json.loads(ac("migrate", "--from", src_arr, "--plan", "--root", dst_arr).stdout)
    ac("migrate", "--apply", pl_arr["plan_id"], "--root", dst_arr)
    cfg_arr = tomllib.loads((dst_arr / "config.toml").read_text(encoding="utf-8"))
    ok("v1m.anti_recall_array_target_converted", set(cfg_arr["plugins"]["anti_recall"]["targets"]) == {"red:private:111", "red:group:222", "wechat:private:wxid_arr"}, cfg_arr["plugins"]["anti_recall"]["targets"])


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True, exist_ok=True)
    for name in ["acumen", "acumen-echo"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}")
    try:
        test_v2_migration()
        test_v2_acumen2_source_and_failure_rollback()
        test_v1_migration()
    finally:
        (WORK / "migrate-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
    passed = sum(1 for r in RESULTS if r["ok"])
    print(f"\nSUMMARY {passed}/{len(RESULTS)} passed")
    return 0 if passed == len(RESULTS) else 1


if __name__ == "__main__":
    sys.exit(main())
