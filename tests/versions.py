#!/usr/bin/env python3
"""Plugin independent semantic versioning: epoch rebase, per-plugin TUF update, hot swap without host restart, rollback."""
import json, os, shutil, signal, socket, subprocess, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-versions"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:800]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:400]) if detail and not cond else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail)[:600])


def run(cmd, cwd=ROOT, env=None, timeout=300):
    return subprocess.run([str(x) for x in cmd], cwd=cwd, env=env, capture_output=True, text=True, timeout=timeout)


def clean_env():
    env = os.environ.copy()
    for key in ("CARGO_TARGET_DIR", "RUSTC_WRAPPER", "SCCACHE_DIR"):
        env.pop(key, None)
    return env


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, timeout=10):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode())


def wait_until(fn, timeout=20.0, interval=0.05):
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


def ac2(*args):
    p = run([BIN / "acumen", *args])
    if p.returncode != 0:
        raise AssertionError(f"acumen2 {args} failed: {p.stderr[-600:]} {p.stdout[-400:]}")
    return p.stdout


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    project = WORK / "hello"
    p = run([BIN / "acumen", "new-plugin", "hello", "--dir", project])
    assert p.returncode == 0, p.stderr[-500:]
    mf_path = project / "manifest.json"
    mf = json.loads(mf_path.read_text(encoding="utf-8"))
    mf["version"] = "3.4.0"; mf["version_epoch"] = 0
    mf_path.write_text(json.dumps(mf, ensure_ascii=False, indent=2), encoding="utf-8")
    b = run(["cargo", "build"], cwd=project, env=clean_env())
    ok("versions.fixture_build_initial", b.returncode == 0, b.stderr[-400:])
    exe = project / "target/debug/acumen-hello"
    pkg_old = WORK / "hello-3.4.0.apkg"
    ac2("pack", "--manifest", mf_path, "--binary", exe, "--out", pkg_old)

    # Unrelated plugin stays untouched
    echo_mf = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text(encoding="utf-8"))
    echo_ver = echo_mf["version"]
    echo_pkg = WORK / ("echo-" + echo_ver + ".apkg")
    ac2("pack", "--manifest", ROOT / "crates/plugins/echo/manifest.json", "--binary", BIN / "acumen-echo", "--out", echo_pkg)
    ok("versions.repo_manifests_independent", bool(echo_ver) and echo_mf.get("version_epoch") == 1, echo_mf.get("version_epoch"))

    root = WORK / "root"
    ac2("install", pkg_old, "--root", root)
    ac2("install", echo_pkg, "--root", root)
    qq_port, console_port = free_port(), free_port()
    log = open(WORK / "host.log", "wb")
    mock = subprocess.Popen([str(BIN / "acumen-mock-satori"), "--listen", f"127.0.0.1:{qq_port}", "--token", "devtoken",
                             "--self-id", "bot-qq", "--platform", "red", "--adapter", "satori-qq"], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT)
    cfg = root / "config.toml"
    cfg.write_text(
        'command_prefix = ["!"]\n\n'
        f'[[bots]]\nid = "qq"\nenabled = true\nprotocol = "satori"\nurl = "http://127.0.0.1:{qq_port}"\ntoken = "devtoken"\n\n'
        f'[console]\nenabled = true\nport = {console_port}\n', encoding="utf-8")
    env = os.environ.copy(); env["ACUMEN_IDLE_TTL_MS"] = "180000"
    host = subprocess.Popen([str(BIN / "acumen"), "serve", "--root", root], cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT)
    try:
        assert wait_until(lambda: (root / "state/console-token").exists() and len((root / "state/console-token").read_text().strip()) > 8, 20), "console not ready"
        token = (root / "state/console-token").read_text().strip()
        state = lambda: http_json(f"http://127.0.0.1:{console_port}/api/state?t={token}")
        assert wait_until(lambda: state().get("satori", {}).get("connections") and all(c.get("events_live") for c in state()["satori"]["connections"]), 20), "satori not live"
        workers = lambda: {w.get("feature"): w for w in state().get("workers", [])}
        host_pid = host.pid
        send = lambda text: http_json(f"http://127.0.0.1:{qq_port}/mock/event", {"group_id": "g1", "channel_id": "g1", "user_id": "u1", "text": text})
        outbox = lambda: http_json(f"http://127.0.0.1:{qq_port}/mock/outbox?channel_id=g1").get("outbox", [])
        send("!hello ONE")
        send("!echo WARM")
        assert wait_until(lambda: workers().get("hello", {}).get("version") == "3.4.0" and workers().get("echo", {}).get("version") == echo_ver, 15), workers()
        ok("versions.initial_reply", bool(wait_until(lambda: any("ONE" in m.get("content", "") and "E1" not in m.get("content", "") for m in outbox()), 10)), outbox())
        echo_pid = workers().get("echo", {}).get("pid")

        # Rebase version line: 3.4.0 epoch 0 -> 1.0.0 epoch 1 (lower semver, higher epoch)
        mf["version"] = "1.0.0"; mf["version_epoch"] = 1
        mf_path.write_text(json.dumps(mf, ensure_ascii=False, indent=2), encoding="utf-8")
        src_path = project / "src/main.rs"
        src = src_path.read_text(encoding="utf-8")
        src2 = src.replace("ctx.send_text(args).await", 'ctx.send_text(&format!("E1:{args}")).await')
        assert src2 != src
        src_path.write_text(src2, encoding="utf-8")
        b = run(["cargo", "build"], cwd=project, env=clean_env())
        ok("versions.fixture_build_rebased", b.returncode == 0, b.stderr[-400:])
        pkg_new = WORK / "hello-1.0.0.apkg"
        ac2("pack", "--manifest", mf_path, "--binary", exe, "--out", pkg_new)
        repo = WORK / "repo"
        ac2("repo", "init", "--dir", repo)
        rep = json.loads(ac2("repo", "publish", "--dir", repo, pkg_new))
        ok("versions.repo_target_epoch_filename", rep["packages"][0]["version_epoch"] == 1 and "-e1-" in rep["packages"][0]["filename"], rep)
        ac2("update", "settings", "--root", root, "--repo", repo.as_uri())
        ac2("update", "check", "--root", root)
        rep_apply = json.loads(ac2("update", "apply", "--root", root, "--id", "hello"))
        report = rep_apply.get("report", rep_apply)
        ok("versions.epoch_rebase_updates_without_major_flag", len(report.get("applied", [])) == 1 and report["applied"][0]["version"] == "1.0.0", report)
        ok("versions.host_pid_unchanged", host.poll() is None and host.pid == host_pid, host.pid)
        ok("versions.worker_hot_swapped", bool(wait_until(lambda: workers().get("hello", {}).get("version") == "1.0.0", 15)), workers())
        ok("versions.unrelated_plugin_untouched", workers().get("echo", {}).get("version") == echo_ver and workers().get("echo", {}).get("pid") == echo_pid, workers().get("echo"))
        send("!hello TWO")
        ok("versions.rebased_reply_without_restart", bool(wait_until(lambda: any("E1:TWO" in m.get("content", "") for m in outbox()), 10)), outbox())
        lst = json.loads(ac2("list", "--root", root))
        row = next(x for x in lst["packages"] if x["id"] == "hello")
        ok("versions.state_records_epoch", row.get("version_epoch") == 1 and row["version"] == "1.0.0", row)
        # Rollback hot-swaps back to 3.4.0 while host keeps running
        ac2("rollback", "hello", "--root", root)
        ok("versions.rollback_hot_swapped", bool(wait_until(lambda: workers().get("hello", {}).get("version") == "3.4.0", 15)), workers())
        send("!hello THREE")
        ok("versions.rollback_reply_live", bool(wait_until(lambda: any("THREE" in m.get("content", "") and "E1" not in m.get("content", "") for m in outbox()), 10)), outbox())
        ok("versions.final_host_still_running", host.poll() is None, host.poll())
    finally:
        for proc in (host, mock):
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
                try:
                    proc.wait(timeout=6)
                except Exception:
                    proc.kill(); proc.wait()
        log.close()
    (ROOT / "docs/versions-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2))
    print("OK %d/%d" % (len(RESULTS), len(RESULTS)))


if __name__ == "__main__":
    main()
