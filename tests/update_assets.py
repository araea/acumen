#!/usr/bin/env python3
"""3.12.0+ update engine: auto default, console hot update, core verify/swap/rollback/health."""
import json, os, platform as pf, re, shutil, socket, struct, subprocess, sys, time, urllib.error, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-update-assets"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def wait_until(fn, timeout=15.0, interval=0.1):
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


def run(cmd, env=None):
    p = subprocess.run([str(c) for c in cmd], cwd=ROOT, capture_output=True, text=True, timeout=180, env=env)
    if p.returncode != 0:
        raise AssertionError(f"cmd failed {p.returncode}: {cmd}\n{p.stdout[-500:]}\n{p.stderr[-1000:]}")
    return p


def fake_elf(marker):
    machine = {"aarch64": 183, "x86_64": 62, "arm": 40}.get(pf.machine().lower(), 183)
    b = bytearray(256)
    b[0:4] = b"\x7fELF"; b[4] = 2; b[5] = 1; b[6] = 1
    struct.pack_into("<H", b, 16, 2)
    struct.pack_into("<H", b, 18, machine)
    m = marker.encode()
    b[64:64 + len(m)] = m
    return bytes(b)


def http(url, body=None):
    data = None; headers = {}
    if body is not None:
        data = json.dumps(body).encode()
        headers["content-type"] = "application/json"
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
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


def stop(proc, logf):
    try:
        proc.terminate(); proc.wait(timeout=8)
    except Exception:
        try: proc.kill()
        except Exception: pass
    try: logf.close()
    except Exception: pass


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    ac2 = BIN / "acumen"
    if not ac2.exists():
        raise SystemExit(f"missing {ac2}")
    root = WORK / "root"; root.mkdir()
    run([ac2, "init", "--root", root])
    cfg = (root / "config.toml").read_text(encoding="utf-8")
    ok("auto.default_true", "auto = true" in cfg)
    repo = WORK / "repo"
    run([ac2, "repo", "init", "--dir", repo])
    cargo_early = (ROOT / "crates/host/Cargo.toml").read_text(encoding="utf-8")
    mv = re.search(r'(?m)^version\s*=\s*"([0-9]+)\.[0-9]+\.[0-9]+"', cargo_early)
    test_ver = f"{int(mv.group(1)) + 1}.9.9" if mv else "9.9.9"
    console_ver = test_ver
    assets = WORK / "console-assets"
    run([ac2, "assets", "pack", "--dir", ROOT / "res/console", "--out", assets, "--version", console_ver])
    rep_c = json.loads(run([ac2, "repo", "publish-console", "--dir", repo, "--assets", assets, "--version", console_ver]).stdout)
    ok("publish.console_repo_layout", rep_c.get("published") and (repo / "console/latest.json").exists() and (repo / "console" / console_ver / "bundle.json").exists())
    old_bin = root / "bin" / "acumen"; old_bin.parent.mkdir(parents=True, exist_ok=True)
    old_bytes = fake_elf("OLD-CORE-3.11.1"); new_bytes = fake_elf(f"NEW-CORE-{test_ver}")
    old_bin.write_bytes(old_bytes); os.chmod(old_bin, 0o755)
    new_src = WORK / "acumen-new"; new_src.write_bytes(new_bytes)
    core_ver = test_ver
    rep_k = json.loads(run([ac2, "repo", "publish-core", "--dir", repo, "--binary", new_src, "--version", core_ver, "--notes", "ui test"]).stdout)
    ok("publish.core_repo_layout", rep_k.get("published") and (repo / "core/latest.json").exists() and (repo / "core" / core_ver / "core.json").exists())
    console_port = free_port(); token = "updateassetstoken0123456789"
    cfg = cfg.replace("port = 7802\ntoken = \"\"", "port = " + str(console_port) + "\ntoken = " + json.dumps(token))
    cfg = cfg.replace("repositories = []", "repositories = [" + json.dumps(repo.as_uri()) + "]", 1)
    (root / "config.toml").write_text(cfg, encoding="utf-8")
    chk = json.loads(run([ac2, "update", "check", "--root", root]).stdout)
    ok("check.remote_console_core_seen", (chk.get("console") or {}).get("version") == console_ver and (chk.get("core") or {}).get("version") == core_ver, {"console": chk.get("console"), "core": (chk.get("core") or {}).get("version")})
    url = f"http://127.0.0.1:{console_port}/?t={token}"
    env = os.environ.copy(); env["ACUMEN_CORE_EXE_PATH"] = str(old_bin)
    logf = open(WORK / "serve.log", "wb")
    proc = subprocess.Popen([str(ac2), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=logf, stderr=subprocess.STDOUT)
    try:
        ok("host.started", bool(wait_until(lambda: Path(root / "state/console-url.txt").exists() and http(url)[0] == 200, 15)))
        st = http(url.replace("/?t=", "/api/state?t="))[1]
        ok("state.remote_info_exposed", (st.get("update_remote", {}).get("console") or {}).get("version") == console_ver and (st.get("update_remote", {}).get("core") or {}).get("version") == core_ver)
        app_file = repo / "console" / console_ver / "app.js"
        good_app = app_file.read_bytes(); app_file.write_bytes(good_app + b"\n// tamper")
        code, r = http(url.replace("/?t=", "/api/update/console?t="), {})
        ok("console.tamper_rejected", code == 400 and "哈希" in str(r), (code, str(r)[:120]))
        ok("console.tamper_keeps_old", not (root / "resources/console").exists())
        run([ac2, "repo", "publish-console", "--dir", repo, "--assets", assets, "--version", console_ver])
        code, r = http(url.replace("/?t=", "/api/update/console?t="), {})
        ok("console.hot_update_applied", code == 200 and r.get("report", {}).get("updated") is True and r.get("report", {}).get("version") == console_ver, r)
        bundle = json.loads((root / "resources/console/bundle.json").read_text(encoding="utf-8"))
        ok("console.installed_signed_version", bundle.get("version") == console_ver and (root / "resources/console/index.html").exists())
        st = http(url.replace("/?t=", "/api/state?t="))[1]
        ok("console.state_version_updated", st.get("console_version") == console_ver, st.get("console_version"))
        code, page = http(url)
        ok("console.served_new_assets", code == 200 and "console.css" in page and "i-logo" in page, len(page))
        core_gz = next((repo / "core" / core_ver).glob("*.gz"))
        good_gz = core_gz.read_bytes(); core_gz.write_bytes(good_gz + b"x")
        code, r = http(url.replace("/?t=", "/api/update/core?t="), {})
        ok("core.tamper_rejected_and_exe_kept", code == 400 and old_bin.read_bytes() == old_bytes, (code, str(r)[:120]))
        run([ac2, "repo", "publish-core", "--dir", repo, "--binary", new_src, "--version", core_ver, "--notes", "ui test"])
        code, r = http(url.replace("/?t=", "/api/update/core?t="), {})
        rep = (r or {}).get("report", {})
        ok("core.update_staged_verified", code == 200 and rep.get("updated") is True and rep.get("version") == core_ver and rep.get("restart_required") is True, r)
        ok("core.exe_replaced_and_prev_kept", old_bin.read_bytes() == new_bytes and (old_bin.parent / "acumen.prev").read_bytes() == old_bytes and bool(os.stat(old_bin).st_mode & 0o111))
        pending = json.loads((root / "state/core-update.json").read_text(encoding="utf-8"))
        ok("core.pending_recorded", pending.get("status") == "pending" and pending.get("to_version") == core_ver and pending.get("previous_exe", "").endswith("acumen.prev"))
        st = http(url.replace("/?t=", "/api/state?t="))[1]
        ok("core.state_exposes_pending", (st.get("core_update") or {}).get("status") == "pending" and st.get("core_rollback_available") is True)
        code, r = http(url.replace("/?t=", "/api/update/core/rollback?t="), {})
        ok("core.manual_rollback", code == 200 and r.get("report", {}).get("rolled_back") is True and old_bin.read_bytes() == old_bytes, r)
        pending = json.loads((root / "state/core-update.json").read_text(encoding="utf-8"))
        ok("core.manual_rollback_recorded", pending.get("status") == "rolled_back", pending.get("status"))
    finally:
        stop(proc, logf)
    cargo = (ROOT / "crates/host/Cargo.toml").read_text(encoding="utf-8")
    mm = re.search(r'(?m)^version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"', cargo)
    cur_ver = mm.group(1) if mm else "3.15.0"
    prev_file = old_bin.parent / "acumen.prev"
    base_pending = {"status": "pending", "from_version": "3.0.0", "to_version": cur_ver, "previous_exe": str(prev_file), "installed_at": int(time.time()), "starts": 0, "healthy_at": None, "error": ""}
    (root / "state/core-update.json").write_text(json.dumps(base_pending), encoding="utf-8")
    old_bin.write_bytes(new_bytes)
    env2 = os.environ.copy(); env2["ACUMEN_CORE_EXE_PATH"] = str(old_bin); env2["ACUMEN_CORE_HEALTH_SECS"] = "1"
    logf2 = open(WORK / "serve-health.log", "wb")
    proc2 = subprocess.Popen([str(ac2), "serve", "--root", str(root)], cwd=ROOT, env=env2, stdout=logf2, stderr=subprocess.STDOUT)
    try:
        ok("health.host_started", bool(wait_until(lambda: http(url)[0] == 200, 15)))
        healthy = wait_until(lambda: json.loads((root / "state/core-update.json").read_text(encoding="utf-8")).get("status") == "healthy", 8)
        st_doc = wait_until(lambda: (lambda d: d if (d.get("core") or {}).get("status") == "healthy" else None)(json.loads((root / "state/update-status.json").read_text(encoding="utf-8"))), 6) or {}
        pend = json.loads((root / "state/core-update.json").read_text(encoding="utf-8"))
        ok("health.marked_healthy", bool(healthy) and pend.get("starts") == 1 and pend.get("healthy_at") and (st_doc.get("core") or {}).get("status") == "healthy", pend)
    finally:
        stop(proc2, logf2)
    bad_pending = dict(base_pending); bad_pending["starts"] = 1; bad_pending["status"] = "pending"
    (root / "state/core-update.json").write_text(json.dumps(bad_pending), encoding="utf-8")
    old_bin.write_bytes(new_bytes)
    logf3 = open(WORK / "serve-rollback.log", "wb")
    proc3 = subprocess.Popen([str(ac2), "serve", "--root", str(root)], cwd=ROOT, env=env2, stdout=logf3, stderr=subprocess.STDOUT)
    try:
        exited = wait_until(lambda: proc3.poll() is not None, 10)
        pend = json.loads((root / "state/core-update.json").read_text(encoding="utf-8"))
        st_doc = json.loads((root / "state/update-status.json").read_text(encoding="utf-8"))
        ok("health.auto_rollback_on_second_unhealthy_start", bool(exited) and pend.get("status") == "rolled_back" and old_bin.read_bytes() == old_bytes and (st_doc.get("core") or {}).get("status") == "rolled_back", {"exit": proc3.poll(), "status": pend.get("status"), "restored": old_bin.read_bytes() == old_bytes})
    finally:
        stop(proc3, logf3)
    (ROOT / "docs/update-assets-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2) + chr(10), encoding="utf-8")


if __name__ == "__main__":
    main()
