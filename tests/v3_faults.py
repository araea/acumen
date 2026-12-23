#!/usr/bin/env python3
"""批量安装、包完整性/签名/平台拒绝、更新中断保护的故障演练。"""
import json, os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PREFIX = Path(os.environ.get("PREFIX", "/data/data/com.termux/files/usr"))
BIN = Path(os.environ.get("ACUMEN_BIN_DIR", str(ROOT / "target/debug")))
WORK = PREFIX / "tmp" / "ac3-faults"
RESULTS = []


def ok(name, cond, detail=""):
    RESULTS.append({"name": name, "ok": bool(cond), "detail": str(detail)})
    print(("PASS " if cond else "FAIL ") + name + ((" :: " + str(detail)) if detail else ""), flush=True)
    if not cond:
        raise AssertionError(name + " " + str(detail))



def host_platform():
    import platform
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return {"os": "android", "arch": "aarch64", "abi": "termux", "min_api": 24, "page_sizes": [4096, 16384], "dynamic_libs": ["libc.so", "libm.so", "libdl.so"]}
    sysname = platform.system().lower()
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return {"os": os_name, "arch": arch, "abi": "native", "min_api": 0, "page_sizes": [4096], "dynamic_libs": []}


def staged_manifest(src, dest):
    m = json.loads(Path(src).read_text(encoding="utf-8"))
    m["platform"] = host_platform()
    if m["platform"]["os"] == "windows" and not m.get("entry", "").endswith(".exe"):
        m["entry"] = m.get("entry", "") + ".exe"
    Path(dest).write_text(json.dumps(m, ensure_ascii=False, indent=2), encoding="utf-8")
    return Path(dest)

def ac2(*args, expect=0, env=None, timeout=120):
    merged = os.environ.copy()
    if env: merged.update(env)
    p = subprocess.run([str(BIN / "acumen2"), *map(str, args)], cwd=ROOT, env=merged, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=timeout)
    if expect is not None and p.returncode != expect:
        raise AssertionError(f"acumen2 {' '.join(map(str,args))} rc={p.returncode}\n{p.stdout[-500:]}\n{p.stderr[-800:]}")
    return p


def manifest_for(pid, version="3.0.0", base_rel="crates/plugins/echo/manifest.json"):
    m = json.loads((ROOT / base_rel).read_text(encoding="utf-8"))
    m["id"] = pid
    m["version"] = version
    m["display_name"] = pid
    m["summary"] = "故障演练探针"
    m["tagline"] = "故障演练"
    m["features"] = [pid]
    m["provides"] = []
    m["uses"] = []
    m["commands"] = []
    m["subscriptions"] = []
    m["permissions"] = ["send_message", "log"]
    m["requires"] = []
    m["config"] = [{"key": "enabled", "label": "启用", "kind": "bool", "default": True, "description": "启用"}]
    m["panels"] = []
    m["resources"] = []
    return m


def pack(pid, out_dir, version="3.0.0", env=None, binary=None, base_rel="crates/plugins/echo/manifest.json"):
    out_dir.mkdir(parents=True, exist_ok=True)
    mf = out_dir / f"{pid}.json"
    manifest = manifest_for(pid, version, base_rel)
    manifest["platform"] = host_platform()
    mf.write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
    pkg = out_dir / f"{pid}.apkg"
    exe = "acumen-echo" + (".exe" if host_platform()["os"] == "windows" else "")
    ac2("pack", "--manifest", mf, "--binary", binary or (BIN / exe), "--out", pkg, env=env)
    return pkg


class Root:
    def __init__(self, path):
        self.path = Path(path)
        if self.path.exists(): shutil.rmtree(self.path)
        ac2("init", "--root", self.path)

    def install(self, pkg, expect=0, extra=()):
        return ac2("install", pkg, *extra, "--root", self.path, expect=expect)

    def list(self):
        return json.loads(ac2("list", "--root", self.path).stdout)

    def ids(self):
        return sorted(p["id"] for p in self.list()["packages"])


def main():
    shutil.rmtree(WORK, ignore_errors=True); WORK.mkdir(parents=True)
    for name in ["acumen2", "acumen-echo"]:
        if not (BIN / name).exists(): raise SystemExit(f"missing {BIN / name}; build first")
    pkgs = WORK / "pkgs"; pkgs.mkdir()
    a = pack("batch_a", pkgs); b = pack("batch_b", pkgs); c = pack("batch_c", pkgs)
    root = Root(WORK / "root-batch")
    out = json.loads(ac2("install", "--batch", pkgs, "--root", root.path).stdout)
    ok("batch.install_once", out.get("count") == 3 and out.get("changed") == 3 and out.get("generation") == 3 and root.ids() == ["batch_a", "batch_b", "batch_c"], out)
    out2 = json.loads(ac2("install", "--batch", pkgs, "--root", root.path).stdout)
    ok("batch.idempotent", out2.get("count") == 3 and out2.get("changed") == 0 and out2.get("generation") == 3, out2)
    single = json.loads(root.install(a).stdout)
    ok("single.output_compatible", single.get("id") == "batch_a" and single.get("changed") is False and "version" in single, single)

    # 批量清单文件
    lst = WORK / "list.txt"
    lst.write_text("# comment\n" + "\n".join([str(a), str(b)]) + "\n\n", encoding="utf-8")
    root_list = Root(WORK / "root-list")
    out3 = json.loads(ac2("install", "--batch", lst, "--root", root_list.path).stdout)
    ok("batch.list_file", out3.get("count") == 2 and root_list.ids() == ["batch_a", "batch_b"], out3)

    # 损坏包中途失败：失败前已成功的包必须落盘，坏包不进入状态；修好后可继续。
    bad_dir = WORK / "pkgs-bad"; bad_dir.mkdir()
    pack("run_a", bad_dir)
    bad = pack("run_b", bad_dir)
    data = bytearray(bad.read_bytes()); data[-10] ^= 0xFF; bad.write_bytes(bytes(data))
    pack("run_c", bad_dir)
    root_bad = Root(WORK / "root-bad")
    p = ac2("install", "--batch", bad_dir, "--root", root_bad.path, expect=None)
    ok("batch.corrupt_rejected", p.returncode != 0 and "digest" in (p.stderr or "").lower(), (p.stderr or "")[-160:])
    ok("batch.partial_persisted", root_bad.ids() == ["run_a"], root_bad.ids())
    # 恢复坏包后重跑：run_a 幂等、run_c 补装
    good = pack("run_b", WORK / "fixed"); shutil.copy2(good, bad)
    out4 = json.loads(ac2("install", "--batch", bad_dir, "--root", root_bad.path).stdout)
    ok("batch.resume_after_fix", out4.get("changed") == 2 and root_bad.ids() == ["run_a", "run_b", "run_c"], (out4.get("changed"), root_bad.ids()))

    # 截断与篡改包头
    trunc = WORK / "truncated.apkg"
    raw = a.read_bytes(); trunc.write_bytes(raw[: len(raw) // 2])
    p = root_bad.install(trunc, expect=None)
    ok("package.truncated_rejected", p.returncode != 0 and ("truncated" in p.stderr.lower() or "header" in p.stderr.lower() or "digest" in p.stderr.lower()), p.stderr.strip()[-120:])
    trash = WORK / "trash.apkg"; trash.write_bytes(b"not a package")
    p = root_bad.install(trash, expect=None)
    ok("package.bad_magic_rejected", p.returncode != 0 and "magic" in p.stderr.lower(), p.stderr.strip()[-120:])

    # 不可信签名密钥
    other_keys = WORK / "other-keys"; other_keys.mkdir()
    env_other = {"ACUMEN2_KEYS": str(other_keys)}
    ac2("keygen", env=env_other)
    forged = pack("forged", WORK / "forged", env=env_other)
    p = root_bad.install(forged, expect=None)
    ok("package.untrusted_key_rejected", p.returncode != 0 and ("not trusted" in p.stderr.lower() or "signature" in p.stderr.lower()), p.stderr.strip()[-160:])

    # 更新中断：TUF 目标文件缺失时 apply 失败，旧版本保持完整可用
    upd_root = Root(WORK / "root-update")
    echo_v1 = pack("echo", WORK / "repo-src", version="3.0.0", base_rel="crates/plugins/echo/manifest.json")
    upd_root.install(echo_v1)
    repo = WORK / "repo"; ac2("repo", "init", "--dir", repo)
    rep = json.loads(ac2("repo", "publish", "--dir", repo, echo_v1).stdout)
    echo_v2 = pack("echo", WORK / "repo-src2", version="3.0.1", base_rel="crates/plugins/echo/manifest.json")
    rep2 = json.loads(ac2("repo", "publish", "--dir", repo, echo_v2).stdout)
    ac2("update", "settings", "--root", upd_root.path, "--repo", repo.as_uri())
    ac2("update", "check", "--root", upd_root.path)
    # 删除 3.0.1 的不可变目标文件，模拟发布/下载中断
    target_files = sorted((repo / "targets").glob("*echo-3.0.1*.apkg"))
    ok("update.repo_has_v2_target", len(target_files) == 1, [p.name for p in (repo / "targets").glob("*")])
    target_files[0].unlink()
    p = ac2("update", "apply", "--root", upd_root.path, "--id", "echo", "--accept-major", expect=None)
    lst = upd_root.list()
    rep_fail = json.loads(p.stdout) if p.returncode == 0 else {}
    skipped = rep_fail.get("skipped", [])
    ok("update.interrupted_apply_rejected", p.returncode != 0 or any(s.get("reason") == "download_failed" for s in skipped), (p.stdout[-240:], p.stderr[-160:]))
    ok("update.interrupted_keeps_old", lst["packages"][0]["version"] == "3.0.0" and lst["packages"][0]["id"] == "echo", lst["packages"][0])
    # 恢复目标文件后再次 apply 成功
    shutil.copy2(echo_v2, target_files[0])
    ap = json.loads(ac2("update", "apply", "--root", upd_root.path, "--id", "echo", "--accept-major").stdout)
    lst2 = upd_root.list()
    ok("update.recovered_after_restore", any(x.get("version") == "3.0.1" for x in ap.get("report", ap).get("applied", [])) and lst2["packages"][0]["version"] == "3.0.1", (ap, lst2["packages"][0]))

    out_path = ROOT / "docs/v3/fault-results.json"
    out_path.write_text(json.dumps({"results": RESULTS}, ensure_ascii=False, indent=2), encoding="utf-8")
    print("WROTE", out_path, flush=True)


if __name__ == "__main__":
    main()
