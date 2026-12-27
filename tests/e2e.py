#!/usr/bin/env python3
"""知微隔离端到端与故障注入验收。"""
import json, os, shutil, signal, socket, sqlite3, subprocess, sys, time, urllib.request, urllib.error
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac2-e2e"
PROCS = []
RESULTS = []

def ok(name, cond, detail=""):
    RESULTS.append((name, bool(cond), detail))
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))

def run(args, env=None, timeout=60, expect=0, preexec=None):
    merged = os.environ.copy()
    if env: merged.update(env)
    p = subprocess.run(args, cwd=ROOT, env=merged, capture_output=True, text=True, timeout=timeout, preexec_fn=preexec)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed ({p.returncode}): {' '.join(map(str,args))}\nSTDOUT {p.stdout[-800:]}\nSTDERR {p.stderr[-1200:]}")
    return p

def ac2(*args, env=None, expect=0, root=None, timeout=60, preexec=None):
    cmd = [str(BIN / "acumen"), *map(str, args)]
    if root is not None: cmd += ["--root", str(root)]
    return run(cmd, env=env, expect=expect, timeout=timeout, preexec=preexec)

def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p

def start(args, env=None, log=None):
    merged = os.environ.copy()
    if env: merged.update(env)
    out = open(log, "wb") if log else subprocess.DEVNULL
    p = subprocess.Popen(args, cwd=ROOT, env=merged, stdout=out, stderr=subprocess.STDOUT)
    PROCS.append((p, out))
    return p

def stop(p, sig=signal.SIGINT):
    if p.poll() is None:
        try: p.send_signal(sig)
        except Exception: pass
        try: p.wait(timeout=5)
        except Exception:
            p.kill(); p.wait()

def cleanup():
    for p, out in PROCS:
        if p.poll() is None:
            try: p.terminate(); p.wait(timeout=3)
            except Exception:
                try: p.kill()
                except Exception: pass
        if out and out is not subprocess.DEVNULL:
            try: out.close()
            except Exception: pass

def http_json(url, body=None, method=None, raw=None, token=None, timeout=10):
    headers = {}
    if token is not None:
        url += ("&" if "?" in url else "?") + "t=" + token
    data = None
    if raw is not None:
        data = raw; headers["content-type"] = "application/octet-stream"
    elif body is not None:
        data = json.dumps(body).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode()
        try: return r.status, json.loads(text)
        except Exception: return r.status, text

def mock_event(port, group, text, user="u1", channel=None):
    http_json(f"http://127.0.0.1:{port}/mock/event", {"group_id": group, "channel_id": channel or group, "user_id": user, "text": text})

def outbox(port, channel):
    _, data = http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id={channel}")
    return [m.get("content", "") for m in data["outbox"]]

def wait_until(fn, timeout=8.0, interval=0.1):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None

def make_manifest(version, summary=None, extra=None):
    m = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())
    m["version"] = version
    if summary: m["summary"] = summary
    if extra: m.update(extra)
    return m

def test_packages():
    d = WORK / "packages"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    base = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())["version"]
    parts = base.split("."); nextv = ".".join(parts[:2] + [str(int(parts[2]) + 1)])
    m201 = d / "m201.json"; m201.write_text(json.dumps(make_manifest(nextv, "update test"), ensure_ascii=False))
    m200 = ROOT / "crates/plugins/echo/manifest.json"
    p200 = d / "echo200.apkg"; p201 = d / "echo201.apkg"
    ac2("pack", "--manifest", m200, "--binary", BIN / "acumen-echo", "--out", p200)
    ac2("pack", "--manifest", m201, "--binary", BIN / "acumen-echo", "--out", p201)
    root = d / "root"
    out = json.loads(ac2("install", p200, root=root).stdout)
    ok("pkg.install_basic", out["changed"] and out["version"] == base, out)
    # corrupt payload byte
    bad = bytearray(p201.read_bytes()); bad[-100] ^= 0xFF; badp = d / "bad.apkg"; badp.write_bytes(bad)
    p = ac2("install", badp, root=root, expect=None)
    ok("pkg.corrupt_rejected", p.returncode != 0 and "digest" in p.stderr.lower(), p.stderr.strip()[-120:])
    # truncated
    trunc = d / "trunc.apkg"; trunc.write_bytes(p201.read_bytes()[:200])
    p = ac2("install", trunc, root=root, expect=None)
    ok("pkg.truncated_rejected", p.returncode != 0)
    # path traversal / unsafe manifest
    raw = p201.read_bytes(); hlen = int.from_bytes(raw[8:12], "big"); header = json.loads(raw[12:12+hlen])
    header["manifest"]["files"][0]["path"] = "../evil"
    header["manifest"]["entry"] = "../evil"
    hb = json.dumps(header).encode(); evilpkg = d / "evil.apkg"
    evilpkg.write_bytes(raw[:8] + len(hb).to_bytes(4, "big") + hb + raw[12+hlen:])
    p = ac2("install", evilpkg, root=root, expect=None)
    ok("pkg.traversal_rejected", p.returncode != 0 and "unsafe" in p.stderr.lower() and not (root / "evil").exists(), p.stderr.strip()[-120:])
    # untrusted key
    wkeys = d / "wrongkeys"
    env = {"ACUMEN_KEYS": str(wkeys)}
    ac2("keygen", "--emit-trust", d / "wrong-trust.json", env=env)
    wpack = d / "wrong.apkg"
    p = run([str(BIN / "acumen"), "pack", "--manifest", str(m201), "--binary", str(BIN / "acumen-echo"), "--out", str(wpack)], env=env)
    p = ac2("install", wpack, root=root, expect=None)
    ok("pkg.untrusted_key_rejected", p.returncode != 0 and "not trusted" in p.stderr.lower(), p.stderr.strip()[-120:])
    # disk full via RLIMIT_FSIZE
    import resource
    def limit():
        resource.setrlimit(resource.RLIMIT_FSIZE, (4096, 4096))
    p = ac2("install", p201, root=root, expect=None, preexec=limit)
    ok("pkg.disk_full_keeps_old", p.returncode != 0, f"rc={p.returncode}")
    listing = json.loads(ac2("list", root=root).stdout)
    ok("pkg.state_intact_after_failures", listing["packages"][0]["version"] == base)
    # downgrade guard after install 3.0.0
    ac2("install", p201, root=root)
    p = ac2("install", p200, root=root, expect=None)
    ok("pkg.downgrade_refused", p.returncode != 0 and "降级" in p.stderr, p.stderr.strip()[-100:])
    ac2("install", p200, "--allow-downgrade", root=root)
    listing = json.loads(ac2("list", root=root).stdout)
    ok("pkg.downgrade_explicit_ok", listing["packages"][0]["version"] == base)

def test_runtime():
    base = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())["version"]
    _parts = base.split("."); nextv = ".".join(_parts[:2] + [str(int(_parts[2]) + 1)])
    d = WORK / "runtime"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    p200 = WORK / "packages/echo200.apkg"; p201 = WORK / "packages/echo201.apkg"
    if not p200.exists():
        test_packages()
    rp = d / "repeater.apkg"; np = d / "news.apkg"
    ac2("pack", "--manifest", ROOT / "crates/plugins/repeater/manifest.json", "--binary", BIN / "acumen-repeater", "--out", rp)
    ac2("pack", "--manifest", ROOT / "crates/plugins/ai-news/manifest.json", "--binary", BIN / "acumen-ai-news", "--out", np)
    repo = d / "repo"
    ac2("repo", "init", "--dir", repo)
    ac2("repo", "publish", "--dir", repo, p200)
    old_ts = (repo / "metadata/timestamp.json").read_bytes()
    ac2("repo", "publish", "--dir", repo, p201)
    feed = d / "feed"; feed.mkdir()
    xml = '<?xml version="1.0"?><rss><channel><title>T</title><item><title>Test News 1</title><link>https://example.com/1</link><description>First item</description></item></channel></rss>'
    (feed / "rss.xml").write_text(xml)
    mock_port = free_port(); console_port = free_port(); feed_port = free_port()
    root = d / "root"
    for p in (p200, rp, np):
        ac2("install", p, root=root)
    cfg = 'command_prefix = ["!"]\n\n[[bots]]\nid = "mock"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:%d"\ntoken = "devtoken"\n\n[update]\nrepositories = ["%s"]\nchannel = "stable"\n\n[console]\nenabled = true\nport = %d\ndev_assets = "%s"\n' % (mock_port, str(repo), console_port, str(ROOT / "res/console"))
    (root / "config.toml").write_text(cfg)
    feed_proc = start([sys.executable, "-m", "http.server", str(feed_port), "--bind", "127.0.0.1", "--directory", str(feed)], log=d / "feed.log")
    mock = start([str(BIN / "acumen-mock-satori"), "--listen", "127.0.0.1:%d" % mock_port, "--token", "devtoken", "--self-id", "bot-1"], log=d / "mock.log")
    host = start([str(BIN / "acumen"), "serve", "--root", str(root)], env={"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "60000"}, log=d / "host.log")
    host_pid = host.pid
    ok("runtime.console_up", wait_until(lambda: (root / "state/console-url.txt").exists() and len((root / "state/console-token").read_text().strip()) > 8, 15))
    ok("runtime.satori_connected", wait_until(lambda: http_json("http://127.0.0.1:%d/mock/state" % mock_port)[1].get("identified") == 1, 15))
    token = (root / "state/console-token").read_text().strip()
    api = "http://127.0.0.1:%d" % console_port
    def cget(path): return http_json(api + path + ("&" if "?" in path else "?") + "t=" + token)[1]
    def cpost(path, body=None):
        try:
            return http_json(api + path, body if body is not None else {}, token=token)
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()
    mock_event(mock_port, "g1", "warmup", "u0")
    time.sleep(0.4)
    mock_event(mock_port, "g1", "!echo hello-e2e")
    ok("runtime.echo_reply", wait_until(lambda: "hello-e2e" in outbox(mock_port, "g1"), 6))
    st = cget("/api/state")
    ok("runtime.host_pid_stable", st["host"]["pid"] == host_pid)
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5)
    rows = con.execute("SELECT COUNT(*) FROM messages WHERE text LIKE '%hello-e2e%'").fetchone()[0]
    agg = con.execute("SELECT COUNT(*) FROM daily_stats").fetchone()[0]
    receipts = con.execute("SELECT COUNT(*) FROM receipts WHERE status='sent'").fetchone()[0]
    con.close()
    ok("runtime.history_atomic", rows >= 1 and agg >= 1 and receipts >= 1, f"rows={rows} agg={agg} receipts={receipts}")
    code, data = cpost("/api/plugins/repeater/config", {"config": {"enabled": True, "min_times": 2, "probability": 1.0, "cooldown_seconds": 0, "max_chars": 200, "allow_same_user": False, "ignore_commands": True, "interrupt_probability": 0.0, "interrupt_texts": ["打断复读"], "remember_hours": 24}})
    ok("runtime.repeater_config", code == 200 and data.get("ok"))
    mock_event(mock_port, "g1", "aha", "u1"); time.sleep(0.35)
    mock_event(mock_port, "g1", "aha", "u2")
    ok("runtime.repeater_follows_once", wait_until(lambda: outbox(mock_port, "g1").count("aha") == 1, 5))
    mock_event(mock_port, "g1", "aha", "u3"); time.sleep(0.5)
    ok("runtime.repeater_no_loop", outbox(mock_port, "g1").count("aha") == 1, outbox(mock_port, "g1"))
    mock_event(mock_port, "g1", "brk", "u1"); time.sleep(0.25)
    mock_event(mock_port, "g1", "!echo break", "u2"); time.sleep(0.25)
    mock_event(mock_port, "g1", "brk", "u3"); time.sleep(0.5)
    ok("runtime.repeater_command_interrupt", outbox(mock_port, "g1").count("brk") == 0, outbox(mock_port, "g1"))
    code, data = cpost("/api/plugins/ai_news/config", {"config": {"enabled": True, "interval_seconds": 30, "targets": ["group:g1"], "feeds": ["http://127.0.0.1:%d/rss.xml" % feed_port], "max_items": 5, "title": "AI 资讯", "include_summary": True, "card_enabled": False}})
    ok("runtime.news_config", code == 200 and data.get("ok"))
    def task_ready():
        c = sqlite3.connect(str(root / "data/acumen.db"), timeout=5)
        n = c.execute("SELECT COUNT(*) FROM tasks WHERE feature='ai_news' AND active=1").fetchone()[0]; c.close(); return n >= 1
    ok("runtime.news_scheduled", wait_until(task_ready, 6))
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5); con.execute("UPDATE tasks SET next_run=1"); con.commit(); con.close()
    ok("runtime.news_digest_sent", wait_until(lambda: any("Test News 1" in m for m in outbox(mock_port, "g1")), 8))
    # 文本批次全部落完再统计基线（本用例关卡片图，避免首批 PNG 慢出图污染去重基线）
    time.sleep(1.0)
    before = len(outbox(mock_port, "g1"))
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5); con.execute("UPDATE tasks SET next_run=1"); con.commit(); con.close()
    time.sleep(1.8)
    ok("runtime.news_dedupe", len(outbox(mock_port, "g1")) == before, (before, len(outbox(mock_port, "g1"))))
    st = cget("/api/state")
    echo_worker = next(w for w in st["workers"] if w["feature"] == "echo")
    os.kill(echo_worker["pid"], signal.SIGKILL)
    time.sleep(0.2)
    mock_event(mock_port, "g1", "!echo after-crash")
    ok("runtime.worker_crash_isolated", wait_until(lambda: "after-crash" in outbox(mock_port, "g1"), 8))
    ok("runtime.host_survives_crash", cget("/api/state")["host"]["pid"] == host_pid)
    stop(mock, signal.SIGTERM); time.sleep(0.4)
    mock = start([str(BIN / "acumen-mock-satori"), "--listen", "127.0.0.1:%d" % mock_port, "--token", "devtoken", "--self-id", "bot-1", "--session-epoch", "2"], log=d / "mock2.log")
    ok("runtime.satori_reconnected", wait_until(lambda: http_json("http://127.0.0.1:%d/mock/state" % mock_port)[1].get("identified") == 1 and any(c.get("events_live") for c in cget("/api/state")["satori"]["connections"]), 15))
    mock_event(mock_port, "g1", "!echo after-reconnect")
    ok("runtime.reply_after_reconnect", wait_until(lambda: "after-reconnect" in outbox(mock_port, "g1"), 8))
    ok("runtime.reconnect_same_host", cget("/api/state")["host"]["pid"] == host_pid and cget("/api/state")["satori"]["total_connects"] >= 2)
    code, data = cpost("/api/update/check", {})
    ok("runtime.tuf_check", code == 200 and data.get("ok") and len(data["report"]["packages"]) >= 1, data if code != 200 else "")
    code, _ = cpost("/api/plugins/echo/lock", {"pinned": True})
    code, data = cpost("/api/update/apply", {"id": "echo", "accept_major": False})
    ok("runtime.pinned_skips_update", code == 200 and not data["report"]["applied"] and any(s["reason"] == "pinned" for s in data["report"]["skipped"]), data)
    cpost("/api/plugins/echo/lock", {"pinned": False})
    code, data = cpost("/api/update/apply", {"id": "echo", "accept_major": False})
    ok("runtime.tuf_apply_update", code == 200 and data["report"]["applied"] and data["report"]["applied"][0]["version"] == nextv, data)
    time.sleep(0.6)
    mock_event(mock_port, "g1", "!echo after-update")
    ok("runtime.updated_plugin_serves", wait_until(lambda: "after-update" in outbox(mock_port, "g1"), 6))
    ok("runtime.version_updated", next(p for p in cget("/api/state")["plugins"] if p["id"] == "echo")["version"] == nextv)
    new_ts = (repo / "metadata/timestamp.json").read_bytes()
    (repo / "metadata/timestamp.json").write_bytes(old_ts)
    code, text = cpost("/api/update/check", {})
    ok("runtime.tuf_rollback_refused", code == 400 and "rollback refused" in str(text), str(text)[:120])
    (repo / "metadata/timestamp.json").write_bytes(new_ts)
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5); con.execute("UPDATE meta SET value='99' WHERE key='schema:echo'"); con.commit(); con.close()
    code, text = cpost("/api/plugins/echo/rollback", {})
    ok("runtime.schema_rollback_refused", code == 400 and "data schema" in str(text), str(text)[:120])
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5); con.execute("UPDATE meta SET value='1' WHERE key='schema:echo'"); con.commit(); con.close()
    code, data = cpost("/api/plugins/echo/rollback", {})
    ok("runtime.rollback_ok_after_schema", code == 200 and data["outcome"]["version"] == base, data)
    # 断电恢复演练：写入消息与回执后直接 SIGKILL 宿主（无优雅退出），同根目录重启并核对持久状态与服务可用。
    mock_event(mock_port, "g1", "!echo before-powerloss")
    ok("runtime.powerloss_written", wait_until(lambda: "before-powerloss" in outbox(mock_port, "g1"), 6))
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5)
    pre_messages = con.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    pre_receipts = con.execute("SELECT COUNT(*) FROM receipts WHERE status='sent'").fetchone()[0]
    pre_tasks = con.execute("SELECT COUNT(*) FROM tasks WHERE feature='ai_news' AND active=1").fetchone()[0]
    con.close()
    host.kill(); host.wait(timeout=5)
    time.sleep(0.3)
    for stale in (root / "state/console-url.txt", root / "state/console-token"):
        if stale.exists(): stale.unlink()
    host = start([str(BIN / "acumen"), "serve", "--root", str(root)], env={"ACUMEN_ALLOW_PRIVATE_HTTP": "1", "ACUMEN_IDLE_TTL_MS": "60000"}, log=d / "host2.log")
    ok("runtime.powerloss_host_restarts", wait_until(lambda: (root / "state/console-url.txt").exists() and len((root / "state/console-token").read_text().strip()) > 8, 15))
    token = (root / "state/console-token").read_text().strip()
    ok("runtime.powerloss_satori_reconnects", wait_until(lambda: http_json("http://127.0.0.1:%d/mock/state" % mock_port)[1].get("identified") == 1, 15))
    con = sqlite3.connect(str(root / "data/acumen.db"), timeout=5)
    post_messages = con.execute("SELECT COUNT(*) FROM messages").fetchone()[0]
    post_receipts = con.execute("SELECT COUNT(*) FROM receipts WHERE status='sent'").fetchone()[0]
    post_tasks = con.execute("SELECT COUNT(*) FROM tasks WHERE feature='ai_news' AND active=1").fetchone()[0]
    con.close()
    ok("runtime.powerloss_state_intact", post_messages >= pre_messages and post_receipts >= pre_receipts and post_tasks >= pre_tasks, (pre_messages, post_messages, pre_receipts, post_receipts, pre_tasks, post_tasks))
    ok("runtime.powerloss_version_intact", next(p for p in cget("/api/state")["plugins"] if p["id"] == "echo")["version"] == base)
    mock_event(mock_port, "g1", "!echo after-powerloss")
    ok("runtime.powerloss_serves_after_restart", wait_until(lambda: "after-powerloss" in outbox(mock_port, "g1"), 8))
    stop(host); stop(mock); stop(feed_proc)

def fetch_text(url):
    with urllib.request.urlopen(url, timeout=5) as r:
        return r.status, r.read().decode(errors="replace")

def test_assets():
    d = WORK / "assets"; shutil.rmtree(d, ignore_errors=True); d.mkdir(parents=True)
    src = d / "src"; shutil.copytree(ROOT / "res/console", src)
    bundle = d / "bundle"
    ac2("assets", "pack", "--dir", src, "--out", bundle, "--version", "3.0.0")
    root = d / "root"; port = free_port()
    cfg = '[console]\nenabled = true\nport = %d\n' % port
    (root / "config.toml").parent.mkdir(parents=True, exist_ok=True)
    (root / "config.toml").write_text(cfg)
    ac2("assets", "install", "--src", bundle, root=root)
    host = start([str(BIN / "acumen"), "serve", "--root", str(root)], log=d / "host.log")
    ok("assets.console_ready", wait_until(lambda: (root / "state/console-url.txt").exists(), 10))
    token = (root / "state/console-token").read_text().strip()
    base = "http://127.0.0.1:%d" % port
    code, html = fetch_text(base + "/")
    ok("assets.verified_served", code == 200 and "知微" in html and "校验未通过" not in html)
    code_css, css = fetch_text(base + "/app.css")
    ok("assets.css_served", code_css == 200 and len(css) > 5000)
    # live signed resource update without restarting host
    (src / "index.html").write_text((src / "index.html").read_text().replace("<title>知微 · 控制台</title>", "<title>知微 · 3.0 LIVE-ASSET</title>"))
    ac2("assets", "pack", "--dir", src, "--out", d / "bundle2", "--version", "3.0.0")
    ac2("assets", "install", "--src", d / "bundle2", root=root)
    ok("assets.live_reload_zero_rust", wait_until(lambda: "LIVE-ASSET" in fetch_text(base + "/")[1], 4))
    stop(host)
    (root / "resources/console/index.html").write_text("<h1>tampered</h1>")
    host2 = start([str(BIN / "acumen"), "serve", "--root", str(root)], log=d / "host2.log")
    wait_until(lambda: (root / "state/console-url.txt").exists(), 10)
    code, html = fetch_text(base + "/")
    ok("assets.tamper_rejected", "控制台界面资源还没有安装，或签名校验未通过" in html and "tampered" not in html)
    stop(host2)

def test_migration():
    d = WORK / "migrate"; shutil.rmtree(d, ignore_errors=True)
    old = d / "old"; new = d / "new"
    (old / "data/gles").mkdir(parents=True); (old / "data/repeater").mkdir(parents=True); (old / "data/autoreply").mkdir(parents=True); (old / "data/oai").mkdir(parents=True); (old / "data/ambient").mkdir(parents=True); new.mkdir(parents=True)
    (old / "config.toml").write_text('command_prefix = ["!"]\n[global_filter]\nenable_blacklist = true\nblacklist = ["999"]\n[channels.video_parse]\nblack = ["111"]\n[[bots]]\nprotocol = "satori"\nmodule = "satori_qq"\nenabled = true\n[echo]\nenabled = true\n[repeater]\nenabled = true\nmin_times = 3\n[gles]\nenabled = true\nsummary_scale = 3.0\n[autoreply]\nenabled = true\n[autoreply.limits]\ncooldown_seconds = 12\n[qr_scan]\nenabled = true\ngenerate = false\n[lurker]\nenabled = true\ndays = 45\n[video_parse]\nenabled = false\nmax_size_mb = 20\n[song]\nenabled = true\nmax_seconds = 120\n[oai]\nenabled = true\nagent_default_model = "mock/mock-chat"\n[ambient]\nenabled = false\ngroups = ["g1"]\n')
    (old / "data/autoreply/rules.json").write_text('{"next_id": 2, "rules": [{"id": 1, "keywords": ["旧规则"], "mode": "exact", "replies": [{"text": "旧回复"}]}]}')
    (old / "data/oai/config.json").write_text('{"agents": [{"name": "旧房间", "model": "mock/mock-chat", "public_history": [{"role": "user", "content": "旧问题"}, {"role": "assistant", "content": "旧回答"}]}], "default_model": "gpt-4o", "defaults_version": 0}')
    (old / "data/ambient/persona.md").write_text("旧人格\n")
    (old / "data/gles/paper1.txt").write_text("paper-state\n")
    (old / "data/repeater/recent.json").write_text('{"x":1}')
    con = sqlite3.connect(str(old / "data/bot.db"))
    con.execute("CREATE TABLE legacy_notes(id INTEGER PRIMARY KEY, body TEXT)")
    con.execute("INSERT INTO legacy_notes(body) VALUES ('a'),('b')"); con.commit(); con.close()
    plan = json.loads(ac2("migrate", "--from", old, "--plan", root=new).stdout)
    statuses = {f["id"]: f["status"] for f in plan["features"]}
    ok("migrate.plan_features", statuses.get("echo") == "migrated" and statuses.get("gles") == "migrated" and statuses.get("autoreply") == "migrated" and statuses.get("qr_scan") == "migrated" and statuses.get("lurker") == "migrated" and statuses.get("video_parse") == "migrated" and statuses.get("song") == "migrated" and statuses.get("oai") == "migrated" and statuses.get("ambient") == "migrated", statuses)
    ok("migrate.plan_known_module_no_conflict", not any("satori_qq" in c for c in plan["conflicts"]), plan["conflicts"])
    ok("migrate.plan_leaves_old_untouched", (old / "data/gles/paper1.txt").exists() and not (old / "data/legacy").exists())
    res = json.loads(ac2("migrate", "--apply", plan["plan_id"], root=new).stdout)
    ok("migrate.apply_ok", res["ok"] and not res["already_applied"])
    text = (new / "config.toml").read_text()
    ok("migrate.config_import", "[plugins.echo]" in text and "[plugins.gles]" in text and "summary_scale = 3.0" in text and "min_times = 3" in text and "cooldown_seconds = 12" in text and "generate = false" in text and "days = 45" in text and "max_seconds = 120" in text and 'groups = ["g1"]' in text and "legacy_bots_raw" not in text)
    ok("migrate.data_preserved", (new / "data/legacy/gles/paper1.txt").read_text() == "paper-state\n" and (new / "data/plugins/repeater/recent.json").exists())
    ok("migrate.new_feature_data_copied", (new / "data/plugins/autoreply/rules.json").exists() and "旧规则" in (new / "data/plugins/autoreply/rules.json").read_text() and (new / "data/legacy/autoreply/rules.json").exists() and (new / "data/plugins/oai/config.json").exists() and "旧房间" in (new / "data/plugins/oai/config.json").read_text() and (new / "data/plugins/ambient/persona.md").read_text() == "旧人格\n")
    ok("migrate.sqlite_backup", (new / "backups/history-archive/bot.db").is_file() and not (new / "data/legacy/bot.db").exists())
    ver = json.loads(ac2("migrate", "--verify", root=new).stdout)
    ok("migrate.verify_ok", ver["ok"], ver)
    again = json.loads(ac2("migrate", "--apply", plan["plan_id"], root=new).stdout)
    ok("migrate.idempotent", again["already_applied"])
    rb = json.loads(ac2("migrate", "--rollback", root=new).stdout)
    ok("migrate.rollback_ok", rb["ok"] and not (new / "data/legacy").exists() and not (new / "state/migration.json").exists())
    # source changed after plan is refused
    plan2 = json.loads(ac2("migrate", "--from", old, "--plan", root=new).stdout)
    (old / "config.toml").write_text((old / "config.toml").read_text() + "\n# changed\n")
    p = ac2("migrate", "--apply", plan2["plan_id"], root=new, expect=None)
    ok("migrate.changed_source_refused", p.returncode != 0 and "发生变化" in p.stderr)

def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    try:
        test_packages()
        test_assets()
        test_migration()
        test_runtime()
    finally:
        cleanup()
    passed = sum(1 for _, good, _ in RESULTS if good)
    print(f"\nSUMMARY {passed}/{len(RESULTS)} passed")
    return 0 if passed == len(RESULTS) else 1

if __name__ == "__main__":
    sys.exit(main())
