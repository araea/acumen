#!/usr/bin/env python3
"""Neutral target boundary: plugins resolve opaque host handles, then send/upload through host."""
import json, os, shutil, signal, socket, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
HOST = BIN / "acumen"
MOCK = BIN / "acumen-mock-satori"
PROBE = BIN / "acumen-probe"
WORK = PREFIX / "tmp" / "ac4-target-ref"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:600]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:300]) if detail and not cond else ""), flush=True)
    if not cond:
        raise AssertionError(f"{name}: {detail}")


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]; s.close(); return port


def http_json(url, body=None, timeout=10):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as response:
        return json.loads(response.read().decode())


def wait_until(fn, timeout=15.0, interval=0.05):
    end = time.time() + timeout
    while time.time() < end:
        try:
            value = fn()
            if value:
                return value
        except Exception:
            pass
        time.sleep(interval)
    return None


def run(args, timeout=60):
    p = subprocess.run([str(x) for x in args], cwd=ROOT, capture_output=True, text=True, timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"{args}: {p.stderr[-800:]} {p.stdout[-400:]}")
    return p


def manifest():
    base = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text(encoding="utf-8"))
    base.update({
        "id": "probe_target", "version": "1.0.0", "display_name": "目标边界探针",
        "summary": "Opaque target ref probe", "tagline": "opaque target",
        "permissions": ["send_message", "send_file", "broadcast", "log"], "features": ["probe_target"],
        "commands": [
            {"name": "resolve", "aliases": [], "args": "<spec> [kind]", "note": "resolve", "scope": "any", "prefix": True},
            {"name": "send_target", "aliases": [], "args": "<spec> <kind> <text>", "note": "send", "scope": "any", "prefix": True},
            {"name": "upload_target", "aliases": [], "args": "<spec> <kind> <path>", "note": "upload", "scope": "any", "prefix": True},
        ],
        "entry": "bin/acumen-probe", "config_version": 1, "state_schema": 1,
    })
    return base


def main():
    for binary in (HOST, MOCK, PROBE):
        if not binary.is_file():
            raise SystemExit(f"missing {binary}")
    shutil.rmtree(WORK, ignore_errors=True)
    WORK.mkdir(parents=True)
    root = WORK / "inst"
    mf = WORK / "manifest.json"
    mf.write_text(json.dumps(manifest(), ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    pkg = WORK / "probe_target.apkg"
    run([HOST, "pack", "--manifest", mf, "--binary", PROBE, "--out", pkg])
    run([HOST, "init", "--root", root])
    run([HOST, "install", pkg, "--root", root])
    (root / "data/plugins/probe_target/media").mkdir(parents=True, exist_ok=True)
    (root / "data/plugins/probe_target/media/upload.bin").write_bytes(b"probe-media-payload")
    mport, cport = free_port(), free_port()
    (root / "config.toml").write_text(f'''command_prefix = ["!"]

[[bots]]
id = "mock"
enabled = true
protocol = "satori"
url = "http://127.0.0.1:{mport}"
token = "devtoken"

[plugins.probe_target]
enabled = true

[console]
enabled = true
port = {cport}
''', encoding="utf-8")
    mock_log = (WORK / "mock.log").open("wb")
    host_log = (WORK / "host.log").open("wb")
    mock = subprocess.Popen([str(MOCK), "--listen", f"127.0.0.1:{mport}", "--token", "devtoken", "--self-id", "bot-1"], cwd=ROOT, stdout=mock_log, stderr=subprocess.STDOUT, start_new_session=True)
    host = subprocess.Popen([str(HOST), "serve", "--root", str(root)], cwd=ROOT, stdout=host_log, stderr=subprocess.STDOUT, start_new_session=True, env={**os.environ, "ACUMEN_ALLOW_PRIVATE_HTTP": "1"})

    def emit(channel, text):
        http_json(f"http://127.0.0.1:{mport}/mock/event", {"group_id": channel, "channel_id": channel, "user_id": "u1", "text": text})

    def outbox(channel):
        return http_json(f"http://127.0.0.1:{mport}/mock/outbox?channel_id={channel}").get("outbox", [])

    def wait_content(channel, predicate, timeout=15):
        return wait_until(lambda: next((m for m in outbox(channel) if predicate(str(m.get("content", "")))), None), timeout)

    try:
        ok("boot.console_token", bool(wait_until(lambda: (root / "state/console-token").is_file() and (root / "state/console-token").read_text().strip(), 20)))
        ok("boot.mock_identified", bool(wait_until(lambda: http_json(f"http://127.0.0.1:{mport}/mock/state").get("identified") == 1, 20)))

        emit("g-src", "!resolve red:group:g-target group")
        resolved = wait_content("g-src", lambda c: c.startswith('{"ref"'))
        ref = {}
        try:
            ref = json.loads(resolved["content"]) if resolved else {}
        except Exception:
            pass
        handle = str(ref.get("ref", ""))
        ok("target.resolve.opaque_handle", handle.startswith("r1_") and len(handle) <= 128 and ref.get("kind") == "group", ref or resolved)
        ok("target.resolve.no_platform_leak", "red" not in json.dumps(ref) and "bot-1" not in json.dumps(ref) and set(ref) <= {"ref", "kind", "label"}, ref)

        emit("g-src", "!send_target red:group:g-target group HELLO_ROUTE")
        sent = wait_content("g-target", lambda c: c == "HELLO_ROUTE", 15)
        ack = wait_content("g-src", lambda c: c.startswith("TARGET_SENT "), 15)
        ok("message.send.routes_to_resolved_target", bool(sent), outbox("g-target"))
        ok("message.send.returns_host_receipt", bool(ack) and " sent" in ack["content"], ack)

        emit("g-src", "!upload_target red:group:g-target group media/upload.bin")
        uploaded = wait_content("g-src", lambda c: c.startswith("MEDIA_URI internal:red/"), 15)
        ok("media.upload.binds_target_login", bool(uploaded), outbox("g-src")[-4:])

        emit("g-src", "!send_target red:group: group SHOULD_NOT_SEND")
        failed = wait_content("g-src", lambda c: c.startswith("TARGET_ERR "), 15)
        ok("target.resolve.rejects_invalid_spec", bool(failed), outbox("g-src")[-4:])
        ok("target.resolve.invalid_does_not_send", not any(m.get("content") == "SHOULD_NOT_SEND" for m in outbox("")), outbox(""))
    finally:
        for proc in (host, mock):
            if proc.poll() is None:
                proc.send_signal(signal.SIGTERM)
                try:
                    proc.wait(timeout=5)
                except Exception:
                    proc.kill(); proc.wait()
        mock_log.close(); host_log.close()
    (ROOT / "docs/target-ref-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print("OK %d/%d" % (len(RESULTS), len(RESULTS)))


if __name__ == "__main__":
    main()
