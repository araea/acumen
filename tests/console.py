#!/usr/bin/env python3
"""统一配置/设置/备份/日志/审计/迁移核验与 shadcn/ui 控制台的隔离端到端验收。"""
import base64, json, os, shutil, signal, socket, sqlite3, subprocess, sys, time, urllib.error, urllib.parse, urllib.request
from http.server import ThreadingHTTPServer, BaseHTTPRequestHandler
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-console"
RESULTS = []
PROCS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:600]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:240]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:800])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http(url, body=None, raw=False, timeout=20):
    data = None
    headers = {}
    if body is not None:
        data = body if raw else json.dumps(body, ensure_ascii=False).encode()
        headers["content-type"] = "application/octet-stream" if raw else "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            text = r.read().decode("utf-8", errors="replace")
            try:
                return r.status, json.loads(text)
            except Exception:
                return r.status, text
    except urllib.error.HTTPError as e:
        text = e.read().decode("utf-8", errors="replace")
        try:
            return e.code, json.loads(text)
        except Exception:
            return e.code, text


def wait_until(fn, timeout=15.0, interval=0.05):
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


class MockHandler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        body = b"{\"data\":[{\"id\":\"demo-a\"},{\"id\":\"demo-b\"}]}" if "/models" in self.path else b"{}"
        self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(body))); self.end_headers(); self.wfile.write(body)


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-mock-satori", "acumen-echo", "acumen-help", "acumen-ambient", "acumen-oai", "acumen-welcome"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build first")
    site_port = free_port()
    server = ThreadingHTTPServer(("127.0.0.1", site_port), MockHandler)
    threading = __import__("threading")
    threading.Thread(target=server.serve_forever, daemon=True).start()
    PROCS.append(("site", server, None))
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"

    root = WORK / "root"; root.mkdir()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], cwd=ROOT, check=True, capture_output=True)
    import platform as pf
    termux = bool(os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""))
    for folder, manifest_rel, binary in [("echo", "crates/plugins/echo/manifest.json", "acumen-echo"), ("help", "crates/plugins/help/manifest.json", "acumen-help"), ("ambient", "crates/plugins/ambient/manifest.json", "acumen-ambient"), ("oai", "crates/plugins/oai/manifest.json", "acumen-oai"), ("welcome", "crates/plugins/welcome/manifest.json", "acumen-welcome")]:
        m = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8"))
        if termux:
            m["platform"] = {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
        else:
            m["platform"] = {"os": "linux", "arch": "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
        mf = WORK / f"{folder}.json"; mf.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{folder}.apkg"
        subprocess.run([str(BIN / "acumen"), "pack", "--manifest", str(mf), "--binary", str(BIN / binary), "--out", str(pkg)], cwd=ROOT, check=True, capture_output=True)
        subprocess.run([str(BIN / "acumen"), "install", str(pkg), "--root", str(root)], cwd=ROOT, check=True, capture_output=True)

    initial_cfg = f"""instance_name = "知微"
command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"
module = "satori_qq"

[console]
enabled = true
bind = "127.0.0.1"
port = {console_port}
dev_assets = "{ROOT / 'res/console'}"

[update]
repositories = ["https://120.26.241.127/bot-updates/acumen-v3"]
channel = "stable"
auto = false
window_start = "03:00"
window_end = "05:00"

[plugins.echo]
enabled = true
extra_table = {{ api_key = "secret123", marker = "keep" }}
custom_flag = true

[plugins.help]
enabled = true
image_enabled = true
image_scale = 3.0

[plugins.oai]
enabled = true

[plugins.oai.providers.demo]
api_base = "http://127.0.0.1:{site_port}"
api_key = "sk-demo-secret"
models = ["demo-seed"]
"""
    cfg_path = root / "config.toml"
    cfg_path.write_text(initial_cfg, encoding="utf-8")
    os.chmod(cfg_path, 0o600)
    logf = open(WORK / "host.log", "wb")
    power_script = WORK / "power.sh"
    power_script.write_text("#!/data/data/com.termux/files/usr/bin/bash\nprintf '%s\\n' \"$*\" >> \"$POWER_LOG\"\n", encoding="utf-8")
    os.chmod(power_script, 0o755)
    power_log = WORK / "power.log"
    host_env = {**os.environ, "ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "120000",
                "ACUMEN_POWER_RESTART_CMD": f"{power_script} restart", "ACUMEN_POWER_STOP_CMD": f"{power_script} stop", "POWER_LOG": str(power_log)}
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], cwd=ROOT,
                            env=host_env, stdout=logf, stderr=subprocess.STDOUT)
    PROCS.append(("host", host, logf))

    def api(path, body=None, raw=False):
        sep = "&" if "?" in path else "?"
        return http(f"http://127.0.0.1:{console_port}{path}{sep}t={token}", body, raw=raw)

    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        token = (root / "state/console-token").read_text().strip()
        state_url = f"http://127.0.0.1:{console_port}/api/state?t={token}"
        assert wait_until(lambda: (lambda s: bool(s.get("satori", {}).get("connections")) and all(c.get("events_live") for c in s["satori"]["connections"]))(http(state_url)[1]), 20), "satori not live"

        def state():
            return api("/api/state")[1]

        # 0. 控制台登录 Cookie、favicon 与回执忽略
        with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{console_port}/?t={token}")) as resp:
            set_cookie = resp.headers.get("set-cookie", "")
        ok("auth.cookie_set_on_token_url", set_cookie.startswith(f"acumen_token={token};") and "HttpOnly" in set_cookie and "SameSite=Strict" in set_cookie, "cookie set with HttpOnly/SameSite")
        with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{console_port}/api/state", headers={"Cookie": f"acumen_token={token}"})) as resp:
            cookie_state = json.loads(resp.read().decode("utf-8"))
        import re as _re
        expected_host_version = _re.search(r'^version = "([^"]+)"', (ROOT / "crates/host/Cargo.toml").read_text(encoding="utf-8"), _re.M).group(1)
        ok("auth.cookie_authenticates_api", cookie_state.get("ok") is True and cookie_state["host"]["version"] == expected_host_version, cookie_state.get("host", {}).get("version"))
        try:
            urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{console_port}/api/state"), timeout=5)
            no_cookie_code = 200
        except urllib.error.HTTPError as err:
            no_cookie_code = err.code
        ok("auth.no_cookie_rejected", no_cookie_code == 401, no_cookie_code)
        with urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{console_port}/favicon.ico")) as resp:
            fav_status, fav_type = resp.status, resp.headers.get("content-type", "")
            favicon = resp.read()
        ok("console.favicon_served", fav_status == 200 and "svg" in fav_type
           and favicon == (ROOT / "res/console/icon.svg").read_bytes(), (fav_status, fav_type))
        # Check the URLs clients actually request, including the version used by installed PWAs.
        import hashlib
        base_url = f"http://127.0.0.1:{console_port}"
        with urllib.request.urlopen(base_url + "/manifest.webmanifest") as resp:
            manifest_raw, manifest_type = resp.read(), resp.headers.get("content-type", "")
        manifest = json.loads(manifest_raw.decode("utf-8"))
        pairs = {(i["sizes"], i["purpose"]) for i in manifest["icons"]}
        required = {(s, p) for s in ("192x192", "512x512") for p in ("any", "maskable")}
        ok("pwa.manifest_icons_complete", "manifest" in manifest_type and manifest["name"] == "知微 Acumen"
           and manifest["id"] == manifest["start_url"] == "/" and manifest["theme_color"] == "#fafafa"
           and manifest["color_scheme_dark"]["theme_color"] == "#09090b" and required <= pairs
           and all(" " not in p for _, p in pairs) and ("512x512", "monochrome") in pairs, sorted(pairs))
        routes = [s["url"] for s in manifest["shortcuts"]]
        ok("pwa.launcher_shortcuts", routes == ["/?tab=memory", "/?tab=installed", "/?view=help"], routes)
        with urllib.request.urlopen(base_url + "/") as resp:
            index_html = resp.read().decode("utf-8", "replace")
        links = _re.findall(r'<link rel="(?:icon|apple-touch-icon|mask-icon)" href="([^"]+)"', index_html)
        ok("pwa.html_meta_ready", 'content="#fafafa"' in index_html and 'content="#09090b"' in index_html
           and {"icon.svg", "icon-16.png", "icon-32.png", "icon-192.png", "apple-touch-icon.png", "icon-monochrome.svg"}
           <= {urllib.parse.urlsplit(href).path for href in links}, links)
        sw_source = urllib.request.urlopen(base_url + "/sw.js").read().decode("utf-8", "replace")
        ok("pwa.sw_shell_version_matches", f"acumen-console-{expected_host_version}" in sw_source
           and all(f"{name}?v={expected_host_version}" in index_html for name in ("console.css", "app.js", "workspace.js"))
           and f"console.css?v={expected_host_version}" in sw_source, expected_host_version)
        urls = set(links) | {i["src"] for item in [manifest, *manifest["shortcuts"]] for i in item["icons"]}
        served = {}
        for url in sorted(urls):
            with urllib.request.urlopen(base_url + "/" + url, timeout=5) as resp:
                body = resp.read()
                served[url] = (resp.status, resp.headers.get("content-type", ""), len(body))
            path, _, version = url.partition("?v=")
            expected_type = "image/png" if path.endswith(".png") else "image/svg+xml"
            assert expected_type in served[url][1] and version == hashlib.sha256(body).hexdigest()[:10], served[url]
        ok("pwa.icons_served", all(v[0] == 200 for v in served.values()), served)
        st0 = state()
        ok("state.plugin_version_epoch", all(isinstance(p.get("version_epoch"), int) for p in st0.get("plugins", [])), [p.get("version_epoch") for p in st0.get("plugins", [])])

        db_path = root / "data/acumen.db"
        assert wait_until(lambda: db_path.exists(), 10), "db not found"
        def seed_failed(ids):
            con = sqlite3.connect(str(db_path))
            now_i = int(time.time())
            for rid in ids:
                if rid.endswith("a"):
                    detail, text = 'message.create HTTP 503: {"code":"session_stabilizing","message":"QQ session stabilizing; retry after 19s"}', "刚才那条提醒没有送达"
                else:
                    detail, text = 'message.create HTTP 400: {"code":"media_unresolved","message":"remote URLs cannot be fetched: upload the file with upload_media first"}', "一张没有上传成功的配图"
                con.execute("INSERT OR REPLACE INTO receipts(receipt_id,op_id,idem_key,plugin_id,feature,generation,channel_id,group_id,login_id,platform,self_id,actor,call_chain,status,message_ids,detail,text,reply_to,sent_after_ms,created_at,updated_at,reconcile_attempts,next_reconcile,resolved_at,dismissed_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                            (rid, "", "", "echo", "echo", 1, "10001", "10001", "mock", "red", "bot-1", "{}", "[]", "failed", "[]", detail, text, "", 0, now_i, now_i, 0, 0, now_i * 1000, 0))
            con.commit(); con.close()
        seed_failed(["rc-api-a", "rc-api-b"])
        s0 = state()
        ok("receipts.failed_active_counted", s0["receipts_summary"]["failed"] == 2 and s0["receipts_summary"]["failed_dismissed"] == 0, {k: s0["receipts_summary"][k] for k in ("failed", "failed_dismissed")})
        code, listing = api("/api/receipts?status=failed&limit=10&include_dismissed=1")
        ok("receipts.failed_list_includes_dismissed_flag", code == 200 and len(listing["receipts"]) == 2 and all(r.get("dismissed_at", 0) == 0 for r in listing["receipts"]), listing.get("failed"))
        ok("receipts.failed_rows_explainable", all(r.get("feature") == "echo" and r.get("text") and "HTTP" in r.get("detail", "") for r in listing["receipts"]), [(r.get("feature"), r.get("text")) for r in listing["receipts"]])
        code, one = api("/api/receipts/rc-api-a/dismiss", {})
        ok("receipts.dismiss_one", code == 200 and one.get("ok") and one["receipt"]["dismissed_at"] > 0, one.get("receipt", {}).get("dismissed_at"))
        s1 = state()
        ok("receipts.dismiss_one_counts", s1["receipts_summary"]["failed"] == 1 and s1["receipts_summary"]["failed_dismissed"] == 1, {k: s1["receipts_summary"][k] for k in ("failed", "failed_dismissed")})
        code, listing2 = api("/api/receipts?status=failed&limit=10")
        ok("receipts.active_list_hides_dismissed", code == 200 and len(listing2["receipts"]) == 1 and listing2["receipts"][0]["receipt_id"] == "rc-api-b", [r["receipt_id"] for r in listing2.get("receipts", [])])
        code, all_done = api("/api/receipts/dismiss-failed", {})
        ok("receipts.dismiss_all", code == 200 and all_done.get("ok") and all_done.get("dismissed") == 1, all_done.get("dismissed"))
        s2 = state()
        ok("receipts.dismiss_all_clears_active", s2["receipts_summary"]["failed"] == 0 and s2["receipts_summary"]["failed_dismissed"] == 2, {k: s2["receipts_summary"][k] for k in ("failed", "failed_dismissed")})
        ok("receipts.dismiss_audited", any(x["action"] in ("receipt.dismissed", "receipt.dismissed_all") for x in api("/api/audit?limit=120")[1]["items"]), "audit ok")

        # 1. 设置视图脱敏
        code, res = api("/api/settings")
        ok("settings.view", code == 200 and res.get("ok") and res["settings"]["instance_name"] == "知微" and res["settings"]["command_prefix"] == ["!"], res.get("settings", {}).get("instance_name"))
        ok("settings.secret_not_exposed", "devtoken" not in json.dumps(res), "token hidden")
        ok("settings.bot_token_set_flag", res["settings"]["bots"][0]["token_set"] is True and "token" not in res["settings"]["bots"][0], res["settings"]["bots"])
        ok("settings.paths_and_backups_present", res["settings"]["paths"]["config"] == str(cfg_path) and isinstance(res.get("backups"), list), res["settings"]["paths"])

        # 2. 非法设置被拒绝且不产生备份
        before_cfg = cfg_path.read_text(encoding="utf-8")
        code, bad = api("/api/settings", {"console": {"bind": "0.0.0.0"}})
        ok("settings.bind_rejects_non_loopback", code == 400 and "回环" in str(bad), (code, bad))
        code, bad = api("/api/settings", {"command_prefix": []})
        ok("settings.empty_prefix_rejected", code == 400, (code, bad))
        ok("settings.invalid_no_change_no_backup", cfg_path.read_text(encoding="utf-8") == before_cfg and api("/api/config/backups")[1]["backups"] == [])

        # 3. 合法设置保存：校验、自动备份、热加载、bot token 保持、通道范围
        cur = res["settings"]
        payload = {
            "instance_name": "知微测试",
            "command_prefix": ["!", "/"],
            "global_filter": {"enable_blacklist": True, "enable_whitelist": False, "blacklist": ["999000"], "whitelist": []},
            "update": {"repositories": cur["update"]["repositories"], "channel": "stable", "window_start": "03:00", "window_end": "06:00", "auto": False, "jitter_seconds": 900, "check_interval_minutes": 360},
            "console": {"enabled": True, "bind": "127.0.0.1", "port": console_port, "dev_assets": str(ROOT / "res/console")},
            "channels": {"echo": {"white": [], "black": ["123456"]}},
            "bots": [{"id": "mock", "enabled": True, "protocol": "satori", "url": f"http://127.0.0.1:{mock_port}", "module": "satori_qq", "token": ""}],
        }
        code, saved = api("/api/settings", payload)
        after_cfg = cfg_path.read_text(encoding="utf-8")
        ok("settings.save_ok", code == 200 and saved.get("ok") and "instance_name" in saved.get("changed", []) and saved.get("backup"), {"code": code, "changed": saved.get("changed"), "backup": saved.get("backup")})
        ok("settings.saved_to_disk", 'instance_name = "知微测试"' in after_cfg and "/" in after_cfg and '123456' in after_cfg and 'window_end = "06:00"' in after_cfg, after_cfg[:200])
        ok("settings.bot_token_preserved_on_empty", "devtoken" in after_cfg and "devtoken" not in json.dumps(saved), "token kept in config only")
        ok("settings.backup_created_before_save", bool(saved.get("backup")) and any(b["id"] == saved["backup"] for b in api("/api/config/backups")[1]["backups"]), saved.get("backup"))
        ok("settings.live_prefix_reload", wait_until(lambda: state()["host"]["prefixes"] == ["!", "/"], 5), state()["host"]["prefixes"])
        ok("settings.bots_reconnect_live", wait_until(lambda: (lambda s: bool(s["satori"]["connections"]) and all(c.get("online") and c.get("events_live") for c in s["satori"]["connections"]))(state()), 15), state()["satori"]["connections"])
        audit = api("/api/audit?limit=50")[1]["items"]
        ok("audit.settings_recorded", any(x["action"] == "settings:update" for x in audit), [x["action"] for x in audit[:5]])

        # 4. 备份详情脱敏 + diff
        first_backup = saved["backup"]
        code, detail = api(f"/api/config/backups/{first_backup}")
        detail_text = json.dumps(detail, ensure_ascii=False)
        diff_text = json.dumps(detail.get("diff", []), ensure_ascii=False)
        ok("backup.detail_redacted", code == 200 and "devtoken" not in detail_text and "secret123" not in detail_text and "********" in detail_text, detail.get("meta"))
        ok("backup.diff_shows_changes", any(op["op"] == "add" and "知微测试" in op["text"] for op in detail.get("diff", [])) and any(op["op"] == "del" and 'instance_name = "知微"' in op["text"] for op in detail.get("diff", [])), len(detail.get("diff", [])))
        ok("backup.diff_not_expose_secret", "devtoken" not in diff_text and "secret123" not in diff_text)
        code, _ = api("/api/config/backups/..%2Fconfig.toml")
        ok("backup.path_traversal_rejected", code == 404, code)

        # 5. 手动备份 + 恢复备份（先自动备份当前，再恢复并热重连）
        code, created = api("/api/config/backups", {"reason": "manual"})
        ok("backup.manual_create", code == 200 and created.get("backup") and len(created["backups"]) >= 2, created.get("backup"))
        code, restored = api(f"/api/config/backups/{first_backup}/restore", {})
        after_restore = cfg_path.read_text(encoding="utf-8")
        ok("backup.restore", code == 200 and restored.get("restored") == first_backup and 'instance_name = "知微"' in after_restore and "devtoken" in after_restore and '123456' not in after_restore, {"code": code, "res": restored})
        ok("backup.pre_restore_saved", any("-pre-restore" in b["id"] for b in api("/api/config/backups")[1]["backups"]), [b["id"] for b in api("/api/config/backups")[1]["backups"][:4]])
        ok("backup.restore_hot_reconnect", wait_until(lambda: (lambda s: state()["host"]["prefixes"] == ["!"] and bool(s["satori"]["connections"]) and all(c.get("events_live") for c in s["satori"]["connections"]))(state()), 15), state()["host"]["prefixes"])
        ok("audit.restore_recorded", any(x["action"] == "config:restore" for x in api("/api/audit?limit=80")[1]["items"]))

        # 6. 插件配置：未知键/嵌套密钥脱敏、占位保留、全键保存、非法类型不落盘
        echo = next(p for p in state()["plugins"] if p["id"] == "echo")
        feat = echo["features"][0]
        cfg_json = feat["config"]
        ok("plugin_config.nested_secret_redacted", cfg_json.get("extra_table", {}).get("api_key") == "********" and cfg_json.get("extra_table", {}).get("marker") == "keep" and cfg_json.get("custom_flag") is True, cfg_json)
        ok("plugin_config.raw_secret_not_in_state", "secret123" not in json.dumps(state(), ensure_ascii=False))
        edit = json.loads(json.dumps(cfg_json))
        edit["extra_table"]["marker"] = "changed"
        edit["new_flag"] = "added"
        backups_before = len(api("/api/config/backups")[1]["backups"])
        code, upd = api("/api/plugins/echo/config", {"config": edit})
        disk = cfg_path.read_text(encoding="utf-8")
        state_echo = next(p for p in state()["plugins"] if p["id"] == "echo")["features"][0]["config"]
        ok("plugin_config.save_placeholders_preserved", code == 200 and upd.get("ok") and "secret123" in disk and 'marker = "changed"' in disk and 'new_flag = "added"' in disk, {"code": code, "ok": upd.get("ok")})
        ok("plugin_config.state_redacts_new", state_echo.get("extra_table", {}).get("marker") == "changed" and state_echo.get("new_flag") == "added" and state_echo.get("extra_table", {}).get("api_key") == "********", state_echo)
        ok("plugin_config.backup_on_save", len(api("/api/config/backups")[1]["backups"]) == backups_before + 1)
        bad_edit = json.loads(json.dumps(edit)); bad_edit["enabled"] = "yes"
        disk_before_bad = cfg_path.read_text(encoding="utf-8")
        code, bad_res = api("/api/plugins/echo/config", {"config": bad_edit})
        ok("plugin_config.invalid_rejected", code == 200 and bad_res.get("ok") is False and cfg_path.read_text(encoding="utf-8") == disk_before_bad, {"code": code, "ok": bad_res.get("ok")})
        ok("audit.config_update_recorded", any(x["action"] == "config:update" and "echo" in x["detail"] for x in api("/api/audit?limit=100")[1]["items"]))

        # 7. 日志查看 API：来源/级别/关键词筛选、脱敏不回显凭证
        code, logs = api("/api/logs?n=2000")
        entries = logs.get("entries", [])
        ok("logs.api_filtered_shape", code == 200 and logs.get("ok") and isinstance(logs.get("files"), list) and len(logs["files"]) >= 1 and len(entries) >= 1 and len(logs.get("lines", [])) == len(entries), {"files": len(logs.get("files", [])), "entries": len(entries)})
        logs_blob = json.dumps(logs, ensure_ascii=False)
        ok("logs.no_secret_leak", "devtoken" not in logs_blob and token not in logs_blob and "console ready at <redacted-url>" in logs_blob, "token/secret absent")
        code, filtered = api("/api/logs?n=2000&q=config&level=info")
        ok("logs.query_and_level_filter", code == 200 and all("config" in e["text"].lower() for e in filtered.get("entries", [])) and all(e["level"] == "info" for e in filtered.get("entries", [])), len(filtered.get("entries", [])))
        code, only_host = api("/api/logs?n=2000&file=plugin-host.log")
        ok("logs.file_filter", code == 200 and all(e["file"] == "plugin-host.log" for e in only_host.get("entries", [])), len(only_host.get("entries", [])))

        # 8. 审计筛选
        code, audit_q = api("/api/audit?limit=100&q=config:restore")
        ok("audit.filter_query", code == 200 and audit_q.get("items") and all("config:restore" in (x["action"] + x["detail"]) for x in audit_q["items"]), len(audit_q.get("items", [])))

        # 9. 迁移状态与核验（全新实例）
        code, mig = api("/api/migrate")
        ok("migrate.status_shape", code == 200 and mig.get("ok") and mig.get("v2_present") is False and mig.get("v1_present") is False, mig)
        code, mv = api("/api/migrate/verify", {})
        ok("migrate.verify_no_record", code == 200 and mv.get("ok") is False and "没有迁移记录" in str(mv.get("error", "")), mv)

        # 10. 诊断缓存清理 + 重连接口
        code, cleared = api("/api/cache/clear", {})
        ok("cache.clear", code == 200 and cleared.get("ok") and "doctor_cache" in cleared.get("cleared", []), cleared)
        code, rec = api("/api/settings", {"reconnect": True})
        ok("settings.reconnect", code == 200 and rec.get("reconnected") is True, rec)
        ok("settings.reconnect_online", wait_until(lambda: (lambda s: bool(s["satori"]["connections"]) and all(c.get("online") and c.get("events_live") for c in s["satori"]["connections"]))(state()), 15))
        ok("settings.channels_remove", (lambda r: r.get("ok") and "echo" not in api("/api/settings")[1]["settings"]["channels"])(api("/api/settings", {"channels": {"echo": {"white": [], "black": [], "remove": True}}})[1]))

        # 10b. 业务面板：ambient 人格/记录编辑、OAI 模型拉取与 ping
        code, amb = api("/api/plugins/ambient/panel/ambient_console")
        amb_files = {f["name"]: f for f in (amb.get("data", {}).get("files") or [])}
        ok("ambient.panel_view", code == 200 and set(amb_files) == {"persona", "self", "rules", "voice"} and all(v.get("content") for v in amb_files.values()) and "world" in amb.get("data", {}), list(amb_files))
        marker = "PANEL_PERSONA_" + token[:6]
        code, saved_amb = api("/api/plugins/ambient/panel/ambient_console/action/save_file", {"params": {"name": "persona", "content": "测试人格 " + marker}})
        persona_path = root / "data/plugins/ambient/persona.md"
        ok("ambient.persona_save", code == 200 and saved_amb.get("result", {}).get("ok") and persona_path.exists() and marker in persona_path.read_text(encoding="utf-8"), (code, saved_amb))
        code, view_amb = api("/api/plugins/ambient/panel/ambient_console")
        pv = next((f for f in view_amb.get("data", {}).get("files", []) if f.get("name") == "persona"), {})
        ok("ambient.persona_reloaded", marker in pv.get("content", ""), pv.get("content", "")[:60])
        code, reset_amb = api("/api/plugins/ambient/panel/ambient_console/action/reset_file", {"params": {"name": "persona"}, "confirm": "恢复模板"})
        ok("ambient.persona_reset_template", code == 200 and reset_amb.get("result", {}).get("ok") and marker not in persona_path.read_text(encoding="utf-8") and len(persona_path.read_text(encoding="utf-8")) > 20, (code, reset_amb))
        code, oai = api("/api/plugins/oai/panel/oai_console")
        oai_data = oai.get("data", {})
        demo = next((p for p in oai_data.get("providers", []) if p.get("name") == "demo"), {})
        ok("oai.panel_view", code == 200 and demo.get("key_set") is True and demo.get("models_count") == 1 and "sk-demo-secret" not in json.dumps(oai, ensure_ascii=False), demo)
        code, fetched = api("/api/plugins/oai/panel/oai_console/action/refresh_models", {"params": {}})
        fres = fetched.get("result", {})
        fp = next((x for x in fres.get("providers", []) if x.get("name") == "demo"), {})
        ok("oai.refresh_models", code == 200 and fres.get("ok") and fp.get("ok") and fp.get("count") == 2 and "demo-a" in fp.get("models", []) and isinstance(fp.get("latency_ms"), int) and "sk-demo-secret" not in json.dumps(fetched, ensure_ascii=False), fp)
        code, oai2 = api("/api/plugins/oai/panel/oai_console")
        demo2 = next((p for p in oai2.get("data", {}).get("providers", []) if p.get("name") == "demo"), {})
        ok("oai.models_persisted", demo2.get("models_count") == 2, demo2.get("models_count"))
        code, ping = api("/api/plugins/oai/panel/oai_console/action/ping", {"params": {"name": "demo"}})
        pp = next((x for x in ping.get("result", {}).get("providers", []) if x.get("name") == "demo"), {})
        ok("oai.ping", code == 200 and ping.get("result", {}).get("ok") and pp.get("ok") and isinstance(pp.get("latency_ms"), int), pp)

        # 10c. SSE 实时日志：追加一行后推送到达
        sse_events = []
        sse_ready = [False]
        def sse_reader():
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{console_port}/api/logs/stream?t={token}", timeout=10) as r:
                    for raw in r:
                        line = raw.decode("utf-8", errors="replace").strip()
                        if line == "event: ready":
                            sse_ready[0] = True
                        if line.startswith("data: "):
                            sse_events.append(line[6:])
                            if "SSE_MARKER" in line:
                                break
            except Exception:
                pass
        import threading as _th
        _th.Thread(target=sse_reader, daemon=True).start()
        ok("logs.sse_connected", bool(wait_until(lambda: sse_ready[0], 6)), sse_ready[0])
        log_path = root / "logs" / "plugin-host.log"
        log_path.parent.mkdir(parents=True, exist_ok=True)
        with open(log_path, "a", encoding="utf-8") as lf:
            lf.write(f"{int(time.time())} SSE_MARKER_line_from_test\n")
        ok("logs.sse_pushes_new_line", bool(wait_until(lambda: any("SSE_MARKER_line_from_test" in e for e in sse_events), 8)), sse_events[-2:])

        # 10d. Web 启停接口：确认文本、调度外部命令与审计
        ok("power.flags_in_state", state().get("power", {}).get("restart_configured") is True and state().get("power", {}).get("stop_configured") is True, state().get("power"))
        code, bad_power = api("/api/power", {"action": "restart", "confirm": "错"})
        ok("power.rejects_wrong_confirm", code == 409 and "confirmation text required" in str(bad_power), (code, bad_power))
        code, ok_power = api("/api/power", {"action": "restart", "confirm": "重启知微"})
        ok("power.restart_scheduled", code == 200 and ok_power.get("ok") and wait_until(lambda: power_log.exists() and "restart" in power_log.read_text(encoding="utf-8"), 5), (code, ok_power))
        code, ok_stop = api("/api/power", {"action": "stop", "confirm": "停止知微"})
        ok("power.stop_scheduled", code == 200 and ok_stop.get("ok") and wait_until(lambda: "stop" in power_log.read_text(encoding="utf-8"), 5), (code, ok_stop))
        ok("power.audited", any(x["action"] == "power.restart" for x in api("/api/audit?limit=120")[1]["items"]) and any(x["action"] == "power.stop" for x in api("/api/audit?limit=120")[1]["items"]))

        # 10e. 配图图库 / photoEditor：上传去重、缩略图、越权拒绝、删除与配置保存
        tiny_png = base64.b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==')
        code, up1 = api('/api/plugins/welcome/asset?name=' + urllib.parse.quote('欢迎图 1.png'), tiny_png, raw=True)
        up_name = up1.get('name', '') if isinstance(up1, dict) else ''
        ok('gallery.upload_new', code == 200 and up_name.startswith('欢迎图1-') and up_name.endswith('.png') and up1.get('width') == 1 and up1.get('height') == 1 and up1.get('reused') is False, (code, up1))
        code, up2 = api('/api/plugins/welcome/asset?name=dupe.png', tiny_png, raw=True)
        ok('gallery.upload_dedup_reuse', code == 200 and up2.get('name') == up_name and up2.get('reused') is True, (code, up2))
        code, lst = api('/api/plugins/welcome/gallery')
        gasset = next((a for a in lst.get('assets', []) if a.get('name') == up_name), {})
        ok('gallery.list_assets', code == 200 and gasset.get('width') == 1 and gasset.get('height') == 1 and gasset.get('size') == len(tiny_png), (code, lst))
        def raw_get(path):
            sep = '&' if '?' in path else '?'
            with urllib.request.urlopen(urllib.request.Request(f'http://127.0.0.1:{console_port}{path}{sep}t={token}')) as resp:
                return resp.status, resp.headers.get('content-type', ''), resp.read()
        st, ctype, got = raw_get('/api/plugins/welcome/asset/' + urllib.parse.quote(up_name))
        ok('gallery.asset_original', st == 200 and ctype == 'image/png' and got == tiny_png, (st, ctype, len(got)))
        st, ctype, thumb = raw_get('/api/plugins/welcome/asset/' + urllib.parse.quote(up_name) + '?w=64')
        ok('gallery.asset_thumbnail', st == 200 and ctype == 'image/jpeg' and thumb[:2] == b'\xff\xd8' and len(thumb) > 20, (st, ctype, len(thumb)))
        try:
            st, ctype, _ = raw_get('/api/plugins/welcome/asset/no-such-file.png')
        except urllib.error.HTTPError as err:
            st = err.code
        ok('gallery.asset_missing_404', st == 404, st)
        try:
            raw_get('/api/plugins/welcome/asset/..%2F..%2Fconfig.toml')
            trav = 200
        except urllib.error.HTTPError as err:
            trav = err.code
        ok('gallery.asset_path_traversal_rejected', trav in (400, 404), trav)
        code, no_gal = api('/api/plugins/echo/gallery')
        ok('gallery.plugin_not_registered_404', code == 404, code)
        code, bad_img = api('/api/plugins/welcome/asset?name=bad.txt', b'not an image at all', raw=True)
        ok('gallery.upload_non_image_rejected', code == 400, (code, bad_img))
        wel = next(p for p in state()['plugins'] if p['id'] == 'welcome')
        wcfg = json.loads(json.dumps(wel['features'][0]['config']))
        wjoin = dict(wcfg.get('join') or {})
        wjoin['images'] = [up_name]
        wcfg['join'] = wjoin
        code, wres = api('/api/plugins/welcome/config', {'config': wcfg})
        wel2 = next(p for p in state()['plugins'] if p['id'] == 'welcome')
        ok('gallery.config_saved', code == 200 and wres.get('ok') is True and wel2['features'][0]['config']['join']['images'] == [up_name], (code, wres.get('ok')))
        del_req = urllib.request.Request(f'http://127.0.0.1:{console_port}/api/plugins/welcome/asset/' + urllib.parse.quote(up_name) + f'?t={token}', method='DELETE')
        with urllib.request.urlopen(del_req) as resp:
            deleted = json.loads(resp.read().decode('utf-8'))
        ok('gallery.delete_asset', deleted.get('deleted') is True and not (root / 'data/plugins/welcome' / up_name).exists(), deleted)
        code, up3 = api('/api/plugins/welcome/asset?name=keep.png', tiny_png, raw=True)
        ok('gallery.reupload_after_delete', code == 200 and up3.get('reused') is False, (code, up3))
        wjoin['images'] = [up3.get('name', '')]
        wcfg['join'] = wjoin
        api('/api/plugins/welcome/config', {'config': wcfg})
        # 10f. OAI 房间与收件箱面板：建房/详情/历史/清空/删除与收件箱清理
        code, ov = api('/api/plugins/oai/panel/oai_console')
        ok('oai.room_list_shape', code == 200 and isinstance(ov.get('data', {}).get('room_list'), list) and isinstance(ov.get('data', {}).get('inbox'), list), list(ov.get('data', {}).keys()))
        code, created_room = api('/api/plugins/oai/panel/oai_console/action/room_save', {'params': {'name': '测试房', 'description': '集成测试', 'model': 'demo/custom', 'thinking': 'high', 'tools': 'web', 'system_prompt': '你是一只测试猫'}})
        cr = created_room.get('result', {})
        ok('oai.room_create', code == 200 and cr.get('ok') and cr.get('created') is True and cr.get('room', {}).get('name') == '测试房', (code, cr))
        code, bad_room = api('/api/plugins/oai/panel/oai_console/action/room_save', {'params': {'name': '带 空格'}})
        ok('oai.room_invalid_name_rejected', code == 400, (code, bad_room))
        code, bad_room2 = api('/api/plugins/oai/panel/oai_console/action/room_save', {'params': {'name': '测试房'}})
        ok('oai.room_duplicate_rejected', code == 400 and '已存在' in str(bad_room2), (code, bad_room2))
        code, saved_room = api('/api/plugins/oai/panel/oai_console/action/room_save', {'params': {'original_name': '测试房', 'name': '二房', 'description': '改过描述', 'model': '', 'thinking': 'low', 'tools': 'full', 'system_prompt': '新提示词'}})
        ok('oai.room_update', code == 200 and saved_room.get('result', {}).get('created') is False, (code, saved_room.get('result', {}).get('room')))
        cfg_file = root / 'data/plugins/oai/config.json'
        stored_cfg = json.loads(cfg_file.read_text(encoding='utf-8'))
        room_cfg = next(a for a in stored_cfg['agents'] if a['name'] == '二房')
        room_cfg['public_history'] = [{'role': 'user', 'content': '你好', 'timestamp': 100, 'from': 'u1'}, {'role': 'assistant', 'content': '在的', 'timestamp': 101, 'from': 'bot'}]
        room_cfg['private_histories'] = {'wx_u9': [{'role': 'user', 'content': '私聊消息', 'timestamp': 102, 'from': 'wx_u9'}]}
        cfg_file.write_text(json.dumps(stored_cfg, ensure_ascii=False, indent=2), encoding='utf-8')
        code, detail_pub = api('/api/plugins/oai/panel/oai_console/action/room_detail', {'params': {'name': '二房', 'scope': 'public', 'user_id': ''}})
        dp = detail_pub.get('result', {})
        ok('oai.room_history_public', code == 200 and dp.get('total') == 2 and len(dp.get('messages', [])) == 2 and dp.get('room', {}).get('system_prompt') == '新提示词', (code, dp.get('total')))
        code, detail_priv = api('/api/plugins/oai/panel/oai_console/action/room_detail', {'params': {'name': '二房', 'scope': 'private', 'user_id': 'wx_u9'}})
        dpr = detail_priv.get('result', {})
        ok('oai.room_history_private', code == 200 and dpr.get('total') == 1 and dpr.get('messages', [{}])[0].get('content') == '私聊消息', (code, dpr.get('total')))
        code, bad_clear = api('/api/plugins/oai/panel/oai_console/action/room_clear', {'params': {'name': '二房', 'scope': 'public'}, 'confirm': '错'})
        ok('oai.room_clear_needs_confirm', code in (400, 409), code)
        code, cleared = api('/api/plugins/oai/panel/oai_console/action/room_clear', {'params': {'name': '二房', 'scope': 'public'}, 'confirm': '清空历史'})
        ok('oai.room_clear_public', code == 200 and cleared.get('result', {}).get('removed') == 2, (code, cleared))
        code, after_pub = api('/api/plugins/oai/panel/oai_console/action/room_detail', {'params': {'name': '二房', 'scope': 'public'}})
        ok('oai.room_clear_keeps_private', after_pub.get('result', {}).get('total') == 0 and after_pub.get('result', {}).get('room', {}).get('private_total') == 1, after_pub.get('result', {}).get('total'))
        inbox_dir = root / 'data/plugins/oai/inbox'
        inbox_dir.mkdir(parents=True, exist_ok=True)
        (inbox_dir / 'report.txt').write_text('hello inbox', encoding='utf-8')
        code, ov2 = api('/api/plugins/oai/panel/oai_console')
        ok('oai.inbox_listed', code == 200 and any(x.get('name') == 'report.txt' and x.get('size') == 11 for x in ov2.get('data', {}).get('inbox', [])), ov2.get('data', {}).get('inbox'))
        code, bad_inbox = api('/api/plugins/oai/panel/oai_console/action/inbox_clear', {'params': {}, 'confirm': '错'})
        ok('oai.inbox_clear_needs_confirm', code in (400, 409), code)
        code, cleared_inbox = api('/api/plugins/oai/panel/oai_console/action/inbox_clear', {'params': {}, 'confirm': '清理收件箱'})
        ok('oai.inbox_clear', code == 200 and cleared_inbox.get('result', {}).get('removed') == 1 and not (inbox_dir / 'report.txt').exists(), (code, cleared_inbox))
        code, del_bad = api('/api/plugins/oai/panel/oai_console/action/room_delete', {'params': {'name': '二房'}, 'confirm': '错'})
        ok('oai.room_delete_needs_confirm', code in (400, 409), code)
        code, deleted = api('/api/plugins/oai/panel/oai_console/action/room_delete', {'params': {'name': '二房'}, 'confirm': '删除房间'})
        code, ov3 = api('/api/plugins/oai/panel/oai_console')
        ok('oai.room_delete', code == 200 and deleted.get('result', {}).get('ok') and not any(a.get('name') == '二房' for a in ov3.get('data', {}).get('room_list', [])), deleted)
        # 11. CDP UI 审计（M3E、抽屉、新页面、深浅色、大字、离线恢复、面板）
        console_url = f"http://127.0.0.1:{console_port}/?t={token}"
        audit_path = ROOT / "docs/console-ui-audit.json"
        node = shutil.which("node") or "node"
        env = os.environ.copy()
        proc = subprocess.run([node, str(ROOT / "scripts/ui_audit.mjs"), console_url], capture_output=True, text=True, timeout=240, env=env)
        out_text = (proc.stdout or "").strip()
        try:
            audit_json = json.loads(out_text)
        except Exception:
            raise AssertionError("ui_audit did not output JSON: " + out_text[-500:] + " err=" + (proc.stderr or "")[-500:])
        audit_path.write_text(json.dumps(audit_json, ensure_ascii=False, indent=2), encoding="utf-8")
        failed = {k: v for k, v in audit_json.get("results", {}).items() if not v.get("ok")}
        ok("ui.audit_all", proc.returncode == 0 and audit_json.get("ok") and not failed, {"count": len(audit_json.get("results", {})), "failed": failed})

        # 11b. CDP 交互验收：配置表单、设置保存、备份差异/恢复、日志筛选、核验、审计
        e2e_out = ROOT / "docs/console-ui-e2e.json"
        e2e_proc = subprocess.run([node, str(ROOT / "scripts/ui_console_e2e.mjs"), console_url, str(e2e_out)], capture_output=True, text=True, timeout=180, env=env)
        try:
            e2e_json = json.loads(e2e_out.read_text(encoding="utf-8")) if e2e_out.exists() else {"ok": False, "results": {}}
        except Exception:
            e2e_json = {"ok": False, "results": {}}
        e2e_failed = [k for k, v in e2e_json.get("results", {}).items() if not v.get("ok")]
        ok("ui.interactive_e2e", e2e_proc.returncode == 0 and e2e_json.get("ok") and not e2e_failed, {"count": len(e2e_json.get("results", {})), "failed": e2e_failed, "out": (e2e_proc.stdout or "")[-250:]})

        # 11c. CDP 稳定性：无失败提示/告警、Cookie 免口令、无重绘抖动与自动滚动
        stab_out = ROOT / "docs/console-ui-stability.json"
        stab_proc = subprocess.run([node, str(ROOT / "scripts/ui_stability.mjs"), console_url, str(stab_out)], capture_output=True, text=True, timeout=300, env=env)
        try:
            stab_json = json.loads(stab_out.read_text(encoding="utf-8")) if stab_out.exists() else {"ok": False, "results": {}}
        except Exception:
            stab_json = {"ok": False, "results": {}}
        stab_failed = [k for k, v in stab_json.get("results", {}).items() if not v.get("ok")]
        ok("ui.stability", stab_proc.returncode == 0 and stab_json.get("ok") and not stab_failed, {"count": len(stab_json.get("results", {})), "failed": stab_failed, "out": (stab_proc.stdout or "")[-200:]})

        # 11d. 失败回执忽略与待确认回执闭环界面回归
        seed_failed(["rc-ui-a", "rc-ui-b"])
        con_u = sqlite3.connect(str(db_path))
        now_u = int(time.time())
        far_ms_u = (now_u + 3600) * 1000
        seed_u_cols = "(receipt_id,op_id,idem_key,plugin_id,feature,generation,channel_id,group_id,login_id,platform,self_id,actor,call_chain,status,message_ids,detail,text,reply_to,sent_after_ms,created_at,updated_at,reconcile_attempts,next_reconcile,resolved_at,dismissed_at,media_kind,media_size,track_since_ms)"
        con_u.execute(f"INSERT OR REPLACE INTO receipts{seed_u_cols} VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                      ("rc-ui-unk-video", "", "", "video_parse", "video_parse", 1, "1097295981", "1097295981", "mock", "red", "bot-1", "{}", "[]", "unknown", "[]", "not observed yet; reconcile retry", "__file__:演示视频样本.mp4", "", now_u * 1000, now_u, now_u, 3, far_ms_u, 0, 0, "video", 123456, now_u * 1000))
        con_u.execute(f"INSERT OR REPLACE INTO receipts{seed_u_cols} VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                      ("rc-ui-pend-text", "", "", "oai", "oai", 1, "private:3373167460", "", "mock", "red", "bot-1", "{}", "[]", "pending", "[]", "", "待核对文本样本", "", now_u * 1000, now_u, now_u, 0, far_ms_u, 0, 0, "", 0, now_u * 1000))
        con_u.commit(); con_u.close()
        rcpt_out = ROOT / "docs/console-ui-receipts.json"
        rcpt_proc = subprocess.run([node, str(ROOT / "scripts/ui_receipts_e2e.mjs"), console_url, str(rcpt_out)], capture_output=True, text=True, timeout=120, env=env)
        try:
            rcpt_json = json.loads(rcpt_out.read_text(encoding="utf-8")) if rcpt_out.exists() else {"ok": False, "results": {}}
        except Exception:
            rcpt_json = {"ok": False, "results": {}}
        rcpt_failed = [k for k, v in rcpt_json.get("results", {}).items() if not v.get("ok")]
        ok("ui.receipts_dismiss", rcpt_proc.returncode == 0 and rcpt_json.get("ok") and not rcpt_failed, {"failed": rcpt_failed, "err": (rcpt_proc.stderr or "")[-480:], "out_tail": (rcpt_proc.stdout or "")[-180:]})
        ok("ui.receipts_no_active_after", state()["receipts_summary"]["failed"] == 0, state()["receipts_summary"]["failed"])
        ok("ui.receipts_no_unresolved_after", state()["receipts_summary"]["unresolved"] == 0, state()["receipts_summary"])

        # 11e. 配图图库 / photoEditor 界面交互（上传、预览、移除、图库选回、保存）
        gal_out = ROOT / 'docs/console-ui-gallery.json'
        gal_proc = subprocess.run([node, str(ROOT / 'scripts/ui_gallery_e2e.mjs'), console_url, str(gal_out)], capture_output=True, text=True, timeout=180, env=env)
        try:
            gal_json = json.loads(gal_out.read_text(encoding='utf-8')) if gal_out.exists() else {'ok': False, 'results': {}}
        except Exception:
            gal_json = {'ok': False, 'results': {}}
        gal_failed = [k for k, v in gal_json.get('results', {}).items() if not v.get('ok')]
        ok('ui.gallery_e2e', gal_proc.returncode == 0 and gal_json.get('ok') and not gal_failed, {'count': len(gal_json.get('results', {})), 'failed': gal_failed, 'out': (gal_proc.stdout or '')[-250:]})
        # 11f. OAI 房间与收件箱面板界面交互（分区、新建房间、历史详情、删除）
        oai_ui_out = ROOT / 'docs/console-ui-oai.json'
        oai_ui_proc = subprocess.run([node, str(ROOT / 'scripts/ui_oai_e2e.mjs'), console_url, str(oai_ui_out)], capture_output=True, text=True, timeout=180, env=env)
        try:
            oai_ui_json = json.loads(oai_ui_out.read_text(encoding='utf-8')) if oai_ui_out.exists() else {'ok': False, 'results': {}}
        except Exception:
            oai_ui_json = {'ok': False, 'results': {}}
        oai_ui_failed = [k for k, v in oai_ui_json.get('results', {}).items() if not v.get('ok')]
        ok('ui.oai_rooms_e2e', oai_ui_proc.returncode == 0 and oai_ui_json.get('ok') and not oai_ui_failed, {'count': len(oai_ui_json.get('results', {})), 'failed': oai_ui_failed, 'out': (oai_ui_proc.stdout or '')[-250:]})
        # 12. 新页面截图（浅/深，CDP 等待加载与动画）
        chrome = os.environ.get("CHROME") or shutil.which("chromium-browser") or shutil.which("chromium")
        if chrome and os.environ.get("ACUMEN_UI_SHOTS") == "1" and "ACUMEN_SKIP_SHOTS" not in os.environ:
            shots = ROOT / "docs/screenshots"; shots.mkdir(parents=True, exist_ok=True)
            env2 = os.environ.copy(); env2["CHROME"] = chrome
            shot_proc = subprocess.run([node, str(ROOT / "scripts/ui_shots.mjs"), console_url, str(shots), "config", "settings", "logs", "backups", "ambient", "oai"], capture_output=True, text=True, timeout=240, env=env2)
            ok("ui.screenshots_generated", shot_proc.returncode == 0, (shot_proc.stdout or "")[-300:] + (shot_proc.stderr or "")[-300:])
            for page in ["config", "settings", "logs", "backups", "ambient", "oai"]:
                for theme in ["light", "dark"]:
                    dest = shots / f"console-{page}-{theme}.png"
                    ok(f"ui.screenshot_{page}_{theme}", dest.exists() and dest.stat().st_size > 5000, dest.stat().st_size if dest.exists() else 0)
        # 13. 插件卸载与重装闭环（UI 卸载 -> 状态/配置/数据保留 -> 大包上传重装）
        life_out = ROOT / "docs/console-ui-lifecycle.json"
        life_proc = subprocess.run([node, str(ROOT / "scripts/ui_plugin_lifecycle.mjs"), console_url, str(WORK / "echo.apkg"), str(root), str(life_out)], capture_output=True, text=True, timeout=180, env=env)
        try:
            life_json = json.loads(life_out.read_text(encoding="utf-8")) if life_out.exists() else {"ok": False, "results": {}}
        except Exception:
            life_json = {"ok": False, "results": {}}
        life_failed = [k for k, v in life_json.get("results", {}).items() if not v.get("ok")]
        ok("ui.plugin_uninstall_reinstall", life_proc.returncode == 0 and life_json.get("ok") and not life_failed, {"count": len(life_json.get("results", {})), "failed": life_failed, "out": (life_proc.stdout or "")[-300:]})
        ok("lifecycle.reinstalled_state", any(p["id"] == "echo" for p in state()["plugins"]), [p["id"] for p in state()["plugins"]])
    finally:
        out = ROOT / "docs/console-results.json"
        out.write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
        for name, proc, fobj in PROCS:
            try:
                if hasattr(proc, "shutdown"):
                    proc.shutdown()
                elif proc.poll() is None:
                    proc.send_signal(signal.SIGTERM)
                    try:
                        proc.wait(timeout=4)
                    except Exception:
                        proc.kill()
                if fobj:
                    fobj.close()
            except Exception:
                pass
        print("WROTE", out, flush=True)


if __name__ == "__main__":
    main()
