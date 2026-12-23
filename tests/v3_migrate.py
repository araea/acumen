#!/usr/bin/env python3
"""2.x -> 3.0 预览、备份、幂等迁移、校验、回退与源保护验收。"""
import json, os, shutil, sqlite3, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-migrate"
RESULTS = []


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
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def staged_manifest(src, dest):
    m = json.loads(Path(src).read_text(encoding="utf-8"))
    m["platform"] = host_platform()
    if m["platform"]["os"] == "windows" and not m.get("entry", "").endswith(".exe"):
        m["entry"] = m.get("entry", "") + ".exe"
    Path(dest).write_text(json.dumps(m, ensure_ascii=False, indent=2), encoding="utf-8")
    return Path(dest)

def ac2(*args, expect=0):
    p = subprocess.run([str(BIN / "acumen2"), *map(str, args)], cwd=ROOT, capture_output=True, text=True)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed {p.returncode}: {args}\n{p.stdout[-600:]}\n{p.stderr[-900:]}")
    return p


def make_source(root):
    root.mkdir(parents=True)
    pkg = WORK / "echo.apkg"
    ROOT.mkdir(exist_ok=True)
    mp = staged_manifest(ROOT / "crates/plugins/echo/manifest.json", WORK / "echo-manifest.json")
    exe = "acumen-echo" + (".exe" if host_platform()["os"] == "windows" else "")
    ac2("pack", "--manifest", mp, "--binary", BIN / exe, "--out", pkg)
    ac2("install", pkg, "--root", root)
    # 2.x-style data
    (root / "data/plugins/echo").mkdir(parents=True, exist_ok=True)
    (root / "data/plugins/echo/state.txt").write_text("plugin-state-keep\n")
    (root / "data/plugins/oai").mkdir(parents=True, exist_ok=True)
    (root / "data/plugins/oai/config.json").write_text(json.dumps({"api_key": "sk-secret-in-data", "agents": []}))
    legacy = root / "data/legacy"; legacy.mkdir(parents=True, exist_ok=True)
    con = sqlite3.connect(str(legacy / "bot.db"))
    con.execute("CREATE TABLE message_records (id INTEGER PRIMARY KEY, platform TEXT, self_id TEXT, text TEXT, time INTEGER)")
    for i in range(5):
        con.execute("INSERT INTO message_records(platform,self_id,text,time) VALUES(?,?,?,?)", ("red", "bot1", f"legacy-{i}", 1000 + i))
    con.commit(); con.close()
    con = sqlite3.connect(str(root / "data/acumen2.db"))
    con.execute("CREATE TABLE messages (id INTEGER PRIMARY KEY AUTOINCREMENT, event_id TEXT UNIQUE, platform TEXT NOT NULL, adapter TEXT, login_id TEXT, self_id TEXT, channel_id TEXT NOT NULL, group_id TEXT, user_id TEXT, message_id TEXT, text TEXT, payload TEXT, timestamp INTEGER, received_at INTEGER)")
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
    con.commit(); con.close()
    (root / "resources").mkdir(exist_ok=True)
    (root / "resources/console").write_text("asset\n")
    (root / "trust").mkdir(exist_ok=True)
    (root / "trust/root.json").write_text("{\"trust\":1}\n")
    (root / "state/tuf").mkdir(parents=True, exist_ok=True)
    (root / "state/tuf/timestamp.json").write_text("{\"version\":1}\n")
    (root / "state/catalog.json").write_text("{\"packages\":[]}\n")
    (root / "config.toml").write_text('command_prefix = ["!"]\n\n[plugins.echo]\nenabled = true\ncustom_unknown = 7\n\n[plugins.keep_unknown]\nfoo = "bar"\n')


def dir_stats(path):
    files, size = 0, 0
    if path.exists():
        for p in path.rglob("*"):
            if p.is_file():
                files += 1; size += p.stat().st_size
    return files, size


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen2", "acumen-echo"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}")
    src = WORK / "acumen2"; dst = WORK / "acumen3"
    make_source(src)
    src_before = (dir_stats(src / "data"), (src / "config.toml").read_text())
    plan = json.loads(ac2("migrate", "--from", src, "--plan", "--root", dst).stdout)
    ok("migrate2.plan_kind", plan.get("kind") == "v2" and plan.get("packages_count") == 1 and plan.get("legacy_records") == 5, {k: plan.get(k) for k in ["kind", "packages_count", "legacy_records"]})
    ok("migrate2.plan_counts", plan.get("acumen_db_counts", {}).get("messages") == 1 and plan.get("acumen_db_counts", {}).get("kv") == 1, plan.get("acumen_db_counts"))
    ok("migrate2.plan_no_conflicts", plan.get("conflicts") == [], plan.get("conflicts"))
    ok("migrate2.plan_does_not_touch_source_or_target_data", not (dst / "config.toml").exists())
    pid = plan["plan_id"]
    applied = json.loads(ac2("migrate", "--apply", pid, "--root", dst).stdout)
    ok("migrate2.apply_ok", applied.get("ok") and not applied.get("already_applied") and applied.get("verify", {}).get("ok"), applied.get("verify", {}).get("errors"))
    ok("migrate2.config_exact_copy", (dst / "config.toml").read_text() == (src / "config.toml").read_text() and (dst / "config.toml").stat().st_mode & 0o777 == 0o600)
    ok("migrate2.data_copied", (dst / "data/plugins/echo/state.txt").read_text() == "plugin-state-keep\n" and (dst / "data/plugins/oai/config.json").exists())
    ok("migrate2.legacy_present", (dst / "data/legacy/bot.db").exists() and abs((dst / "data/legacy/bot.db").stat().st_size - (src / "data/legacy/bot.db").stat().st_size) == 0)
    echo_ver = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())["version"]
    ok("migrate2.packages_and_trust", (dst / f"packages/echo/{echo_ver}").is_dir() and (dst / "state/packages.json").exists() and (dst / "trust/root.json").exists() and (dst / "state/tuf/timestamp.json").exists())
    again = json.loads(ac2("migrate", "--apply", pid, "--root", dst).stdout)
    ok("migrate2.idempotent", again.get("already_applied") is True and again.get("ok") is True, again.get("already_applied"))
    ver = json.loads(ac2("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_ok", ver.get("ok") is True and ver.get("integrity") == "ok" and ver.get("legacy_records") == 5 and ver.get("source_intact") is True and ver.get("config_changed") is False, ver.get("errors"))
    (dst / "config.toml").write_text((dst / "config.toml").read_text() + "\n# post-migration setting\n")
    ver2 = json.loads(ac2("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_allows_post_migration_config", ver2.get("ok") is True and ver2.get("config_changed") is True, ver2.get("errors"))
    (dst / "data/plugins/echo/state-2.txt").write_text("more-plugin-state\n")
    ver3 = json.loads(ac2("migrate", "--verify", "--root", dst).stdout)
    ok("migrate2.verify_allows_post_migration_data_growth", ver3.get("ok") is True and any(g.get("name") == "plugins" for g in ver3.get("data_growth", [])), ver3.get("errors"))
    # 源始终未变
    ok("migrate2.source_untouched_by_apply", (dir_stats(src / "data"), (src / "config.toml").read_text()) == src_before)
    # 回退（未写入）
    rb = json.loads(ac2("migrate", "--rollback", "--root", dst).stdout)
    ok("migrate2.rollback_ok", rb.get("ok") and rb.get("rolled_back") and not (dst / "config.toml").exists() and not (dst / "data/acumen2.db").exists() and not (dst / "data/plugins/echo").exists() and not (dst / "packages/echo").exists(), rb)
    ok("migrate2.rollback_source_intact", (dir_stats(src / "data"), (src / "config.toml").read_text()) == src_before)
    # 重新迁移并写入新数据，回退保护
    ac2("migrate", "--apply", pid, "--root", dst)
    con = sqlite3.connect(str(dst / "data/acumen2.db"))
    con.execute("INSERT INTO messages(event_id,platform,channel_id,text,timestamp,received_at) VALUES('new-1','red','g1','after-migrate',2,2000)")
    con.commit(); con.close()
    refused = ac2("migrate", "--rollback", "--root", dst, expect=None)
    ok("migrate2.rollback_refuses_written_data", refused.returncode != 0 and "新数据" in refused.stderr, refused.stderr[-120:])
    forced = json.loads(ac2("migrate", "--rollback", "--force", "--root", dst).stdout)
    ok("migrate2.rollback_force_stashes", forced.get("ok") and Path(forced["stashed_to"]).exists() and any(Path(forced["stashed_to"]).rglob("acumen2.db")))
    # 源在预览后变化时拒绝
    ac2("migrate", "--apply", pid, "--root", dst)
    (src / "config.toml").write_text((src / "config.toml").read_text() + "\n# changed\n")
    ac2("migrate", "--rollback", "--force", "--root", dst)
    bad = ac2("migrate", "--apply", pid, "--root", dst, expect=None)
    ok("migrate2.stale_plan_refused", bad.returncode != 0 and "发生变化" in bad.stderr, bad.stderr[-120:])
    (ROOT / "docs/v3/migrate-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
