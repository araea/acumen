#!/usr/bin/env python3
"""3.13.0 Web UI 工作台与编辑体验验收：真实 Chromium 交互/手势/PWA/多视口 + 统一分类 + 更新功能。"""
import json, os, platform as pf, shutil, socket, sqlite3, subprocess, sys, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-redesign"
RESULTS = []

CANON = {
    "ai_news": "feed", "ambient": "chat", "anti_recall": "group", "autoreply": "group",
    "channel_info": "system", "echo": "system", "essence": "group", "gif": "media",
    "gles": "system", "group_title": "group", "help": "system", "image_split": "media",
    "keyword_guard": "group", "live_remind": "feed", "lurker": "group", "markdown": "media",
    "media": "media", "oai": "ai", "qr_scan": "media", "recall": "chat", "repeater": "chat",
    "song": "chat", "stats": "group", "sticker": "chat", "video_parse": "media",
    "webshot": "media", "welcome": "group", "wordcloud": "media",
}
PLUGINS = [
    ("echo", "crates/plugins/echo/manifest.json", "acumen-echo"),
    ("help", "crates/plugins/help/manifest.json", "acumen-help"),
    ("ambient", "crates/plugins/ambient/manifest.json", "acumen-ambient"),
    ("oai", "crates/plugins/oai/manifest.json", "acumen-oai"),
    ("welcome", "crates/plugins/welcome/manifest.json", "acumen-welcome"),
    ("ai_news", "crates/plugins/ai-news/manifest.json", "acumen-ai-news"),
    ("sticker", "crates/plugins/sticker/manifest.json", "acumen-sticker"),
    ("media", "crates/plugins/media/manifest.json", "acumen-media"),
    ("repeater", "crates/plugins/repeater/manifest.json", "acumen-repeater"),
    ("song", "crates/plugins/song/manifest.json", "acumen-song"),
]
INSTALL = [p[0] for p in PLUGINS if p[0] != "song"]


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)[:1200]})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)[:400]) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))


def free_port():
    s = socket.socket(); s.bind(("127.0.0.1", 0)); p = s.getsockname()[1]; s.close(); return p


def wait_until(fn, timeout=20.0, interval=0.1):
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


def run(cmd, expect=0):
    p = subprocess.run([str(c) for c in cmd], cwd=ROOT, capture_output=True, text=True, timeout=180)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"cmd failed {p.returncode}: {cmd}\n{p.stdout[-800:]}\n{p.stderr[-1200:]}")
    return p


def platform_block():
    termux = bool(os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""))
    if termux:
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    arch = "x86_64" if pf.machine().lower() in ("x86_64", "amd64") else "aarch64"
    return {"os": "linux", "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    ac2 = BIN / "acumen"
    for name in ["acumen"] + [p[2] for p in PLUGINS]:
        if not (BIN / name).exists():
            raise SystemExit(f"missing {BIN / name}; build workspace first")
    # 1. 全量 28 个 manifest 分类口径一致
    bad = []
    for i, sec in CANON.items():
        mpath = next((ROOT / "crates/plugins").glob(f"*/manifest.json"))
        found = None
        for mf in (ROOT / "crates/plugins").glob("*/manifest.json"):
            m = json.loads(mf.read_text(encoding="utf-8"))
            if m.get("id") == i:
                found = m; break
        if not found or found.get("section") != sec:
            bad.append((i, found.get("section") if found else None, sec))
    ok("manifest.all_28_sections_canonical", not bad, bad)
    # 2. 打包 10 个代表插件（覆盖 6 类任务场景）+ 一个可更新版本
    plat = platform_block()
    pkgs = WORK / "pkgs"; pkgs.mkdir()
    pub = []
    for feature, mrel, binary in PLUGINS:
        m = json.loads((ROOT / mrel).read_text(encoding="utf-8"))
        m["platform"] = plat
        mp = WORK / f"{feature}.manifest.json"; mp.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
        out = pkgs / f"{feature}.apkg"
        run([ac2, "pack", "--manifest", mp, "--binary", BIN / binary, "--entry", m["entry"], "--out", out])
        pub.append(out)
    m = json.loads((ROOT / "crates/plugins/repeater/manifest.json").read_text(encoding="utf-8"))
    m["platform"] = plat; m["version"] = "9.9.9"
    mp = WORK / "repeater-new.manifest.json"; mp.write_text(json.dumps(m, ensure_ascii=False), encoding="utf-8")
    out_new = pkgs / "repeater-9.9.9.apkg"
    run([ac2, "pack", "--manifest", mp, "--binary", BIN / "acumen-repeater", "--entry", m["entry"], "--out", out_new])
    pub.append(out_new)
    repo = WORK / "repo"
    run([ac2, "repo", "init", "--dir", repo])
    run([ac2, "repo", "publish", "--dir", repo] + pub)
    root = WORK / "root"; root.mkdir()
    run([ac2, "init", "--root", root])
    for feature in INSTALL:
        run([ac2, "install", pkgs / f"{feature}.apkg", "--root", root])
    # 3. 配置联系控制台 dev_assets + 本地 TUF 源 + 自动更新默认开
    console_port = free_port(); token = "redesigntoken0123456789"
    cfg_path = root / "config.toml"
    cfg = cfg_path.read_text(encoding="utf-8")
    cfg = cfg.replace("port = 7802\ntoken = \"\"", f"port = {console_port}\ntoken = {json.dumps(token)}\ndev_assets = {json.dumps(str(ROOT / 'res/console'))}")
    cfg = cfg.replace("repositories = []", f"repositories = [{json.dumps(repo.as_uri())}]", 1)
    assert "auto = true" in cfg
    cfg_path.write_text(cfg, encoding="utf-8")
    env = os.environ.copy()
    env["ACUMEN_REPO"] = repo.as_uri()
    run([ac2, "update", "check", "--root", root])
    logf = open(WORK / "serve.log", "wb")
    proc = subprocess.Popen([str(ac2), "serve", "--root", str(root)], cwd=ROOT, env=env, stdout=logf, stderr=subprocess.STDOUT)
    try:
        url = f"http://127.0.0.1:{console_port}/?t={token}"
        ready = wait_until(lambda: Path(root / "state/console-url.txt").exists() and urllib.request.urlopen(url, timeout=3).status == 200, 20)
        ok("host.started", bool(ready), console_port)
        db_path = root / "data/acumen.db"
        ok("host.db_ready", bool(wait_until(lambda: db_path.exists(), 10)))
        # 失败回执两条（给恢复页概览排版、人话解释与操作）
        con = sqlite3.connect(str(db_path)); now_i = int(time.time())
        for rid, detail, text in [
            ("rd-a", 'message.create HTTP 503: {"code":"session_stabilizing"}', "刚才那条提醒没有送达"),
            ("rd-b", 'message.create HTTP 400: {"code":"media_unresolved"}', "一张没有上传成功的配图"),
        ]:
            con.execute("INSERT OR REPLACE INTO receipts(receipt_id,op_id,idem_key,plugin_id,feature,generation,channel_id,group_id,login_id,platform,self_id,actor,call_chain,status,message_ids,detail,text,reply_to,sent_after_ms,created_at,updated_at,reconcile_attempts,next_reconcile,resolved_at,dismissed_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                        (rid, "", "", "echo", "echo", 1, "10001", "10001", "mock", "red", "bot-1", "{}", "[]", "failed", "[]", detail, text, "", 0, now_i, now_i, 0, 0, now_i * 1000, 0))
        con.commit(); con.close()
        # 4. 真实 Chromium 全量 UI 重构验收
        out_json = ROOT / "docs/redesign-ui-results.json"
        out_dir = ROOT / "docs/screenshots"
        if out_json.exists(): out_json.unlink()
        node = shutil.which("node") or "node"
        p = subprocess.run([node, str(ROOT / "scripts/ui_redesign_e2e.mjs"), url, str(out_json), str(out_dir)], capture_output=True, text=True, timeout=420, env=env)
        ui = json.loads(out_json.read_text(encoding="utf-8")) if out_json.exists() else {"ok": False, "results": {}}
        failed = [k for k, v in ui.get("results", {}).items() if not v.get("ok")]
        ok("ui.redesign_e2e", p.returncode == 0 and ui.get("ok") and not failed, {"count": len(ui.get("results", {})), "failed": failed, "tail": (p.stdout or "")[-500:] if p.returncode else ""})
        # 5. 接口状态核对：自动更新默认开、远程控制台/核心探测为空但不报错
        state = json.loads(urllib.request.urlopen(url.replace("/?t=", "/api/state?t="), timeout=5).read().decode())
        ok("state.auto_default_on", state.get("update", {}).get("auto") is True, state.get("update", {}).get("auto"))
        ok("state.remote_assets_checked", (state.get("update_remote") or {}).get("checked_at", 0) > 0 and state.get("update_remote", {}).get("console", "x") is None, state.get("update_remote"))
        # 恢复页失败概览真实数据
        rec_html = Path(out_json).read_text(encoding="utf-8")
        rres = ui.get("results", {})
        ok("recovery.real_failed_banner_layout", rres.get("recovery.action_in_overview_header", {}).get("ok") and rres.get("recovery.action_scrolls_to_failures", {}).get("ok"), rres.get("recovery.action_in_overview_header", {}).get("detail"))
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=8)
        except Exception:
            proc.kill()
        logf.close()
    (ROOT / "docs/redesign-results.json").write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
