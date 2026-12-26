#!/usr/bin/env python3
"""Rust SDK 生成独立插件项目 + dev --dir 保存热更到正确回复（失败保留旧版、仅清单改动零编译）。"""
import json, os, shutil, signal, socket, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-sdk-dev"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def http_json(url, body=None, timeout=5):
    data = json.dumps(body).encode() if body is not None else None
    headers = {"content-type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method="POST" if data is not None else "GET")
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode())


def clean_env():
    env = os.environ.copy()
    for key in ("CARGO_TARGET_DIR", "RUSTC_WRAPPER", "SCCACHE_DIR"):
        env.pop(key, None)
    return env


def wait_until(fn, timeout=20.0, interval=0.05):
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
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen", "acumen-mock-satori"]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}")
    project = WORK / "hello"
    p = subprocess.run([str(BIN / "acumen"), "new-plugin", "hello", "--dir", str(project)], cwd=ROOT, capture_output=True, text=True)
    ok("sdk.scaffold_generated", p.returncode == 0 and (project / "Cargo.toml").exists() and (project / "manifest.json").exists() and (project / "src/main.rs").exists(), p.stderr[-200:])
    manifest = json.loads((project / "manifest.json").read_text())
    ok("sdk.scaffold_manifest_platform", manifest["features"] == ["hello"] and manifest["platform"]["os"] in ("android", "linux", "windows", "macos"), manifest["platform"])
    # 首次独立构建
    t0 = time.time()
    b = subprocess.run(["cargo", "build"], cwd=project, env=clean_env(), capture_output=True, text=True, timeout=300)
    cold_s = time.time() - t0
    ok("sdk.standalone_build", b.returncode == 0 and any((project / "target/debug").glob("acumen-hello*")), b.stderr[-300:])
    port = free_port()
    dev_root = PREFIX / "tmp" / "acumen2-dev-hello"
    shutil.rmtree(dev_root, ignore_errors=True)
    log_path = WORK / "dev.log"
    log = open(log_path, "wb")
    dev = subprocess.Popen([str(BIN / "acumen"), "dev", "hello", "--dir", str(project), "--port", str(port)], cwd=ROOT, env=clean_env(), stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    try:
        assert wait_until(lambda: "connected to mock" in log_path.read_text(errors="replace"), 30), log_path.read_text(errors="replace")[-800:]
        send = lambda text: http_json(f"http://127.0.0.1:{port}/mock/event", {"group_id": "g1", "channel_id": "g1", "user_id": "u1", "text": text})
        outbox = lambda: [m.get("content", "") for m in http_json(f"http://127.0.0.1:{port}/mock/outbox?channel_id=g1").get("outbox", [])]
        send("!hello FIRST")
        ok("sdk.dev_initial_reply", bool(wait_until(lambda: "FIRST" in outbox(), 12)), outbox())
        # 修改源码：模拟保存
        src = project / "src/main.rs"
        code = src.read_text()
        code2 = code.replace("ctx.send_text(args).await", 'ctx.send_text(&format!("V2:{}", args)).await')
        t_save = time.time()
        src.write_text(code2)
        # 等 dev 完成构建换载（LIVE in 日志），再发送到正确新回复
        wait_until(lambda: log_path.read_text(errors="replace").count("[dev] build OK") >= 1, 15)
        wait_until(lambda: log_path.read_text(errors="replace").count("LIVE in") >= 1, 10)
        send("!hello SAVE2")
        ok("sdk.dev_hot_reload_reply", bool(wait_until(lambda: "V2:SAVE2" in outbox(), 12)), outbox())
        save_to_reply_ms = round((time.time() - t_save) * 1000, 1)
        # 等待日志确认 LIVE
        wait_until(lambda: "[dev] " in log_path.read_text(errors="replace") and "LIVE in" in log_path.read_text(errors="replace"), 5)
        log_text = log_path.read_text(errors="replace")
        # 编译失败保留旧版
        src.write_text(code2 + "\nthis is not valid rust ;;\n")
        ok("sdk.dev_build_failure_logged", bool(wait_until(lambda: "build FAILED" in log_path.read_text(errors="replace"), 15)), log_path.read_text(errors="replace")[-500:])
        send("!hello STILL")
        ok("sdk.dev_failure_keeps_old_version", bool(wait_until(lambda: "V2:STILL" in outbox(), 8)), outbox())
        src.write_text(code2)
        wait_until(lambda: log_path.read_text(errors="replace").count("LIVE in") >= 2, 15)
        # 仅改清单：零 Rust 编译
        mf = project / "manifest.json"
        m = json.loads(mf.read_text()); m["display_name"] = "hello-renamed"
        mf.write_text(json.dumps(m, ensure_ascii=False, indent=2))
        ok("sdk.dev_manifest_only_no_compile", bool(wait_until(lambda: "manifest/help/config changed only — 0 rust compiles" in log_path.read_text(errors="replace"), 8)), log_path.read_text(errors="replace")[-600:])
        send("!hello AFTERMF")
        ok("sdk.dev_manifest_change_reply", bool(wait_until(lambda: "V2:AFTERMF" in outbox(), 8)), outbox())
        doc = {"cold_build_s": round(cold_s, 2), "save_to_reply_ms": save_to_reply_ms, "results": RESULTS}
    finally:
        try:
            os.killpg(os.getpgid(dev.pid), signal.SIGINT)
        except Exception:
            try: dev.terminate()
            except Exception: pass
        try: dev.wait(timeout=6)
        except Exception:
            try: os.killpg(os.getpgid(dev.pid), signal.SIGKILL)
            except Exception: pass
        log.close()
        shutil.rmtree(dev_root, ignore_errors=True)
        (ROOT / "docs/sdk-dev-results.json").write_text(json.dumps(doc if 'doc' in locals() else {"results": RESULTS}, ensure_ascii=False, indent=2))
    print("WROTE docs/sdk-dev-results.json")


if __name__ == "__main__":
    main()
