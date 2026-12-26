#!/usr/bin/env python3
"""宿主控制台 API 隔离端到端测试：目录选择器、目标只读校验、配置替换/重置、设置防误重连、iframe 桥接与迁移向导安全栏。"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, time, urllib.request, urllib.error
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "acumen-host-apis-test"
PROCS = []
RESULTS = []
HOST_BIN = BIN / "acumen"
MOCK_BIN = BIN / "acumen-mock-satori"

def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:300] if detail != "" else ""})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:220]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(f"{name}: {detail}")

def run(args, timeout=60):
    p = subprocess.run([str(a) for a in args], cwd=ROOT, capture_output=True, text=True, timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"cmd failed ({p.returncode}): {args}\n{p.stdout[-600:]}\n{p.stderr[-1200:]}")
    return p

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def start(args, log):
    out = open(log, "wb")
    p = subprocess.Popen([str(a) for a in args], cwd=ROOT, stdout=out, stderr=subprocess.STDOUT)
    PROCS.append((p, out))
    return p

def cleanup():
    for p, out in reversed(PROCS):
        if p.poll() is None:
            try: p.terminate(); p.wait(timeout=4)
            except Exception:
                try: p.kill()
                except Exception: pass
        try: out.close()
        except Exception: pass

def http(url, body=None, method=None, token=None, raw=False):
    hdrs = {}
    if token: hdrs["Authorization"] = f"Bearer {token}"
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        hdrs["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=hdrs, method=method or ("POST" if data is not None else "GET"))
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            b = r.read()
            if raw: return r.status, dict(r.headers), b
            t = b.decode()
            try: return r.status, json.loads(t)
            except Exception: return r.status, t
    except urllib.error.HTTPError as e:
        b = e.read()
        if raw: return e.code, dict(e.headers), b
        t = e.read().decode(errors="replace") if not b else b.decode(errors="replace")
        try: return e.code, json.loads(t)
        except Exception: return e.code, t

def wait_until(fn, timeout=20.0):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception: pass
        time.sleep(0.15)
    return None

def main():
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    qport, wport, cport = free_port(), free_port(), free_port()
    root = WORK / "inst"

    try:
        # 合成配置探针包（测试 list/table/enum 合并与重置语义）
        probe_manifest = {
            "manifest_version": 1, "id": "cfg_probe", "version": "1.0.0",
            "display_name": "配置探针", "summary": "测试配置合并", "tagline": "配置探针",
            "section": "test", "rank": 99, "keywords": [], "commands": [], "help_text": "",
            "protocol": {"min": 2, "max": 2},
            "platform": {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24,
                         "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]},
            "permissions": [], "features": ["cfg_probe"],
            "provides": [], "uses": [], "requires": [],
            "config": [
                {"key": "enabled", "label": "启用", "kind": "bool", "default": True},
                {"key": "tags", "label": "标签列表", "kind": "list", "default": []},
                {"key": "routes", "label": "映射表", "kind": "table", "default": {"a": 1, "b": 2}},
                {"key": "mode", "label": "模式", "kind": "enum", "choices": ["auto", "manual"], "default": "auto"},
            ],
            "subscriptions": [], "panels": [], "resources": [], "entry": "bin/acumen-probe", "version_epoch": 1,
        }
        pm_path = WORK / "probe_manifest.json"
        pm_path.write_text(json.dumps(probe_manifest, ensure_ascii=False))
        probe_apkg = WORK / "cfg_probe.apkg"
        run([HOST_BIN, "pack", "--manifest", pm_path, "--binary", BIN / "acumen-probe", "--out", probe_apkg])

        gles_apkg = WORK / "gles.apkg"
        run([HOST_BIN, "pack", "--manifest", "crates/plugins/gles/manifest.json", "--binary", BIN / "acumen-gles",
             "--file", "crates/plugins/gles/res/gles.html:res/gles.html", "--out", gles_apkg])

        run([HOST_BIN, "install", probe_apkg, "--root", root])
        run([HOST_BIN, "install", gles_apkg, "--root", root])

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

[plugins.cfg_probe]
enabled = true
tags = []
routes = {{ a = 1, b = 2 }}
mode = "auto"
"""
        (root / "config.toml").write_text(cfg)

        start([MOCK_BIN, "--listen", f"127.0.0.1:{qport}", "--token", "devtoken", "--self-id", "3373167460", "--platform", "red", "--adapter", "satori-qq"], WORK / "mock_q.log")
        start([MOCK_BIN, "--listen", f"127.0.0.1:{wport}", "--token", "devtoken", "--self-id", "wxid_botself", "--platform", "wechat", "--adapter", "satori-wx"], WORK / "mock_w.log")
        hp = start([HOST_BIN, "serve", "--root", root], WORK / "host.log")

        def booted():
            for mp in (qport, wport):
                code, st = http(f"http://127.0.0.1:{mp}/mock/state")
                if code != 200 or st.get("identified", 0) < 1: return False
            return (root / "state/console-token").exists()
        ok("boot.both_mocks_connected", wait_until(booted, 25), "")

        token = (root / "state/console-token").read_text().strip()
        base = f"http://127.0.0.1:{cport}"
        def cget(p):
            code, d = http(base + p, token=token)
            if code != 200: raise AssertionError(f"GET {p} -> {code} {d}")
            return d
        def cpost(p, b):
            code, d = http(base + p, b, token=token)
            return code, d

        # Seed directory data
        http(f"http://127.0.0.1:{qport}/mock/groups", {"groups": [{"id": "100200", "name": "远天工作群"}, {"id": "100300", "name": "麻将娱乐群"}]})
        http(f"http://127.0.0.1:{qport}/mock/directory", {"contacts": [{"user": {"id": "778899", "name": "阿强"}}, {"user": {"id": "665544", "name": "小明"}}]})
        http(f"http://127.0.0.1:{wport}/mock/groups", {"groups": [{"id": "8888@chatroom", "name": "微信工作群"}]})
        http(f"http://127.0.0.1:{wport}/mock/directory", {"contacts": [{"user": {"id": "wxid_boss", "name": "王师傅"}}]})

        # 1. directory groups across QQ + WeChat
        d = cget("/api/directory?action=groups")
        targets = {it["target"] for it in d["items"]}
        ok("directory.groups_cross_platform", "red:group:100200" in targets and "wechat:group:8888@chatroom" in targets, sorted(targets))
        ok("directory.groups_kind_and_login", all(it["kind"] == "group" and it["login_id"] for it in d["items"]), d["count"])

        # query search filters precisely
        d2 = cget("/api/directory?action=groups&query=" + quote("远天"))
        t2 = [it["id"] for it in d2["items"]]
        ok("directory.search_by_name_narrows", t2 == ["100200"], t2)

        # friends private targets
        df = cget("/api/directory?action=friends")
        ft = {it["target"] for it in df["items"]}
        ok("directory.friends_private_targets", "wechat:private:wxid_boss" in ft and "red:private:778899" in ft, sorted(ft))

        # 2. targets/validate read-only checks (no outbound message!)
        q_before = http(f"http://127.0.0.1:{qport}/mock/outbox")[1]["total"]
        w_before = http(f"http://127.0.0.1:{wport}/mock/outbox")[1]["total"]
        _, vr = cpost("/api/targets/validate", {"targets": [
            "red:group:100200", "red:group:9999999", "red:private:3373167460",
            "wechat:private:wxid_boss", "red:private:wxid_bad",
        ]})
        rs = {r["input"]: r for r in vr["results"]}
        ok("validate.group_reachable", rs["red:group:100200"]["ok"] is True and rs["red:group:100200"]["kind"] == "group", rs["red:group:100200"])
        ok("validate.nonexistent_group_rejected", rs["red:group:9999999"]["ok"] is False and rs["red:group:9999999"]["code"] == "group_not_found", rs["red:group:9999999"])
        ok("validate.self_private_marked_is_self", rs["red:private:3373167460"]["ok"] is True and rs["red:private:3373167460"].get("is_self") is True and rs["red:private:3373167460"]["kind"] == "private", rs["red:private:3373167460"])
        ok("validate.wx_private_reachable", rs["wechat:private:wxid_boss"]["ok"] is True and rs["wechat:private:wxid_boss"]["platform"] == "wechat", rs["wechat:private:wxid_boss"])
        ok("validate.platform_mismatch_flagged", rs["red:private:wxid_bad"]["ok"] is False and rs["red:private:wxid_bad"]["code"] == "platform_mismatch", rs["red:private:wxid_bad"])
        q_after = http(f"http://127.0.0.1:{qport}/mock/outbox")[1]["total"]
        w_after = http(f"http://127.0.0.1:{wport}/mock/outbox")[1]["total"]
        ok("validate.sends_zero_messages", q_before == q_after and w_before == w_after, (q_before, q_after, w_before, w_after))

        # 3. config replace_keys / remove_keys / reset / validation
        code, r1 = cpost("/api/plugins/cfg_probe/config", {"config": {"tags": ["x", "y", "z"]}})
        ok("config.tags_saved", code == 200 and r1.get("ok") is True, r1)
        code, r2 = cpost("/api/plugins/cfg_probe/config", {"config": {"tags": ["x", "z"]}})
        toml_txt = (root / "config.toml").read_text()
        # use python tomllib to assert exact values instead of text formatting!
        import tomllib
        def load_cfg():
            return tomllib.loads((root / "config.toml").read_text())["plugins"]["cfg_probe"]
        ok("config.tags_exact_after_middle_delete", load_cfg()["tags"] == ["x", "z"], load_cfg()["tags"])

        cpost("/api/plugins/cfg_probe/config", {"config": {"routes": {"c": 9}}, "replace_keys": ["routes"]})
        ok("config.table_replace_removes_stale_subkeys", load_cfg()["routes"] == {"c": 9}, load_cfg()["routes"])

        code, rr = cpost("/api/plugins/cfg_probe/config/reset", {"keys": ["routes"]})
        ok("config.reset_key_restores_default", code == 200 and rr.get("ok") is True and load_cfg()["routes"] == {"a": 1, "b": 2}, load_cfg()["routes"])

        code, rbad = cpost("/api/plugins/cfg_probe/config", {"config": {"mode": "bogus"}})
        ok("config.invalid_enum_rejected_and_not_saved", code == 200 and rbad.get("ok") is False and load_cfg()["mode"] == "auto", rbad.get("ok"))

        # 4. non-bot settings do NOT reconnect Satori
        clients_before = http(f"http://127.0.0.1:{qport}/mock/state")[1]["clients"]
        code, sres = cpost("/api/settings", {"command_prefix": ["!", "/"]})
        time.sleep(1.5)
        clients_after = http(f"http://127.0.0.1:{qport}/mock/state")[1]["clients"]
        ok("settings.prefix_change_no_satori_reconnect", code == 200 and sres.get("satori_restarted") is False and clients_before == clients_after, (sres.get("satori_restarted"), clients_before, clients_after))

        # 5. resource panel iframe bridge & CORS
        code, hdrs, body = http(base + f"/api/plugins/gles/panel/gles_console/page?t={token}", method="GET", raw=True)
        hlow = {k.lower(): v for k, v in hdrs.items()}
        html = body.decode(errors="replace")
        ok("iframe.page_200_and_cors_header", code == 200 and hlow.get("access-control-allow-origin") == "*", (code, hlow.get("access-control-allow-origin")))
        ok("iframe.csp_allows_console_origin_and_bridge_script", f"http://127.0.0.1:{cport}" in hlow.get("content-security-policy", "") and "window.fetch" in html and "Authorization" in html, hlow.get("content-security-policy", ""))

        req = urllib.request.Request(base + "/api/plugins/gles/panel/gles_console/action/anything", method="OPTIONS")
        with urllib.request.urlopen(req, timeout=10) as r:
            ok("iframe.options_preflight_ok", r.status == 204 and r.headers.get("access-control-allow-origin") == "*", r.status)

        # 6. migrate scan / plan / apply live self-overwrite guard
        src_v1 = WORK / "v1-source"
        (src_v1 / "data").mkdir(parents=True)
        (src_v1 / "config.toml").write_text('command_prefix = ["/"]\n[anti_recall]\nenabled = false\n')
        conn = sqlite3.connect(src_v1 / "data" / "bot.db")
        conn.execute("CREATE TABLE message_records (id INTEGER PRIMARY KEY, platform TEXT, self_id TEXT, message_id TEXT, channel_id TEXT, guild_id TEXT, user_id TEXT, content_rich TEXT, time INTEGER)")
        conn.commit(); conn.close()

        code, sc = cpost("/api/migrate/scan", {"paths": [str(src_v1)]})
        ok("migrate.scan_finds_synthetic_v1", code == 200 and any(c["path"] == str(src_v1) and c["kind"] == "v1" for c in sc.get("candidates", [])), sc)

        target_new = WORK / "migrated-new-root"
        code, pl = cpost("/api/migrate/plan", {"from": str(src_v1), "target_root": str(target_new)})
        ok("migrate.plan_on_target_dir_returns_plan_id", code == 200 and pl.get("ok") is True and pl.get("plan_id"), (code, str(pl)[:300]))

        code, self_apply = cpost("/api/migrate/apply", {"plan_id": pl.get("plan_id", ""), "target_root": str(root), "confirm": "开始迁移"})
        ok("migrate.web_apply_refuses_overwriting_running_self", code == 400 and "正在运行" in str(self_apply), (code, str(self_apply)[:200]))

        code, no_confirm = cpost("/api/migrate/apply", {"plan_id": pl.get("plan_id", ""), "target_root": str(target_new)})
        ok("migrate.web_apply_requires_confirm_text", code == 409, code)

        passed = sum(1 for r in RESULTS if r["ok"])
        print(f"\nSUMMARY: {passed}/{len(RESULTS)} passed", flush=True)
        out_env = os.environ.get("RESULT_OUT")
        if out_env:
            out_env_path = Path(out_env)
            out_env_path.write_text(json.dumps({"passed": passed, "total": len(RESULTS), "results": RESULTS}, ensure_ascii=False, indent=2))
    finally:
        cleanup()

if __name__ == "__main__":
    try:
        main()
    except Exception as e:
        print(f"\nFAILED: {e}", file=sys.stderr, flush=True)
        sys.exit(1)
