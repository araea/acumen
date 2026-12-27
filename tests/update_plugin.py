#!/usr/bin/env python3
"""11.0 验收：聊天指令一键更新插件（宿主 system_update 服务）、批量安装/卸载 API 与 WebUI v11 真实 Chromium 巡检。"""
import json, os, shutil, signal, socket, subprocess, sys, time, urllib.error, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "acumen-update-plugin"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:400]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:800])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http(url, body=None, timeout=20):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, headers={"content-type": "application/json"} if data is not None else {})
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read().decode()
            try: return r.status, json.loads(raw)
            except Exception: return r.status, raw
    except urllib.error.HTTPError as e:
        raw = e.read().decode()
        try: return e.code, json.loads(raw)
        except Exception: return e.code, raw


def wait_until(fn, timeout=20.0, interval=0.15):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception as e:
            last = e
        time.sleep(interval)
    return None


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    needed = [("update", "update", "acumen-update"), ("autoreply", "autoreply", "acumen-autoreply"),
              ("echo", "echo", "acumen-echo"), ("repeater", "repeater", "acumen-repeater"),
              ("help", "help", "acumen-help"), ("gif", "gif", "acumen-gif")]
    for b in ["acumen", "acumen-mock-satori"] + [x[2] for x in needed]:
        if not (BIN / b).exists():
            raise SystemExit(f"missing binary {BIN / b}; build workspace first")
    procs = []
    logs = []
    try:
        mock_port, cport = free_port(), free_port()
        lf = open(WORK / "mock.log", "wb"); logs.append(lf)
        procs.append(subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "3373167460", "--platform", "red", "--adapter", "satori-qq"], cwd=ROOT, stdout=lf, stderr=subprocess.STDOUT, start_new_session=True))
        ok("fixture.mock_ready", bool(wait_until(lambda: http(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 15)))

        root = WORK / "root"; root.mkdir()
        run([str(BIN / "acumen"), "init", "--root", str(root)])
        pkg_paths = []
        for feat, folder, binary in needed:
            manifest = json.loads((ROOT / f"crates/plugins/{folder}/manifest.json").read_text(encoding="utf-8"))
            manifest["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
            mf = WORK / f"{feat}.json"; mf.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
            apkg = WORK / f"{feat}.apkg"
            r = subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(mf), "--binary", str(BIN / binary), "--out", str(apkg)], cwd=ROOT, capture_output=True, text=True)
            if r.returncode != 0:
                raise RuntimeError(f"pack {feat}: {r.stderr[-300:]}")
            pkg_paths.append(apkg)
        # 本地 TUF 仓：全部 6 个包；fixture 只安装除 gif 外的 5 个
        repo = WORK / "repo"
        run([str(BIN / "acumen"), "repo", "init", "--dir", str(repo)])
        r = subprocess.run([str(BIN / "acumen"), "repo", "publish", "--dir", str(repo), *[str(p) for p in pkg_paths]], cwd=ROOT, capture_output=True, text=True)
        if r.returncode != 0:
            raise RuntimeError(f"repo publish: {r.stderr[-400:]}")
        for feat, _, _ in needed:
            if feat == "gif":
                continue
            r = subprocess.run([str(BIN / "acumen"), "install", str(WORK / f"{feat}.apkg"), "--root", str(root)], cwd=ROOT, capture_output=True, text=True)
            if r.returncode != 0:
                raise RuntimeError(f"install {feat}: {r.stderr[-300:]}")
        cfg = f'''instance_name = "知微"
command_prefix = ["!"]

[[bots]]
id = "satori_qq"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"
module = "satori_qq"

[console]
enabled = true
bind = "127.0.0.1"
port = {cport}
dev_assets = "{ROOT / 'res/console'}"

[update]
repositories = ["file://{repo}"]
auto = false
channel = "stable"

[plugins.update]
enabled = true
managers = "staff"
admins = ["boss"]
accept_major = false
update_console = true
update_core = true
reply_mode = "summary"
'''
        (root / "config.toml").write_text(cfg, encoding="utf-8")
        hf = open(WORK / "host.log", "wb"); logs.append(hf)
        env = {**os.environ, "ACUMEN_ALLOW_PRIVATE_HTTP": "1"}
        procs.append(subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=hf, stderr=subprocess.STDOUT, start_new_session=True))
        url_file = root / "state/console-url.txt"
        ok("fixture.console_ready", bool(wait_until(lambda: url_file.exists() and url_file.read_text().strip(), 20)))
        base = url_file.read_text().strip()
        token = urllib.parse.parse_qs(urllib.parse.urlsplit(base).query)["t"][0]
        api_base = f"http://127.0.0.1:{cport}"

        def cget(path):
            st, d = http(api_base + path + ("&" if "?" in path else "?") + "t=" + urllib.parse.quote(token))
            return st, d

        def cpost(path, body):
            st, d = http(api_base + path + ("&" if "?" in path else "?") + "t=" + urllib.parse.quote(token), body)
            return st, d

        def state_plugins():
            _, d = cget("/api/state")
            return [p["id"] for p in (d.get("plugins") or [])]

        mock = f"http://127.0.0.1:{mock_port}"

        def send(text, user="tester", mid=None, group=None, manual=False):
            body = {"user_id": user, "text": text, "message_id": mid or f"m-{time.time_ns()}"}
            if group: body["group_id"] = group
            if manual: body["manual_self"] = True
            st, _ = http(mock + "/mock/event", body)
            assert st == 200

        def outbox(channel):
            _, d = http(mock + "/mock/outbox?channel_id=" + urllib.parse.quote(channel))
            return [m.get("content", "") for m in d.get("outbox", [])]

        def wait_reply(channel, after, needle, timeout=18):
            def probe():
                hits = [t for t in outbox(channel)[after:] if needle in t]
                return hits[-1] if hits else None
            return wait_until(probe, timeout)

        def wait_idle(channel, timeout=8):
            # 等首个 ack 之后的结果消息
            start = len(outbox(channel))
            return start

        # 1) 状态、检查、帮助
        n = len(outbox("private:tester")); send("!更新 状态", mid="up-status")
        reply = wait_reply("private:tester", n, "知微 v", 8)
        ok("update.status_private", bool(reply) and "插件" in reply and "宿主核心" in reply and "最近检查" in reply, reply)
        n = len(outbox("private:tester")); send("!更新 检查", mid="up-check")
        reply = wait_reply("private:tester", n, "已是最新", 15)
        ok("update.check_reports_up_to_date", bool(reply) and "插件" in reply, reply or outbox("private:tester")[n:])
        n = len(outbox("private:tester")); send("!更新 帮助", mid="up-help")
        reply = wait_reply("private:tester", n, "用法：!更新", 8)
        ok("update.help_command", bool(reply) and "更新 回滚" in reply, reply)

        # 2) 权限：群成员拒绝、管理员名单允许、号主亲手消息允许
        n = len(outbox("g-denied")); send("!更新 状态", user="member1", group="g-denied", mid="up-denied")
        reply = wait_reply("g-denied", n, "仅限群主", 8)
        ok("update.group_member_denied", bool(reply), reply or outbox("g-denied")[n:])
        n = len(outbox("g-admin")); send("!更新 状态", user="boss", group="g-admin", mid="up-admin")
        reply = wait_reply("g-admin", n, "知微 v", 8)
        ok("update.admin_list_allowed_in_group", bool(reply), reply or outbox("g-admin")[n:])
        n = len(outbox("g-owner")); send("!更新 状态", user="owner", group="g-owner", mid="up-owner", manual=True)
        reply = wait_reply("g-owner", n, "知微 v", 8)
        ok("update.manual_self_allowed", bool(reply), reply or outbox("g-owner")[n:])

        # 3) 聊天指令安装未安装插件 gif（目录中存在）
        ok("update.gif_initially_absent", "gif" not in state_plugins(), state_plugins())
        n = len(outbox("private:tester")); send("!更新 插件 gif", mid="up-gif")
        reply = wait_reply("private:tester", n, "更新完成", 25)
        ok("update.plugin_command_installs_gif", bool(reply) and "GIF 工具箱" in reply and "gif" in state_plugins(), reply or outbox("private:tester")[n:])
        n = len(outbox("private:tester")); send("!更新 插件 不存在的插件", mid="up-missing")
        reply = wait_reply("private:tester", n, "目录里没有", 25)
        ok("update.unknown_plugin_reports_not_in_catalog", bool(reply), reply or outbox("private:tester")[n:])
        n = len(outbox("private:tester")); send("!更新 回滚", mid="up-rollback")
        reply = wait_reply("private:tester", n, "核心回滚失败", 8)
        ok("update.rollback_without_previous_is_clear", bool(reply) and "找不到" in reply and "update_failed" not in reply, reply)

        # 4) 批量管理 API：安装/卸载/部分失败/错误参数
        st, d = cpost("/api/plugins/batch", {"action": "uninstall", "ids": ["gif", "echo"]})
        ok("batch.api_uninstall_two", st == 200 and d.get("removed") == 2 and d.get("failed") == 0 and "gif" not in state_plugins() and "echo" not in state_plugins(), d)
        st, d = cpost("/api/plugins/batch", {"action": "uninstall", "ids": ["gif", "no_such_plugin"]})
        ok("batch.api_uninstall_partial_failure", st == 200 and d.get("removed") == 0 and d.get("failed") == 2 or (d.get("removed") == 1 and d.get("failed") == 1), d)
        st, d = cpost("/api/plugins/batch", {"action": "install", "ids": ["gif", "echo"], "accept_major": True})
        ok("batch.api_install_two", st == 200 and len(d.get("applied") or []) == 2 and "gif" in state_plugins() and "echo" in state_plugins(), d)
        st, d = cpost("/api/plugins/batch", {"action": "bogus", "ids": ["gif"]})
        ok("batch.api_rejects_unknown_action", st == 400, (st, d))
        st, d = cpost("/api/plugins/batch", {"action": "uninstall", "ids": []})
        ok("batch.api_rejects_empty_ids", st == 400, (st, d))

        # 5) WebUI v11 真实 Chromium 巡检（帮助/指令/管理信息/批量管理）
        ui_out = WORK / "ui-v11.json"
        ui = subprocess.run(["node", str(ROOT / "scripts/ui_v11_e2e.mjs"), base, str(ui_out)], cwd=ROOT, capture_output=True, text=True, timeout=240)
        for line in (ui.stdout or "").strip().splitlines()[-2:]:
            print("UI:", line[:280], flush=True)
        ui_json = json.loads(ui_out.read_text()) if ui_out.exists() else {}
        ok("ui.v11_e2e_all_checks", ui.returncode == 0 and ui_json.get("ok") is True, {"rc": ui.returncode, "summary": (ui.stdout or "")[-300:], "failures": ui_json.get("failures"), "err": (ui.stderr or "")[-300:]})
        if ui_json:
            docs_out = ROOT / "docs/ui-v11-results.json"
            docs_out.write_text(json.dumps({**ui_json, "source": "tests/update_plugin.py"}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

        (ROOT / "docs/update-plugin-results.json").write_text(json.dumps({"ok": all(r["ok"] for r in RESULTS), "results": RESULTS, "ui": ui_json.get("metrics")}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print("SUMMARY", sum(1 for r in RESULTS if r["ok"]), "/", len(RESULTS), flush=True)
    finally:
        for p in procs:
            try: os.killpg(p.pid, signal.SIGTERM)
            except Exception:
                try: p.terminate()
                except Exception: pass
        for f in logs:
            try: f.close()
            except Exception: pass


def run(args):
    r = subprocess.run(args, cwd=ROOT, capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"cmd failed: {' '.join(map(str, args))}\n{r.stdout[-500:]}\n{r.stderr[-800:]}")
    return r


if __name__ == "__main__":
    main()
