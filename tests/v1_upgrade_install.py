#!/usr/bin/env python3
"""一次性 1.x 一键升级 install.sh --migrate-v1 隔离验收（真实 runit + 真实签名包 + mock Satori）。
覆盖：旧配置含已删除/不兼容字段仍迁移成功、模块账号自动跟随并连上 mock Satori、
历史库承接、旧目录/旧服务/旧 CLI/迁移备份全部清理、打开 Termux 自动唤醒脚本写入。
"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, tempfile, threading, time, tomllib, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
MOCK = BIN / "acumen-mock-satori"
MATRIX = ROOT / "dist/acumen-v3-android-arm64-9.0.0"
WORK = PREFIX / "tmp" / "acumen-v1-upgrade-test"
RESULTS = []
PROCS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:600]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:260]) if detail and not cond else ""), flush=True)
    return bool(cond)


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def wait_until(fn, timeout=30, interval=0.2):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def read_alive(pid):
    try:
        s = open(f"/proc/{int(pid)}/stat").read(); return s[s.rfind(")") + 2] != "Z"
    except Exception:
        return False


def api_state(root):
    raw = (Path(root) / "state/console-url.txt").read_text(encoding="utf-8").strip().splitlines()[0]
    u = urllib.parse.urlsplit(raw); t = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request(f"http://{u.netloc}/api/state", headers={"Cookie": "acumen_token=" + t})
    with urllib.request.urlopen(req, timeout=3) as r:
        return json.loads(r.read().decode())


def make_old(root, db_rows=2):
    (root / "data/gles").mkdir(parents=True)
    (root / "data/autoreply").mkdir(parents=True)
    (root / "data/gles/state.txt").write_text("paper-old\n", encoding="utf-8")
    (root / "data/autoreply/rules.json").write_text('{"rules":[{"id":1}]}', encoding="utf-8")
    (root / "config.toml").write_text('''command_prefix = ["/"]
[global_filter]
enable_blacklist = true
blacklist = ["998877"]

[[bots]]
enabled = true
protocol = "satori"
module = "satori_qq"

[[bots]]
enabled = true
protocol = "satori"
module = "satori_wx"

[console]
enabled = true
port = 7800

[meta_filter]
enabled = true
[ctl]
enabled = true
[logger]
enabled = true
[recorder]
enabled = true

[gles]
enabled = true
summary_scale = 3.0
ledger_enabled = true
poll_seconds = 10
summary_scale_bad_removed = "old"
removed_string_field = "gone"

[lurker]
enabled = true
days = "not-a-number"

[welcome]
enabled = true
[welcome.phrases]
task_any = ["旧版说法"]
[welcome.groups]

[fake_title]
enabled = true
foo = 1

[kanban_remind]
enabled = true
poll_seconds = 180

[autoreply]
enabled = true

[video_parse]
enabled = false
max_size_mb = 20
''', encoding="utf-8")
    (root / "acumen").write_text("#!/bin/sh\necho 1.167.0\n", encoding="utf-8")
    (root / "acumen").chmod(0o755)
    con = sqlite3.connect(str(root / "data/bot.db"))
    con.execute("""CREATE TABLE message_records (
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
        is_dice boolean NOT NULL, is_poke boolean NOT NULL, is_forward boolean NOT NULL)""")
    for i in range(db_rows):
        ts = 1700000000 + i * 60
        con.execute("""INSERT INTO message_records(platform,self_id,message_id,channel_id,channel_type,
            guild_id,guild_name,guild_avatar,user_id,user_name,member_nick,user_avatar,member_role,
            content_rich,is_reply,length,time,time_hour,time_weekday,has_image,image_count,
            is_anim_emoji,has_at,at_count,face_count,is_voice,is_video,is_music,is_rps,is_dice,is_poke,is_forward)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)""",
            ("red", "12345", f"old-{i}", "456", 0, "456", "群", "", "u1", "甲", "甲", "", "",
             f"旧消息{i}", 0, 4, ts, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0))
    con.commit(); con.close()


def build_offline(dest, bad=False):
    if dest.exists(): shutil.rmtree(dest)
    (dest / "packages").mkdir(parents=True)
    shutil.copy2(BIN / "acumen", dest / "acumen")
    (dest / "acumen").chmod(0o755)
    for f in sorted((MATRIX / "packages").glob("*.apkg")):
        shutil.copy2(f, dest / "packages" / f.name)
    shutil.copytree(MATRIX / "console-assets", dest / "console-assets")
    (dest / "build-meta.json").write_text(json.dumps({"host": "acumen", "version": json.loads((ROOT / "docs/release-meta.json").read_text())["version"]}), encoding="utf-8")
    if bad:
        # 损坏控制台签名让安装失败，用于验证自动恢复旧版
        b = dest / "console-assets/bundle.json"
        b.write_text(b.read_text().replace('"key_id"', '"key_id" ', 1).replace('"signature": "', '"signature": "x', 1), encoding="utf-8")


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    sbx = Path(tempfile.mkdtemp(prefix="case-v1-", dir=str(WORK)))
    root = sbx / "acumen"
    modules = sbx / "modules"; (modules / "satori_qq").mkdir(parents=True)
    mport = free_port()
    mod_token = "module-token-abc123"
    mlog = open(sbx / "mock.log", "wb")
    mock = subprocess.Popen([str(MOCK), "--listen", f"127.0.0.1:{mport}", "--platform", "red",
                             "--adapter", "satori-qq", "--self-id", "12345", "--token", mod_token],
                            stdin=subprocess.DEVNULL, stdout=mlog, stderr=subprocess.STDOUT)
    PROCS.append(mock)
    ok_ready = wait_until(lambda: socket.create_connection(("127.0.0.1", mport), timeout=1) and True, 10)
    if not ok_ready:
        print("mock not ready"); return 1
    (modules / "satori_qq/config.json").write_text(json.dumps({"port": mport, "token": mod_token}), encoding="utf-8")

    make_old(root)
    # old CLI / old runit services / old logs / old home marker
    old_cli = sbx / "bin-link/acumen"; old_cli.parent.mkdir(parents=True)
    old_cli.write_text("#!/bin/sh\n# old v1 cli\nexit 0\n", encoding="utf-8"); old_cli.chmod(0o755)
    old_svc = sbx / "service/acumen"; (old_svc / "supervise").mkdir(parents=True)
    (old_svc / "run").write_text(f"#!/bin/sh\nexec {root}/acumen serve\n", encoding="utf-8"); (old_svc / "run").chmod(0o755)
    panel = sbx / "service/acumen-panel"; panel.mkdir(parents=True)
    (panel / "run").write_text("#!/bin/sh\nexec old panel\n", encoding="utf-8"); (panel / "run").chmod(0o755)
    home_record = sbx / "prefix/var/lib/acumen/home"
    # use sandbox paths overrides but keep prefix real for old home? set ACUMEN_BIN_LINK_DIR etc; old home path is real PREFIX/var/lib/acumen/home -> don't touch real!
    offline = WORK / "offline"
    build_offline(offline)
    cport = free_port()
    env = {k: v for k, v in os.environ.items() if not k.startswith("ACUMEN") and k not in ("SVDIR", "TMPDIR")}
    env.update({
        "PATH": str(PREFIX / "bin") + ":" + env.get("PATH", "/system/bin"),
        "HOME": os.environ.get("HOME", str(Path.home())),
        "ACUMEN_SANDBOX_BASE": str(sbx),
        "ACUMEN_SVDIR": str(sbx / "service"),
        "ACUMEN_SHORTCUTS_DIR": str(sbx / "shortcuts"),
        "ACUMEN_SERVICE_D_DIR": str(sbx / "service.d"),
        "ACUMEN_BOOT_DIR": str(sbx / "boot"),
        "ACUMEN_BIN_LINK_DIR": str(sbx / "bin-link"),
        "ACUMEN_TERMUX_PROPERTIES": str(sbx / "termux.properties"),
        "ACUMEN_BASHRC": str(sbx / "bashrc"),
        "ACUMEN_LOCK_FILE": str(sbx / "install.lock"),
        "ACUMEN_FORBID_PORTS": "3001,5601",
        "ACUMEN_SATORI_MODULE_ROOT": str(modules),
        "ACUMEN_V1_HOME": str(root),
    })
    t0 = time.time()
    p = subprocess.run(["bash", str(ROOT / "install.sh"), "--offline-dir", str(offline), "--root", str(root),
                        "--migrate-v1", "--service", "acumen", "--console-port", str(cport), "--skip-deps"],
                       env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=240)
    out = p.stdout + p.stderr
    ok("exit0", p.returncode == 0, out[-2000:])
    ok("no_token_leak", "?t=" not in out, out[-500:])
    ok("mentions_migration_cleanup", "未保留旧版备份" in out and "旧版" in out, out[-1000:])

    cfg = tomllib.loads((root / "config.toml").read_text(encoding="utf-8"))
    bots = {b["id"]: b for b in cfg.get("bots", [])}
    ok("prefix_preserved", cfg.get("command_prefix") == ["/"], cfg.get("command_prefix"))
    ok("global_filter_preserved", cfg.get("global_filter", {}).get("blacklist") == ["998877"], cfg.get("global_filter"))
    ok("qq_module_follow_enabled", bots.get("satori_qq", {}).get("enabled") is True and bots["satori_qq"].get("url") == "" and bots["satori_qq"].get("token") == "" and bots["satori_qq"].get("module") == "satori_qq", bots.get("satori_qq"))
    ok("wx_absent_disabled_follow", bots.get("satori_wx", {}).get("enabled") is False and bots["satori_wx"].get("url") == "" and bots["satori_wx"].get("module") == "satori_wx", bots.get("satori_wx"))
    gles = cfg.get("plugins", {}).get("gles", {})
    ok("removed_plugin_fields_kept_valid_config", gles.get("enabled") is True and gles.get("summary_scale") == 3.0, gles)
    ok("old_unknown_section_not_junk_plugin", "fake_title" not in cfg.get("plugins", {}) and "kanban_remind" not in cfg.get("plugins", {}), list(cfg.get("plugins", {}).keys()))
    ok("plugin_data_migrated", (root / "data/plugins/gles/state.txt").read_text(encoding="utf-8") == "paper-old\n" and (root / "data/plugins/autoreply/rules.json").is_file())
    ok("history_imported", (root / "data/acumen.db").is_file() and sqlite3.connect(str(root / "data/acumen.db")).execute("SELECT COUNT(*) FROM messages WHERE event_id LIKE 'hist:%'").fetchone()[0] == 2)
    ok("old_residue_cleaned", not (root / "data/legacy").exists() and not (root / "migration").exists() and not (root / "backups").exists() and not (root / "state/migration.json").exists() and not (root / "acumen").exists())
    ok("old_service_panel_removed", not (sbx / "service/acumen-panel").exists())
    ok("old_cli_replaced_with_shim", (sbx / "bin-link/acumen").is_file() and "acumen-managed-shim" in (sbx / "bin-link/acumen").read_text())
    ok("old_marker_not_restored", not list(sbx.glob(".acumen-v1-*")))
    ok("shortcuts_include_help", (sbx / "shortcuts/acumen-帮助").is_file() and os.access(sbx / "shortcuts/acumen-帮助", os.X_OK))
    ok("bashrc_autostart_block", "# >>> acumen-autostart >>>" in (sbx / "bashrc").read_text(), (sbx / "bashrc").read_text()[-300:])
    help_out = subprocess.run([str(sbx / "shortcuts/acumen-帮助")], env=env, capture_output=True, text=True, timeout=15)
    ok("help_shortcut_lists_commands", help_out.returncode == 0 and "acumen start" in help_out.stdout and "acumen stop" in help_out.stdout and "自动跟随" in help_out.stdout, help_out.stdout[-400:])

    # 自动联动：历史库、模块端口与令牌被自动读取并连上 mock Satori
    conn = wait_until(lambda: [c for c in (api_state(root).get("satori", {}).get("connections") or []) if c.get("events_live") and c.get("platform") == "red"] or None, 30)
    ok("host_auto_connected_via_module", bool(conn), api_state(root).get("satori"))
    if conn:
        ok("module_login_identity", conn[0].get("self_id") == "12345" and conn[0].get("endpoint") == f"http://127.0.0.1:{mport}", conn[0])
    settings_raw = (root / "state/console-url.txt").read_text().strip()
    u = urllib.parse.urlsplit(settings_raw); tok = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    req = urllib.request.Request(f"http://{u.netloc}/api/settings?t={tok}")
    data = json.loads(urllib.request.urlopen(req, timeout=3).read().decode())
    qq = next(b for b in data["settings"]["bots"] if b["id"] == "satori_qq")
    ok("settings_reports_module_follow", qq.get("follows_module") is True and qq.get("module_status", {}).get("installed") is True and qq.get("module_status", {}).get("token_set") is True and qq.get("module_status", {}).get("port") == mport, qq)
    ok("module_token_not_exposed_in_settings", mod_token not in json.dumps(data), "token leaked?")
    errs = api_state(root).get("worker_errors") or []
    ok("no_worker_errors", errs == [], errs)

    # 失败场景：旧版完整恢复（不丢数据、旧 CLI/服务/面板还原）
    sbx2 = Path(tempfile.mkdtemp(prefix="case-v1-fail-", dir=str(WORK)))
    root2 = sbx2 / "acumen"; make_old(root2, db_rows=1)
    old_cli2 = sbx2 / "bin-link/acumen"; old_cli2.parent.mkdir(parents=True)
    old_cli2.write_text("#!/bin/sh\n# old cli\nexit 0\n", encoding="utf-8"); old_cli2.chmod(0o755)
    osvc2 = sbx2 / "service/acumen"; osvc2.mkdir(parents=True)
    (osvc2 / "run").write_text(f"#!/bin/sh\nexec {root2}/acumen serve\n", encoding="utf-8")
    opanel2 = sbx2 / "service/acumen-panel"; opanel2.mkdir(parents=True)
    (opanel2 / "run").write_text("#!/bin/sh\nexec old panel\n", encoding="utf-8")
    bad = WORK / "offline-bad"; build_offline(bad, bad=True)
    env2 = dict(env)
    env2.update({
        "ACUMEN_SANDBOX_BASE": str(sbx2),
        "ACUMEN_SVDIR": str(sbx2 / "service"),
        "ACUMEN_SHORTCUTS_DIR": str(sbx2 / "shortcuts"),
        "ACUMEN_SERVICE_D_DIR": str(sbx2 / "service.d"),
        "ACUMEN_BOOT_DIR": str(sbx2 / "boot"),
        "ACUMEN_BIN_LINK_DIR": str(sbx2 / "bin-link"),
        "ACUMEN_TERMUX_PROPERTIES": str(sbx2 / "termux.properties"),
        "ACUMEN_BASHRC": str(sbx2 / "bashrc"),
        "ACUMEN_LOCK_FILE": str(sbx2 / "install.lock"),
        "ACUMEN_V1_HOME": str(root2),
    })
    p2 = subprocess.run(["bash", str(ROOT / "install.sh"), "--offline-dir", str(bad), "--root", str(root2),
                         "--migrate-v1", "--service", "acumen", "--console-port", str(free_port()), "--skip-deps"],
                        env=env2, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=180)
    out2 = p2.stdout + p2.stderr
    ok("bad_install_fails", p2.returncode != 0, out2[-600:])
    ok("bad_install_restores_old_root", (root2 / "config.toml").is_file() and "module = \"satori_qq\"" in (root2 / "config.toml").read_text() and (root2 / "acumen").is_file() and (root2 / "data/bot.db").is_file())
    restored_cli = old_cli2.is_file() and "old cli" in old_cli2.read_text()
    ok("bad_install_restores_old_cli_and_services", restored_cli and (sbx2 / "service/acumen-panel").is_dir(), (sbx2 / "bin-link/acumen").read_text() if (sbx2 / "bin-link/acumen").exists() else "missing")
    ok("bad_install_keep_markers_clean", not (root2 / "bin/acumen").exists(), list((root2).iterdir()))

    for case_root, case_env in ((root, env), (root2, env2)):
        ctl = case_root / "bin/acumen-ctl"
        if ctl.is_file():
            try:
                subprocess.run([str(ctl), "stop"], env=case_env, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=25)
            except Exception:
                pass
    print(f"SUMMARY {sum(1 for r in RESULTS if r['ok'])}/{len(RESULTS)} passed")
    return 0 if all(r["ok"] for r in RESULTS) else 1


if __name__ == "__main__":
    try:
        rc = main()
    finally:
        for p in PROCS:
            try: p.terminate(); p.wait(timeout=5)
            except Exception:
                try: p.kill()
                except Exception: pass
        # stop sandbox services simply
        for sbx in WORK.glob("case-v1-*"):
            pass
    sys.exit(rc)
