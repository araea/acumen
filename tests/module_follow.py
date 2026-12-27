#!/usr/bin/env python3
"""本机 Satori 模块自动联动验收：初始自动读取模块端口/令牌、模块换端口换令牌后自动重连、手动令牌覆盖优先。"""
import json, os, shutil, signal, socket, subprocess, sys, time, urllib.parse, urllib.request
from pathlib import Path
ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
MOCK = BIN / "acumen-mock-satori"
WORK = PREFIX / "tmp" / "ac3-module-follow"
RESULTS = []
PROCS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:500]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:260]) if detail and not cond else ""), flush=True)


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def wait(fn, timeout=25):
    end = time.time() + timeout
    while time.time() < end:
        try:
            v = fn()
            if v: return v
        except Exception:
            pass
        time.sleep(0.15)
    return None


def start_mock(port, token, self_id="12345"):
    log = open(WORK / f"mock-{port}-{time.time_ns()}.log", "wb")
    p = subprocess.Popen([str(MOCK), "--listen", f"127.0.0.1:{port}", "--platform", "red", "--adapter", "satori-qq",
                          "--self-id", self_id, "--token", token], stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
    PROCS.append(p)
    if not wait(lambda: socket.create_connection(("127.0.0.1", port), timeout=1) and True, 8):
        raise RuntimeError(f"mock {port} not ready")
    return p, log


def api(base, token, path, body=None):
    data = None if body is None else json.dumps(body, ensure_ascii=False).encode()
    headers = {"Cookie": "acumen_token=" + token}
    if data is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(f"{base}/api/{path}", data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=5) as r:
        return json.loads(r.read().decode())


def connections(state):
    return state.get("satori", {}).get("connections") or []


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    root = WORK / "root"; root.mkdir()
    modules = WORK / "modules"; (modules / "satori_qq").mkdir(parents=True)
    t1 = "tok-one-" + os.urandom(3).hex(); t2 = "tok-two-" + os.urandom(3).hex(); t3 = "tok-manual-" + os.urandom(3).hex()
    p1 = free_port(); mock1, log1 = start_mock(p1, t1)
    cfg_mod = modules / "satori_qq" / "config.json"
    cfg_mod.write_text(json.dumps({"port": p1, "token": t1}), encoding="utf-8")
    cport = free_port()
    subprocess.run([str(BIN / "acumen"), "init", "--root", str(root)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env={**os.environ, "ACUMEN_BIN_DIR": str(BIN)})
    (root / "config.toml").write_text(f'''command_prefix = ["!"]
[[bots]]
id = "satori_qq"
enabled = true
protocol = "satori"
url = ""
token = ""
module = "satori_qq"
[console]
enabled = true
bind = "127.0.0.1"
port = {cport}
''', encoding="utf-8")
    env = {**os.environ, "ACUMEN_SATORI_MODULE_ROOT": str(modules)}
    subprocess.run([str(BIN / "acumen"), "config", "validate", "--root", str(root)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    ok("config_validate_allows_module_follow", True)
    host_log = open(WORK / "host.log", "wb")
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", str(root)], stdin=subprocess.DEVNULL, stdout=host_log, stderr=subprocess.STDOUT, env=env)
    PROCS.append(host)
    url_file = root / "state/console-url.txt"
    assert wait(lambda: url_file.exists() and url_file.read_text().strip(), 15), "console url missing"
    raw = url_file.read_text().strip(); u = urllib.parse.urlsplit(raw)
    tok = urllib.parse.parse_qs(u.query).get("t", [""])[0]; base = f"http://{u.netloc}"
    ok("bootstrap_connect_via_module", bool(wait(lambda: any(c.get("events_live") and c.get("self_id") == "12345" and c.get("endpoint") == f"http://127.0.0.1:{p1}" for c in connections(api(base, tok, "state"))), 20)), connections(api(base, tok, "state")))

    # 模块换端口+令牌：杀掉旧 mock，更新模块配置，启动新 mock；宿主应自动发现并切到新地址与令牌
    mock1.terminate(); mock1.wait(timeout=8)
    p2 = free_port(); mock2, _ = start_mock(p2, t2)
    time.sleep(1.0)
    cfg_mod.write_text(json.dumps({"port": p2, "token": t2}), encoding="utf-8")
    st2 = wait(lambda: [c for c in connections(api(base, tok, "state")) if c.get("events_live") and c.get("endpoint") == f"http://127.0.0.1:{p2}"] or None, 25)
    ok("hot_reload_port_and_token", bool(st2), connections(api(base, tok, "state")))
    settings = api(base, tok, "settings")
    qq = next(b for b in settings["settings"]["bots"] if b["id"] == "satori_qq")
    ok("module_snapshot_updated", qq.get("module_status", {}).get("port") == p2 and qq.get("follows_module") is True and qq.get("module_status", {}).get("token_set") is True, qq)

    # 手动填写令牌优先：保存显式令牌 t3，模块里仍是 t2，连接应使用 t3
    bots = settings["settings"]["bots"]
    payload = {"bots": [{"id": "satori_qq", "enabled": True, "protocol": "satori", "url": "", "module": "satori_qq", "token": t3}]}
    api(base, tok, "settings", payload)
    mock2.terminate(); mock2.wait(timeout=8)
    time.sleep(0.4)
    p3 = p2 if False else p2  # 同一端口换令牌
    mock3, _ = start_mock(p3, t3)
    st3 = wait(lambda: [c for c in connections(api(base, tok, "state")) if c.get("events_live") and c.get("endpoint") == f"http://127.0.0.1:{p3}"] or None, 25)
    ok("manual_token_override_used", bool(st3), connections(api(base, tok, "state")))
    settings2 = api(base, tok, "settings")
    qq2 = next(b for b in settings2["settings"]["bots"] if b["id"] == "satori_qq")
    ok("manual_token_reported_as_override", qq2.get("token_set") is True and qq2.get("follows_module") is True, qq2)
    # 清理显式令牌恢复跟随
    api(base, tok, "settings", {"bots": [{"id": "satori_qq", "enabled": True, "protocol": "satori", "url": "", "module": "satori_qq", "token_clear": True}]})
    settings3 = api(base, tok, "settings")
    qq3 = next(b for b in settings3["settings"]["bots"] if b["id"] == "satori_qq")
    ok("token_clear_restores_follow", qq3.get("token_set") is False, qq3)

    print(f"SUMMARY {sum(1 for r in RESULTS if r['ok'])}/{len(RESULTS)} passed")
    return 0 if all(r["ok"] for r in RESULTS) else 1


if __name__ == "__main__":
    try:
        rc = main()
    finally:
        for p in PROCS:
            try: p.terminate(); p.wait(timeout=4)
            except Exception:
                try: p.kill()
                except Exception: pass
    sys.exit(rc)
