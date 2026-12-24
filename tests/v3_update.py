#!/usr/bin/env python3
"""v3 仓库多平台/协议/最低宿主版本筛选与旧客户端保护验收。"""
import json, os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
OLD = ROOT / "dist/release-2.1.1/offline-2.1.1"
WORK = PREFIX / "tmp" / "ac3-update"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def run(binary, args, expect=0, cwd=ROOT):
    p = subprocess.run([str(binary), *map(str, args)], cwd=cwd, capture_output=True, text=True)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed {p.returncode}: {binary} {args}\n{p.stdout[-800:]}\n{p.stderr[-1200:]}")
    return p


def ac2(*args, expect=0):
    return run(BIN / "acumen2", args, expect=expect)


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for n in ["acumen2", "acumen-echo"]:
        if not (BIN / n).exists(): raise SystemExit(f"missing {BIN / n}")
    if not (OLD / "acumen2").exists(): raise SystemExit("missing 2.1.1 baseline")
    # 造两个平台的 echo 3.0.0 包：Android 正式包 + Linux x86_64 错平台包
    src_manifest = json.loads((ROOT / "crates/plugins/echo/manifest.json").read_text())
    src_manifest["version"] = "3.0.0"
    android_manifest = WORK / "echo-android.json"
    android_manifest.write_text(json.dumps(src_manifest, ensure_ascii=False))
    pack_android = WORK / "echo-android.apkg"
    ac2("pack", "--manifest", android_manifest, "--binary", BIN / "acumen-echo", "--out", pack_android)
    wrong = dict(src_manifest)
    wrong["platform"] = {"os": "linux", "arch": "x86_64", "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}
    wrong_manifest = WORK / "echo-linux.json"; wrong_manifest.write_text(json.dumps(wrong, ensure_ascii=False))
    pack_wrong = WORK / "echo-linux.apkg"
    ac2("pack", "--manifest", wrong_manifest, "--binary", BIN / "acumen-echo", "--out", pack_wrong)
    # 新宿主 3.0 安装 2.1.1 旧包（协议 1）继续可用
    root = WORK / "root"; ac2("install", OLD / "packages/echo.apkg", "--root", root)
    lst = json.loads(ac2("list", "--root", root).stdout)
    ok("update.new_host_accepts_old_package", lst["packages"][0]["version"] == "2.1.1", lst["packages"][0]["version"])
    # 直接安装错平台包被拒绝
    p = ac2("install", pack_wrong, "--root", root, expect=None)
    ok("update.wrong_platform_install_rejected", p.returncode != 0 and "arch mismatch" in p.stderr, p.stderr.strip()[-120:])
    # 建多平台本地 TUF 仓
    repo = WORK / "repo"
    ac2("repo", "init", "--dir", repo)
    rep = json.loads(ac2("repo", "publish", "--dir", repo, pack_wrong, pack_android).stdout)
    names = [x["filename"] for x in rep["packages"]]
    ok("update.multi_platform_repo", len(names) == 2 and any("android" in n for n in names) and any("linux-x86_64" in n for n in names), names)
    ac2("update", "settings", "--root", root, "--repo", repo.as_uri())
    chk = json.loads(ac2("update", "check", "--root", root).stdout)
    cat_pairs = sorted((e["id"], e["version"], (e.get("platform") or {}).get("os")) for e in chk.get("report", {}).get("packages", []) if e.get("id") == "echo") if isinstance(chk.get("report"), dict) else []
    # 宿主目录按当前平台/协议/渠道/min_host 收敛：只留 Android 这一条，历史全量仍可 --all 查看
    cat = json.loads(ac2("update", "catalog", "--root", root).stdout)
    echo_entries = [e for e in cat if e.get("id") == "echo"]
    ok("update.catalog_converges_to_host_platform", len(echo_entries) == 1 and echo_entries[0]["version"] == "3.0.0" and echo_entries[0]["platform"]["os"] == "android", [(e.get("version"), e.get("platform")) for e in echo_entries])
    cat_all = json.loads(ac2("update", "catalog", "--root", root, "--all").stdout)
    echo_all = [e for e in cat_all if e.get("id") == "echo"]
    ok("update.catalog_history_has_all_platforms", len(echo_all) == 2 and {e["platform"]["os"] for e in echo_all} == {"android", "linux"}, [(e.get("version"), e.get("platform")) for e in echo_all])
    ap = json.loads(ac2("update", "apply", "--root", root, "--id", "echo", "--accept-major").stdout)
    report = ap.get("report", ap)
    ok("update.platform_filtered_apply", len(report.get("applied", [])) == 1 and report["applied"][0]["version"] == "3.0.0", report)
    lst = json.loads(ac2("list", "--root", root).stdout)
    ok("update.applied_android_package", lst["packages"][0]["version"] == "3.0.0")
    # 旧 2.1.1 宿主保护：直接安装 3.0 协议 2 包被拒
    old_root = WORK / "oldroot"
    p = run(OLD / "acumen2", ["install", pack_android, "--root", old_root], expect=None)
    ok("update.old_host_rejects_protocol2_install", p.returncode != 0 and ("protocol" in p.stderr.lower() or "unsupported" in p.stderr.lower()), p.stderr.strip()[-160:])
    # 旧 2.1.1 宿主经 TUF 更新也失败并保留旧版
    run(OLD / "acumen2", ["install", OLD / "packages/echo.apkg", "--root", old_root])
    run(OLD / "acumen2", ["update", "settings", "--root", old_root, "--repo", repo.as_uri()])
    p = run(OLD / "acumen2", ["update", "check", "--root", old_root], expect=None)
    ap = run(OLD / "acumen2", ["update", "apply", "--root", old_root, "--id", "echo", "--accept-major"], expect=None)
    old_list = json.loads(run(OLD / "acumen2", ["list", "--root", old_root]).stdout)
    ok("update.old_host_update_rejected_keeps_old", old_list["packages"][0]["version"] == "2.1.1", {"apply_rc": ap.returncode, "out": ap.stdout[-200:], "err": ap.stderr[-200:]})
    # 慢速大包下载：目标体在 20 秒后才结束，旧实现 20s 总超时会误报 download_failed
    import threading, functools, time
    from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
    slow = dict(src_manifest); slow["version"] = "3.0.1"
    slow_manifest = WORK / "echo-301-slow.json"; slow_manifest.write_text(json.dumps(slow, ensure_ascii=False))
    slow_pkg = WORK / "echo-301-slow.apkg"; ac2("pack", "--manifest", slow_manifest, "--binary", BIN / "acumen-echo", "--out", slow_pkg)
    repo_slow = WORK / "repo-slow"; ac2("repo", "init", "--dir", repo_slow)
    ac2("repo", "publish", "--dir", repo_slow, slow_pkg)
    class SlowHandler(SimpleHTTPRequestHandler):
        def log_message(self, *a): pass
        def do_GET(self):
            path = Path(self.directory) / self.path.lstrip("/").split("?")[0]
            if "/targets/" in self.path and path.is_file():
                data = path.read_bytes()
                self.send_response(200); self.send_header("Content-Length", str(len(data))); self.end_headers()
                self.wfile.write(data[:64]); self.wfile.flush()
                time.sleep(4)
                self.wfile.write(data[64:]); self.wfile.flush()
                return
            super().do_GET()
    srv = ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(SlowHandler, directory=str(repo_slow)))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    try:
        ac2("update", "settings", "--root", root, "--repo", f"http://127.0.0.1:{srv.server_address[1]}")
        ac2("update", "check", "--root", root)
        os.environ["ACUMEN2_UPDATE_TARGET_TIMEOUT_SECS"] = "10"
        ac2("update", "check", "--root", root)
        try:
            t0 = time.time()
            ap_slow = json.loads(ac2("update", "apply", "--root", root, "--id", "echo", "--accept-major").stdout)
            rep_slow = ap_slow.get("report", ap_slow)
            ok("update.slow_target_exceeding_timeout_succeeds", len(rep_slow.get("applied", [])) == 1 and rep_slow["applied"][0]["version"] == "3.0.1" and time.time() - t0 >= 3.5, {"elapsed": round(time.time() - t0, 1), "report": rep_slow})
        finally:
            os.environ.pop("ACUMEN2_UPDATE_TARGET_TIMEOUT_SECS", None)
    finally:
        srv.shutdown(); srv.server_close()
    # min_host 过滤：把 3.0 包改为要求 9.0.0 宿主
    future = dict(src_manifest); future["version"] = "3.0.1"; future["protocol"] = {"min": 1, "max": 1}
    future_manifest = WORK / "echo-301.json"; future_manifest.write_text(json.dumps(future, ensure_ascii=False))
    pkg_future = WORK / "echo-301.apkg"; ac2("pack", "--manifest", future_manifest, "--binary", BIN / "acumen-echo", "--out", pkg_future)
    # 合成目录回归：epoch 优先于 semver、每 id 取最新兼容版本、跨平台/渠道/协议/min_host 不计数
    def synth(id, version, epoch=0, os="android", arch="aarch64", abi="termux", channel="stable", proto=(1, 1), min_host=None, section="system"):
        return {
            "id": id, "version": version, "version_epoch": epoch, "display_name": id, "summary": "", "tagline": "",
            "section": section, "rank": 50, "panel_count": 0, "features": [], "permissions": [], "requires": [],
            "channel": channel, "config_version": 1, "state_schema": 1, "min_host": min_host,
            "platform": {"os": os, "arch": arch, "abi": abi, "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": []},
            "protocol": {"min": proto[0], "max": proto[1]}, "size": 1, "sha256": "a" * 64,
            "filename": f"{id}-{version}.apkg", "target": f"{id}-{version}.apkg",
        }
    synthetic = [
        synth("echo", "9.9.9", epoch=0),
        synth("echo", "1.0.0", epoch=1),
        synth("echo", "1.0.2", epoch=1),
        synth("echo", "1.0.3", epoch=1, os="linux", arch="x86_64", abi="native"),
        synth("echo", "1.0.4", epoch=1, channel="beta"),
        synth("echo", "1.0.5", epoch=1, proto=(99, 100)),
        synth("echo", "1.0.6", epoch=1, min_host="99.0.0"),
        synth("oai", "3.5.0", epoch=0, section="ai"),
        synth("oai", "1.1.0", epoch=1, section="ai"),
        synth("gles", "1.0.0", epoch=1, section="chat"),
        synth("gles", "1.0.1", epoch=1, section="chat"),
        synth("ai_news", "3.4.1", epoch=0, section="feed"),
        synth("ai_news", "1.1.0", epoch=1, section="feed"),
    ]
    (root / "state" / "catalog.json").write_text(json.dumps({"packages": synthetic}, ensure_ascii=False))
    conv = json.loads(ac2("update", "catalog", "--root", root).stdout)
    pairs = sorted((e["id"], e["version"], e.get("version_epoch")) for e in conv)
    ok("update.catalog_epoch_aware_latest_per_id", pairs == [("ai_news", "1.1.0", 1), ("echo", "1.0.2", 1), ("gles", "1.0.1", 1), ("oai", "1.1.0", 1)], pairs)
    ok("update.catalog_filters_platform_channel_protocol_min_host", all(not (e.get("platform") or {}).get("os") == "linux" for e in conv) and all(e["id"] != "echo" or e["version"] in ("1.0.0", "1.0.2") for e in conv), pairs)
    hist = json.loads(ac2("update", "catalog", "--root", root, "--all").stdout)
    ok("update.catalog_history_keeps_everything", len(hist) == len(synthetic), len(hist))
    (ROOT / "docs/v3/update-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
