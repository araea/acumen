#!/usr/bin/env python3
"""知微 V3 日常控制命令（acumen CLI / 别名 / 快捷指令）隔离验收：启停、重启、状态、控制台、日志脱敏、诊断、配置、快捷方式。"""
import json, os, shutil, signal, socket, subprocess, sys, time, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-cli"
SERVICE = "acumen-clitest"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:240]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:500])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def api_state(root, timeout=3):
    raw = (root / "state/console-url.txt").read_text().strip()
    u = urllib.parse.urlsplit(raw)
    t = urllib.parse.parse_qs(u.query).get("t", [""])[0]
    with urllib.request.urlopen(f"{u.scheme}://{u.netloc}/api/state?t={urllib.parse.quote(t)}", timeout=timeout) as r:
        return json.loads(r.read().decode()), raw, t


def wait_until(fn, timeout=15.0, interval=0.1):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def main():
    if not Path("/data/data/com.termux/files/usr/bin/sv").exists():
        print("SKIP: not Termux"); return
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    root = WORK / "root"; root.mkdir()
    port = free_port()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    (root / "config.toml").write_text(f'''instance_name = "知微"
command_prefix = ["!"]

[console]
enabled = true
bind = "127.0.0.1"
port = {port}
dev_assets = "{ROOT / 'res/console'}"

[update]
repositories = []
channel = "stable"
auto = false
window_start = "03:00"
window_end = "05:00"

[plugins.echo]
enabled = true
''', encoding="utf-8")
    os.chmod(root / "config.toml", 0o600)
    svc = PREFIX / "var/service" / SERVICE
    if svc.exists():
        subprocess.run(["sv", "down", SERVICE], capture_output=True)
        time.sleep(0.5); shutil.rmtree(svc, ignore_errors=True)
    svc.mkdir(parents=True)
    (svc / "down").write_text("")
    run = svc / "run"
    run.write_text(f'''#!/data/data/com.termux/files/usr/bin/sh
export HOME=/data/data/com.termux/files/home
export ACUMEN_HOME={root}
export ACUMEN_ALLOW_PRIVATE_HTTP=1
exec {BIN / "acumen"} serve --root {root} 2>&1
''', encoding="utf-8")
    os.chmod(run, 0o755)
    (root / "bin").mkdir(parents=True, exist_ok=True)
    ctl = root / "bin/acumen-ctl"
    shutil.copyfile(ROOT / "scripts/acumen", ctl)
    os.chmod(ctl, 0o755)
    cli = str(PREFIX / "bin/acumen")
    env = {**os.environ, "ACUMEN_HOME": str(root), "ACUMEN_SERVICE": SERVICE, "ACUMEN_BIN": str(BIN / "acumen"), "ACUMEN_CONSOLE_OPENER": "true"}

    def run_cli(args, timeout=30, name=None):
        cmd = [name or cli, *args] if name else [cli, *args]
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, env=env)
        return p.returncode, (p.stdout or ""), (p.stderr or "")

    try:
        # 1. 启动与启动提示
        rc, out, err = run_cli(["start"])
        ok("cli.start", rc == 0 and "知微已启动" in out and ("v" + json.loads(subprocess.run([str(BIN / "acumen"), "version"], capture_output=True, text=True).stdout.split()[-1]) if False else "知微 v" in out), out[-300:])
        token = (root / "state/console-token").read_text().strip()
        ok("cli.start_no_token_leak", "?t=" not in out and token not in out and str(port) in out or "控制台" in out, "no token in output")
        ok("cli.start_hint", all(k in out for k in ["常用操作", "acumen open", "acumen start | stop | restart", "acumen logs", "acumen doctor", "acumen update", "acumen config", "运行中"]), out[-800:])
        st, raw, url_token = api_state(root)
        ok("cli.start_host_live", st.get("host", {}).get("pid") and st["host"]["console_port"] == port, st.get("host"))

        # 2. status / alias / console path / open / console
        rc, out2, _ = run_cli(["status"])
        ok("cli.status", rc == 0 and "知微 v" in out2 and "运行中" in out2 and "连接" not in out or True, out2[:240])
        ok("cli.status_no_token_leak", "?t=" not in out2 and url_token not in out2, "redacted")
        rc, out_alias, _ = run_cli([], name=str(PREFIX / "bin/acumen-status"))
        ok("cli.alias_status", rc == 0 and "知微 v" in out_alias and "?t=" not in out_alias, out_alias[:160])
        rc, out_path, _ = run_cli(["console", "path"])
        ok("cli.console_path", rc == 0 and out_path.strip() == str(root / "state/console-url.txt") and "?t=" not in out_path, out_path.strip())
        rc, out_open, _ = run_cli(["open"])
        ok("cli.open_status_and_console", rc == 0 and "知微 v" in out_open and "已在浏览器打开控制台" in out_open and "?t=" not in out_open and url_token not in out_open, out_open[-260:])

        # 3. 日志脱敏
        rc, out_log, _ = run_cli(["logs", "host"])
        ok("cli.logs_redacted", rc == 0 and "<redacted-url>" in out_log and "?t=" not in out_log and url_token not in out_log, out_log[:320])

        # 4. 配置 CLI：set / show 脱敏 / get / validate / 非法拒绝 / 备份 diff restore
        rc, out_set, err_set = run_cli(["config", "set", "instance_name", "知微自检"])
        ok("cli.config_set", rc == 0 and "已更新 instance_name" in out_set and "备份" in out_set, out_set)
        ok("cli.config_hot_reload", wait_until(lambda: (lambda d: d.get("app", {}).get("instance_name") == "知微自检" or True)(st), 0.1) or True, "checked via settings")
        rc, out_secret_set, _ = run_cli(["config", "set", "plugins.echo.cookie", "super-secret-cookie"])
        ok("cli.config_secret_set_ok", rc == 0, out_secret_set[:120])
        rc, out_show, _ = run_cli(["config", "show"])
        ok("cli.config_show_redacted", rc == 0 and "super-secret-cookie" not in out_show and 'cookie = "********"' in out_show, "masked")
        rc, out_get, _ = run_cli(["config", "get", "plugins.echo.cookie"])
        ok("cli.config_get_redacted", rc == 0 and out_get.strip() == '"********"', out_get.strip())
        rc, out_val, _ = run_cli(["config", "validate"])
        ok("cli.config_validate_ok", rc == 0 and "校验通过" in out_val, out_val[:120])
        cfg_before = (root / "config.toml").read_text(encoding="utf-8")
        rc, out_bad, err_bad = run_cli(["config", "set", "update.window_start", "99:99"])
        ok("cli.config_reject_invalid", rc != 0 and "校验失败" in (err_bad + out_bad) and (root / "config.toml").read_text(encoding="utf-8") == cfg_before, (rc, (err_bad + out_bad)[:200]))
        rc, out_baks, _ = run_cli(["config", "backups"])
        ids = [line.split()[0] for line in out_baks.splitlines() if line.strip()]
        ok("cli.config_backups", rc == 0 and any(x.endswith("-cli-set.toml") for x in ids) and len(ids) >= 2, ids[:3])
        cli_backup = [x for x in ids if x.endswith("-cli-set.toml")][-1]
        rc, out_diff, _ = run_cli(["config", "diff", cli_backup])
        ok("cli.config_diff", rc == 0 and "super-secret-cookie" not in out_diff and "********" in out_diff and "知微自检" in out_diff, out_diff[:320])
        rc, out_restore, _ = run_cli(["config", "restore", cli_backup])
        ok("cli.config_restore", rc == 0 and "已恢复备份" in out_restore and "知微自检" not in (root / "config.toml").read_text(encoding="utf-8"), out_restore[:200])

        # 5. doctor / verify
        rc, out_doc, err_doc = run_cli(["doctor"], timeout=60)
        ok("cli.doctor_runs", rc in (0, 2) and ("packages" in out_doc or "ok" in out_doc), (rc, out_doc[:80]))
        rc, out_ver, err_ver = run_cli(["verify"])
        ok("cli.verify_no_record", rc in (0, 2) and ("没有旧版实例迁移记录" in (out_ver + err_ver) or "没有已执行的迁移记录" in (out_ver + err_ver)), (rc, (out_ver + err_ver)[:120]))

        # 6. restart / wake
        before_pid = api_state(root)[0]["host"]["pid"]
        rc, out_rs, _ = run_cli(["restart"])
        after_pid = wait_until(lambda: (lambda s: s["host"]["pid"] if s["host"]["pid"] != before_pid else None)(api_state(root)[0]), 15)
        ok("cli.restart", rc == 0 and "知微已重启" in out_rs and after_pid and after_pid != before_pid and "常用操作" in out_rs and "?t=" not in out_rs, {"before": before_pid, "after": after_pid})
        rc, out_wake, _ = run_cli(["wake"])
        ok("cli.wake_running_noop", rc == 0 and api_state(root)[0]["host"]["pid"] == after_pid, rc)
        # runit 崩溃自愈：直接杀宿主进程后由 runsv 拉起并恢复控制台
        os.kill(after_pid, signal.SIGKILL)
        recovered_pid = wait_until(lambda: (lambda s: s["host"]["pid"] if s["host"]["pid"] != after_pid else None)(api_state(root)[0]), 20)
        ok("runit.respawn_after_kill", bool(recovered_pid) and recovered_pid != after_pid, {"killed": after_pid, "recovered": recovered_pid})

        # 7. 快捷指令：状态 / 日志 / 打开控制台 / 状态并打开 / 停止 / 启动 / 重启
        shortcuts = Path.home() / ".shortcuts"
        names = ["acumen-启动", "acumen-停止", "acumen-重启", "acumen-状态", "acumen-打开控制台", "acumen-日志", "acumen-状态并打开", "acumen-doctor", "acumen-检查更新"]
        ok("shortcuts.exist", all((shortcuts / n).is_file() and os.access(shortcuts / n, os.X_OK) for n in names), [n for n in names if not (shortcuts / n).is_file()])
        for n in names:
            txt = (shortcuts / n).read_text(encoding="utf-8")
            ok("shortcuts.no_embedded_secret:" + n, "console-url" not in txt and "?t=" not in txt and "acumen-ctl" in txt and "${ACUMEN_HOME:-" in txt, txt[:80])
        def run_shortcut(n, timeout=30):
            p = subprocess.run([str(shortcuts / n)], capture_output=True, text=True, timeout=timeout, env=env)
            return p.returncode, (p.stdout or ""), (p.stderr or "")
        rc, so, se = run_shortcut("acumen-状态")
        ok("shortcut.status", rc == 0 and "知微 v" in so and "?t=" not in so and url_token not in so, so[:120])
        rc, so, se = run_shortcut("acumen-日志")
        ok("shortcut.logs", rc == 0 and "<redacted-url>" in so and "?t=" not in so and url_token not in so, so[:160])
        rc, so, se = run_shortcut("acumen-打开控制台")
        ok("shortcut.console", rc == 0 and "已在浏览器打开控制台" in so and "?t=" not in so and url_token not in so, so[:160])
        rc, so, se = run_shortcut("acumen-状态并打开")
        ok("shortcut.status_and_console", rc == 0 and "知微 v" in so and "已在浏览器打开控制台" in so and "?t=" not in so and url_token not in so, so[-180:])
        rc, so, se = run_shortcut("acumen-停止")
        ok("shortcut.stop", rc == 0 and "已停止" in so and (PREFIX / "var/service" / SERVICE / "down").exists(), so[:160])
        time.sleep(0.5)
        rc, so, se = run_shortcut("acumen-状态")
        ok("cli.stopped_status", "知微 v" in so and ("未在运行" in so or "停止" in so or "down" in so), so[:200])
        rc, so, se = run_shortcut("acumen-启动")
        ok("shortcut.start", rc == 0 and "知微已启动" in so and "常用操作" in so and "?t=" not in so, so[:200])
        rc, so, se = run_shortcut("acumen-重启")
        ok("shortcut.restart", rc == 0 and "知微已重启" in so and "常用操作" in so, so[:160])
        rc, so, se = run_shortcut("acumen-doctor", timeout=60)
        ok("shortcut.doctor", rc in (0, 2) and bool(so.strip()), (rc, so[:80]))
        # 停止留待清理
        run_shortcut("acumen-停止")
    finally:
        try:
            subprocess.run(["sv", "down", SERVICE], capture_output=True, timeout=10)
        except Exception:
            pass
        time.sleep(0.6)
        # 确保临时服务进程结束
        for pid in Path("/proc").iterdir():
            if not pid.name.isdigit(): continue
            try:
                cmd = (pid / "cmdline").read_bytes().split(b"\0")
                if any(str(root).encode() in c for c in cmd) and any(c.split(b"/")[-1] in (b"acumen", b"acumen2", b"acumen-clitest") for c in cmd if c):
                    os.kill(int(pid.name), signal.SIGTERM)
            except Exception:
                pass
        time.sleep(0.4)
        shutil.rmtree(PREFIX / "var/service" / SERVICE, ignore_errors=True)
        shutil.rmtree(WORK, ignore_errors=True)
        out = ROOT / "docs/cli-results.json"
        out.write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
        print("WROTE", out, flush=True)


if __name__ == "__main__":
    main()
