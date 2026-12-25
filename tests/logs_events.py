#!/usr/bin/env python3
"""3.21.0 日志分轨验收：消息/群事件时间线 API + SSE + 增量日志缓存性能 + 真实 Chromium UI。"""
import json, os, platform as pf, shutil, signal, socket, subprocess, sys, threading, time, urllib.error, urllib.parse, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-logs-events"
RESULTS = []
PROCS = []
METRICS = {}


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:600]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:260]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:900])


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, method=None, timeout=20):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body).encode(); headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method=method or ("POST" if data is not None else "GET"))
    with urllib.request.urlopen(req, timeout=timeout) as r:
        text = r.read().decode()
        try: return r.status, json.loads(text)
        except Exception: return r.status, text


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(interval)
    return None


def platform_block():
    termux = bool(os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""))
    if termux:
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    arch = "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64"
    return {"os": "linux", "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def run(cmd):
    p = subprocess.run([str(c) for c in cmd], cwd=ROOT, capture_output=True, text=True, timeout=180)
    if p.returncode != 0:
        raise AssertionError(f"cmd failed {cmd}: {p.stderr[-1000:]}")
    return p


class Host:
    def __init__(self, root, mock_port, console_port, token):
        self.root = Path(root); self.mock_port = mock_port; self.console_port = console_port; self.token = token
        self.log_file = open(WORK / "host.log", "ab")
        self.proc = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(self.root)], cwd=ROOT, stdout=self.log_file, stderr=subprocess.STDOUT)
        PROCS.append(("host", self.proc, self.log_file))
        assert wait_until(lambda: self.state().get("satori", {}).get("connections") and all(c.get("events_live") for c in self.state()["satori"]["connections"]), 25), "satori not live"

    def state(self):
        return http_json(f"http://127.0.0.1:{self.console_port}/api/state?t={self.token}")[1]

    def api(self, path, body=None):
        return http_json(f"http://127.0.0.1:{self.console_port}{path}{'&' if '?' in path else '?'}t={self.token}", body)

    def events(self, query=""):
        return self.api("/api/events?limit=2000" + ("&" + query if query else ""))[1]

    def close(self):
        if self.proc.poll() is None:
            self.proc.send_signal(signal.SIGTERM)
            try: self.proc.wait(timeout=8)
            except Exception: self.proc.kill()
        try: self.log_file.close()
        except Exception: pass


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-mock-satori", "acumen-echo", "acumen-group-title"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build workspace first")
    mock_port, console_port = free_port(), free_port()
    mock_out = open(WORK / "mock.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{mock_port}", "--token", "devtoken", "--self-id", "bot-1", "--platform", "red", "--adapter", "satori-qq"], cwd=ROOT, stdout=mock_out, stderr=subprocess.STDOUT)
    PROCS.append(("mock", mock, mock_out))
    assert wait_until(lambda: http_json(f"http://127.0.0.1:{mock_port}/health")[0] == 200, 10), "mock not ready"
    root = WORK / "root"; root.mkdir()
    run([BIN / "acumen", "init", "--root", root])
    plat = platform_block()
    for feature, d, binary in [("echo", "echo", "acumen-echo"), ("group_title", "group-title", "acumen-group-title")]:
        m = json.loads((ROOT / f"crates/plugins/{d}/manifest.json").read_text(encoding="utf-8"))
        m["platform"] = plat
        mp = WORK / f"{feature}.json"; mp.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        pkg = WORK / f"{feature}.apkg"
        run([BIN / "acumen", "pack", "--manifest", mp, "--binary", BIN / binary, "--out", pkg])
        run([BIN / "acumen", "install", pkg, "--root", root])
    token = "logsevents0123456789"
    cfg = f"""command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mock_port}"
token = "devtoken"

[console]
enabled = true
bind = "127.0.0.1"
port = {console_port}
token = {json.dumps(token)}
dev_assets = {json.dumps(str(ROOT / 'res/console'))}

[plugins.echo]
enabled = true

[plugins.group_title]
enabled = true
sync_remote = true
"""
    (root / "config.toml").write_text(cfg, encoding="utf-8")

    def send(body):
        return http_json(f"http://127.0.0.1:{mock_port}/mock/event", body)

    host = Host(root, mock_port, console_port, token)
    try:
        base = f"http://127.0.0.1:{console_port}"
        # 认证边界
        code = None
        try:
            urllib.request.urlopen(base + "/api/events", timeout=5)
            code = 200
        except urllib.error.HTTPError as err:
            code = err.code
        ok("events.auth_required", code == 401, code)
        try:
            urllib.request.urlopen(base + "/api/events/stream", timeout=5)
            sse_code = 200
        except urllib.error.HTTPError as err:
            sse_code = err.code
        ok("events.stream_auth_required", sse_code == 401, sse_code)

        # 产生消息、媒体消息、群事件、请求、机器人动作与发出消息
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-ming", "user_name": "小明", "text": "大家好，这是第一条测试消息", "message_id": "m1"})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-hong", "user_name": "小红", "content": "看这张图<img src=\"https://example.test/a.png\"/>", "message_id": "m2"})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-new", "user_name": "新同学", "type": "guild-member-added"})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-left", "user_name": "离开的人", "type": "guild-member-removed"})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-kicked", "user_name": "被移出的人", "type": "guild-member-removed", "operator_id": "u-admin"})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-bad", "user_name": "被禁言的人", "type": "guild-member-updated", "operator_id": "u-admin", "extra": {"_type": "satori-qq/mute", "_data": {"duration": 600000}}})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-title", "user_name": "头衔成员", "type": "guild-member-updated", "extra": {"_type": "satori-qq/title", "_data": {"title": "摸鱼王"}}})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-req", "user_name": "申请同学", "type": "guild-request", "content": "入群暗号：芝麻开门", "message_id": "req1"})
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-hong", "user_name": "小红", "text": "!echo 回声测试", "message_id": "m3"})
        assert wait_until(lambda: any("回声测试" in str(m.get("content", "")) for m in http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id=g-log")[1].get("outbox", [])), 12), "echo outbox"
        send({"group_id": "g-title", "group_name": "头衔测试群", "user_id": "u1", "user_name": "号主", "text": "!群头衔 设置 永久摸鱼王", "message_id": "m4"})
        assert wait_until(lambda: any("已设置" in str(m.get("content", "")) for m in http_json(f"http://127.0.0.1:{mock_port}/mock/outbox?channel_id=g-title")[1].get("outbox", [])), 12), "title outbox"
        # 等所有事件进入时间线
        got = wait_until(lambda: (lambda d: d if len(d.get("events", [])) >= 11 else None)(host.events()), 12)
        ok("events.recorded_and_shape", bool(got) and got.get("ok") and got.get("counts", {}).get("message", 0) >= 3 and got.get("counts", {}).get("notice", 0) >= 4 and got.get("counts", {}).get("event", 0) >= 1 and got.get("counts", {}).get("request", 0) >= 1 and got.get("counts", {}).get("action", 0) >= 1 and got.get("counts", {}).get("outbound", 0) >= 2, got.get("counts") if got else None)
        evs = got["events"]
        by_topic = {}
        for e in evs:
            by_topic.setdefault(e.get("topic"), []).append(e)
        msg = next(e for e in evs if e.get("topic") == "message.created" and e.get("text") == "大家好，这是第一条测试消息")
        ok("events.message_metadata", msg.get("group_name") == "测试日志群" and msg.get("user_name") == "小明" and msg.get("user_id") == "u-ming" and msg.get("message_id") == "m1" and msg.get("kind") == "message", {k: msg.get(k) for k in ("group_name", "user_name", "user_id", "message_id", "kind")})
        media = next(e for e in evs if e.get("topic") == "message.created" and e.get("user_name") == "小红" and e.get("message_id") == "m2")
        ok("events.message_media_segments", "image" in (media.get("segments") or []) and "看这张图" in (media.get("text") or ""), {"text": media.get("text"), "segments": media.get("segments")})
        inc = by_topic.get("notice.group_increase", [{}])[0]
        ok("events.group_increase", inc.get("user_name") == "新同学" and inc.get("group_name") == "测试日志群" and inc.get("target_id") == "u-new", inc)
        dec = by_topic.get("notice.group_decrease", [])
        kicked = next((e for e in dec if e.get("user_id") == "u-kicked"), {})
        left = next((e for e in dec if e.get("user_id") == "u-left"), {})
        ok("events.group_decrease_operator", kicked.get("operator_id") == "u-admin" and not left.get("operator_id"), {"kicked": kicked.get("operator_id"), "left": left.get("operator_id")})
        ban = by_topic.get("notice.group_ban", [{}])[0]
        ok("events.group_ban_meta", (ban.get("meta") or {}).get("duration_ms") == 600000 and ban.get("operator_id") == "u-admin" and ban.get("user_name") == "被禁言的人", ban.get("meta"))
        title_ev = next((e for e in evs if e.get("topic") == "message.created" and e.get("message_id") == "m4"), None)
        raw_title = next((e for e in evs if (e.get("meta") or {}).get("sub_type") == "satori-qq/title"), {})
        ok("events.title_notice_captured", raw_title.get("title") == "摸鱼王" and raw_title.get("user_name") == "头衔成员", {"title": raw_title.get("title"), "meta": raw_title.get("meta")})
        req_ev = next((e for e in evs if e.get("topic") == "request.group"), {})
        ok("events.request_group_text", "芝麻开门" in (req_ev.get("text") or "") and req_ev.get("user_name") == "申请同学", {"text": req_ev.get("text")})
        action_title = next((e for e in evs if e.get("topic") == "action.title" and e.get("group_id") == "g-title"), {})
        ok("events.action_title_recorded", action_title.get("title") == "永久摸鱼王" and action_title.get("target_id") == "u1" and action_title.get("group_name") == "头衔测试群" and action_title.get("feature") == "group_title", action_title)
        outbound = [e for e in evs if e.get("kind") == "outbound"]
        ok("events.outbound_recorded", any(e.get("feature") == "echo" and "回声测试" in (e.get("text") or "") for e in outbound) and any(e.get("feature") == "group_title" and "永久摸鱼王" in (e.get("text") or "") for e in outbound), [(e.get("feature"), e.get("text")) for e in outbound])
        ok("events.message_not_twice_for_self", not any(e.get("kind") == "message" and e.get("text") == "回声测试" for e in evs), len(evs))

        # 过滤与搜索 API
        noti = host.events("kind=notice")
        ok("events.api_kind_filter", len(noti["events"]) >= 4 and all(e.get("kind") == "notice" for e in noti["events"]), len(noti["events"]))
        q_events = host.events("q=" + urllib.parse.quote("小明"))
        ok("events.api_query_filter", len(q_events["events"]) >= 1 and all("小明" in json.dumps(e, ensure_ascii=False) for e in q_events["events"]), len(q_events["events"]))
        grp = host.events("group=g-title")
        ok("events.api_group_filter", len(grp["events"]) >= 2 and all(e.get("group_id") == "g-title" for e in grp["events"]), len(grp["events"]))
        plat_events = host.events("platform=qq")
        ok("events.api_platform_alias", len(plat_events["events"]) >= len(evs) and all(str(e.get("platform", "")).lower() in ("red", "qq") for e in plat_events["events"]), len(plat_events["events"]))
        latest = evs[-1]["id"]
        after = host.events(f"after_id={latest}")
        ok("events.api_after_id_empty", len(after["events"]) == 0, len(after["events"]))

        # SSE 实时推送
        sse_events = []; sse_ready = [False]
        def sse_reader():
            try:
                with urllib.request.urlopen(f"http://127.0.0.1:{console_port}/api/events/stream?t={token}&after_id={latest}", timeout=12) as r:
                    for raw in r:
                        line = raw.decode("utf-8", errors="replace").strip()
                        if line == "event: ready": sse_ready[0] = True
                        if line.startswith("data: "):
                            sse_events.append(line[6:])
                            if "SSE_EVENT_MARKER" in line: break
            except Exception:
                pass
        threading.Thread(target=sse_reader, daemon=True).start()
        ok("events.sse_connected", bool(wait_until(lambda: sse_ready[0], 6)), sse_ready[0])
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-sse", "user_name": "推送用户", "text": "SSE_EVENT_MARKER 新消息", "message_id": "m-sse"})
        ok("events.sse_pushes_event", bool(wait_until(lambda: any("SSE_EVENT_MARKER" in e for e in sse_events), 8)), sse_events[-1:])
        after2 = host.events(f"after_id={latest}")
        ok("events.api_after_id_incremental", any("SSE_EVENT_MARKER" in json.dumps(e, ensure_ascii=False) for e in after2["events"]), len(after2["events"]))

        # 脱敏（消息中出现的控制台 token 不进入事件流）
        send({"group_id": "g-log", "group_name": "测试日志群", "user_id": "u-sec", "user_name": "安全测试", "content": f"回调 https://example.test/cb?t={token} api_key=super-secret-value", "message_id": "m-sec"})
        assert wait_until(lambda: any("安全测试" in json.dumps(e, ensure_ascii=False) for e in host.events()["events"]), 6)
        blob = json.dumps(host.events(), ensure_ascii=False)
        ok("events.no_secret_leak", token not in blob and "devtoken" not in blob and "super-secret-value" not in blob, "token absent")
        ok("events.jsonl_on_disk", (root / "logs/events.jsonl").exists() and "SSE_EVENT_MARKER" in (root / "logs/events.jsonl").read_text(encoding="utf-8"), (root / "logs/events.jsonl").stat().st_size)

        # 真实 Chromium UI 验收
        out_json = WORK / "ui-results.json"
        shots = ROOT / "docs/screenshots/v321"
        if os.environ.get("ACUMEN_SKIP_SHOTS") == "1":
            shots_arg = ""
        else:
            shots.mkdir(parents=True, exist_ok=True); shots_arg = str(shots)
        env = os.environ.copy()
        env["ACUMEN_MOCK_URL"] = f"http://127.0.0.1:{mock_port}"
        node = shutil.which("node") or "node"
        p = subprocess.run([node, str(ROOT / "scripts/ui_logs_events_e2e.mjs"), f"http://127.0.0.1:{console_port}/?t={token}", str(out_json), shots_arg], capture_output=True, text=True, timeout=180, env=env)
        ui = json.loads(out_json.read_text(encoding="utf-8")) if out_json.exists() else {"ok": False, "results": {}}
        failed = [k for k, v in ui.get("results", {}).items() if not v.get("ok")]
        ok("ui.logs_events_e2e", p.returncode == 0 and ui.get("ok") and not failed, {"count": len(ui.get("results", {})), "failed": failed, "tail": (p.stdout or p.stderr or "")[-400:] if p.returncode else ""})
        METRICS["ui"] = {"count": len(ui.get("results", {})), "results": ui.get("results", {})}

        # 系统日志缓存：追加大量日志后首次全量解析（旧实现每次请求都要付这个成本）与后续增量查询对比
        logs_dir = root / "logs"
        lines_per = 4000
        files_n = 20
        pad = "系统日志缓存基准 " + ("x" * 60)
        for i in range(files_n):
            body = "".join(f"{1700000000 + j} {pad} file={i} line={j}\n" for j in range(lines_per))
            (logs_dir / f"plugin-bench-{i:02d}.log").write_text(body, encoding="utf-8")
        def logs_call(q=""):
            t0 = time.perf_counter()
            url = f"{base}/api/logs?n=2000&t={token}" + ("&" + q if q else "")
            with urllib.request.urlopen(url, timeout=30) as r:
                d = json.loads(r.read())
            return (time.perf_counter() - t0) * 1000, d
        cold_ms, cold = logs_call()
        warm = []
        last = cold
        for _ in range(16):
            ms, last = logs_call(); warm.append(ms)
        warm_sorted = sorted(warm); warm_med = warm_sorted[len(warm_sorted) // 2]
        speedup = cold_ms / max(warm_med, 0.001)
        METRICS["logs_bench"] = {"files": files_n, "lines_per_file": lines_per, "bytes": sum(p.stat().st_size for p in logs_dir.glob("plugin-bench-*.log")), "cold_ms": round(cold_ms, 2), "warm_median_ms": round(warm_med, 2), "speedup": round(speedup, 1), "cold_entries": len(cold.get("entries", [])), "warm_entries": len(last.get("entries", []))}
        ok("logs.cache_incremental_speedup", len(last.get("entries", [])) == 2000 and len(cold.get("entries", [])) == 2000 and speedup >= 100, METRICS["logs_bench"])
        # 缓存后筛选仍正确
        qms, qd = logs_call("q=line%3D3999")
        ok("logs.cache_query_filter", len(qd.get("entries", [])) >= files_n and all("line=3999" in e["text"] for e in qd["entries"]), len(qd.get("entries", [])))
        lms, ld = logs_call("level=warn&file=plugin-bench-00.log")
        ok("logs.cache_level_filter", all(e["level"] == "warn" for e in ld.get("entries", [])) and ld.get("total", -1) == 0, ld.get("total"))
        fms, fd = logs_call("file=plugin-bench-00.log")
        ok("logs.cache_file_filter", len(fd.get("entries", [])) == 2000 and all(e["file"] == "plugin-bench-00.log" for e in fd["entries"]), len(fd.get("entries", [])))

        # 重启后事件从 JSONL 恢复
        host.close()
        host = Host(root, mock_port, console_port, token)
        restored = wait_until(lambda: (lambda d: d if any("SSE_EVENT_MARKER" in json.dumps(e, ensure_ascii=False) for e in d.get("events", [])) else None)(host.events()), 12)
        ok("events.persist_across_restart", bool(restored) and restored.get("counts", {}).get("message", 0) >= 3, restored.get("counts") if restored else None)
    finally:
        host.close()
        for _, proc, f in PROCS:
            try:
                if proc.poll() is None:
                    proc.terminate()
                    try: proc.wait(timeout=5)
                    except Exception: proc.kill()
            except Exception:
                pass
            try: f.close()
            except Exception:
                pass

    RESULTS.append({"name": "_metrics", "ok": True, "detail": json.dumps(METRICS, ensure_ascii=False)})
    (ROOT / "docs/logs-events-results.json").write_text(json.dumps({"results": RESULTS, "metrics": METRICS}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print("WROTE docs/logs-events-results.json")


if __name__ == "__main__":
    main()
