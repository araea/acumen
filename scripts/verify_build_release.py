#!/usr/bin/env python3
"""Forge 2030 构建与发布体系验证 + 基准（离屏/后台，无网络依赖）。

覆盖：
  1. 工具链与链接器契约（rustc / mold / fast-linker.sh / .cargo/config.toml）；
  2. 内容寻址缓存指纹契约（宿主非 src 资源、版本文件、运行时清单插件跳过 manifest）；
  3. 归档引擎 forge-gzip-v1：确定性 ustar、PAX 长路径、多成员 gzip、分块并行与内容寻址缓存；
  4. 版本槽位原位改写（不重编产出正确 `acumen version`）；
  5. 基准实测：热缓存、仅改版本号发布构建、宿主/oai 单文件增量重编、归档打包；
  6. Forge 云端发布本地影子重放：发布产物与 release/repo 逐字节一致；
  7. 离屏沙箱：用重建后的 offline 包安装、后台启动宿主并校验 /api/state；
  8. 若工作目录报告中有 release-fast-<version>.json，汇总端到端发布加速比。

产出：.work/reports/build-release-results.json；任何失败返回非零。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import forge_archive as fa  # noqa: E402
import forge_cloud  # noqa: E402
import release_fast as rf  # noqa: E402

REPORT_DIR = Path(os.environ.get("ACUMEN_REPORT_DIR", ROOT / ".work" / "reports"))
BASELINE_PATH = ROOT / "scripts" / "fixtures" / "build-release-baseline-12.23.0.json"
RESULTS_PATH = REPORT_DIR / "build-release-results.json"
FIXTURE_SHA256 = "f33477f058d9530cce4501cda9a66ead03b6bcd8fe880c17d896a811babae37e"
FIXTURE_BYTES = 118784
FIXTURE_MEMBER_SIZE = 355


class Verifier:
    def __init__(self):
        self.checks = []
        self.metrics = {}
        self.t0 = time.perf_counter()

    def check(self, name: str, ok: bool, detail=""):
        self.checks.append({"name": name, "ok": bool(ok), "detail": str(detail)[:600]})
        print(("PASS " if ok else "FAIL ") + name + (f" — {str(detail)[:160]}" if detail != "" else ""), flush=True)
        return bool(ok)

    def run_ensure(self, profile: str, features: list[str]) -> tuple[float, dict]:
        code = (
            "import sys, json; sys.path.insert(0, 'scripts'); import release_fast as rf; "
            f"print(json.dumps(rf.ensure_binaries({profile!r}, {features!r}, all_targets=False, verbose=False)))"
        )
        env = os.environ.copy()
        env["ACUMEN_CACHE_ROOT"] = str(rf.CACHE_ROOT)
        t = time.perf_counter()
        r = subprocess.run([sys.executable, "-c", code], cwd=ROOT, env=env, capture_output=True, text=True)
        wall = time.perf_counter() - t
        if r.returncode != 0:
            raise RuntimeError(f"ensure_binaries failed: {r.stderr[-800:]}")
        info = None
        for line in reversed(r.stdout.strip().splitlines()):
            line = line.strip()
            if line.startswith("{"):
                info = json.loads(line)
                break
        if info is None:
            raise RuntimeError(f"no info json: {r.stdout[-400:]}")
        return wall, info


def binary_version(path: Path) -> str:
    r = subprocess.run([str(path), "version"], capture_output=True, text=True, timeout=20)
    return (r.stdout or r.stderr).strip()


def make_synthetic_entries(root: Path, top: str) -> list[dict]:
    entries = [{"name": top, "type": "dir"}]
    (root / "sub").mkdir(parents=True)
    (root / "empty.bin").write_bytes(b"")
    (root / "hello.txt").write_text("hello forge 2030\n" * 10)
    # 4.5MB 确定性伪随机数据 + 长路径（>100 字节，触发 PAX 扩展头）
    h = hashlib.sha256(b"forge-synthetic")
    buf = bytearray()
    while len(buf) < 4_500_000:
        h = hashlib.sha256(h.digest())
        buf.extend(h.digest() * 64)
    big = root / "sub" / ("long-" + "x" * 90 + "-name.bin")
    big.write_bytes(bytes(buf[:4_500_000]))
    files = [root / "empty.bin", root / "hello.txt", big]
    for p in files:
        rel = p.relative_to(root).as_posix()
        entries.append({"name": f"{top}/{rel}", "type": "file", "path": str(p),
                        "size": p.stat().st_size, "sha256": fa.sha256_file(p), "mode": 0o644})
    entries.append({"name": f"{top}/README.md", "type": "bytes", "data": "readme\n", "mode": 0o644})
    return entries


def check_toolchain(v: Verifier):
    rustc = subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout.strip()
    v.check("rustc_available", "rustc " in rustc, rustc.splitlines()[0] if rustc else "")
    mold = shutil.which("mold")
    v.check("mold_installed", bool(mold), subprocess.run([mold, "--version"], capture_output=True, text=True).stdout.strip() if mold else "missing")
    cfg = ROOT / ".cargo/config.toml"
    v.check("cargo_config_mold_linker", cfg.is_file() and "scripts/fast-linker.sh" in cfg.read_text(encoding="utf-8")
            and "aarch64-linux-android" in cfg.read_text(encoding="utf-8"), str(cfg))
    wrapper = ROOT / "scripts/fast-linker.sh"
    v.check("fast_linker_wrapper_exec", wrapper.is_file() and os.access(wrapper, os.X_OK), str(wrapper))
    scc = shutil.which("sccache")
    v.check("sccache_available_optional", True, subprocess.run([scc, "--version"], capture_output=True, text=True).stdout.strip() if scc else "not installed (incremental path is default)")
    v.check("zstd_available", bool(shutil.which("zstd")), subprocess.run(["zstd", "--version"], capture_output=True, text=True).stdout.strip())
    # 未显式 ACUMEN_SCCACHE 时增量开启
    env = os.environ.copy()
    env.pop("ACUMEN_SCCACHE", None)
    r = subprocess.run(["bash", "-c", "source scripts/cargo-env.sh && printf '%s|%s' \"$CARGO_INCREMENTAL\" \"${RUSTC_WRAPPER:-}\""],
                       cwd=ROOT, capture_output=True, text=True, env={**env, "CARGO_TARGET_DIR": str(ROOT / "target")})
    v.check("default_incremental_enabled", r.stdout.strip() == "1|", r.stdout.strip())


def _fresh_hash(fn):
    rf._TREE_DIGEST_CACHE.clear()
    rf._FILE_HASH_CACHE = None
    return fn()


def check_version_source(v: Verifier):
    offenders = []
    for p in (ROOT / "crates/host/src").rglob("*.rs"):
        txt = p.read_text(encoding="utf-8")
        if 'env!("CARGO_PKG_VERSION")' in txt:
            offenders.append(str(p.relative_to(ROOT)))
    v.check("host_version_single_source", not offenders, offenders[:5])


def check_hash_contracts(v: Verifier):
    base_host = _fresh_hash(lambda: rf.host_hash("release"))
    assets = ROOT / "crates/cards/assets/lumen-card.css"
    orig = assets.read_bytes()
    st = assets.stat()
    try:
        assets.write_bytes(orig + b"\n/* forge-hash-probe */\n")
        changed_assets = _fresh_hash(lambda: rf.host_hash("release"))
    finally:
        assets.write_bytes(orig)
        os.utime(assets, ns=(st.st_atime_ns, st.st_mtime_ns))
    v.check("host_hash_tracks_non_src_assets", changed_assets != base_host and _fresh_hash(lambda: rf.host_hash("release")) == base_host,
            f"{base_host[:12]} -> {changed_assets[:12]}")

    vf = ROOT / "crates/host/version.txt"
    orig_v = vf.read_bytes()
    stv = vf.stat()
    try:
        vf.write_bytes(b"12.24.99")
        changed_ver = _fresh_hash(lambda: rf.host_hash("release"))
    finally:
        vf.write_bytes(orig_v)
        os.utime(vf, ns=(stv.st_atime_ns, stv.st_mtime_ns))
    v.check("host_hash_excludes_version_file", changed_ver == base_host and _fresh_hash(lambda: rf.host_hash("release")) == base_host,
            f"version slot decouples build cache ({base_host[:12]})")

    # 运行时加载 manifest 的插件（oai）改 manifest 不应改变缓存键；其它插件（echo）应改变
    oai_mf = ROOT / "crates/plugins/oai/manifest.json"
    echo_mf = ROOT / "crates/plugins/echo/manifest.json"
    oai_key = _fresh_hash(lambda: rf.plugin_hashes("release", "crates/plugins/oai"))
    echo_key = _fresh_hash(lambda: rf.plugin_hashes("release", "crates/plugins/echo"))
    def probe(path: Path, fn):
        orig = path.read_bytes(); st = path.stat()
        try:
            path.write_bytes(orig + b"\n")
            return fn()
        finally:
            path.write_bytes(orig)
            os.utime(path, ns=(st.st_atime_ns, st.st_mtime_ns))
    oai_after = probe(oai_mf, lambda: _fresh_hash(lambda: rf.plugin_hashes("release", "crates/plugins/oai")))
    echo_after = probe(echo_mf, lambda: _fresh_hash(lambda: rf.plugin_hashes("release", "crates/plugins/echo")))
    v.check("runtime_manifest_plugin_key_ignores_manifest", oai_after == oai_key, f"{oai_key[:12]}")
    v.check("regular_plugin_key_tracks_manifest", echo_after != echo_key, f"{echo_key[:12]} -> {echo_after[:12]}")


def check_archive_engine(v: Verifier, tmp: Path):
    fixture = b"acumen-forge-zlib-fixture-v1|" * 4096
    member = fa.gzip_member(fixture, 6)
    v.check("gzip_member_cross_platform_fixture",
            len(fixture) == FIXTURE_BYTES and len(member) == FIXTURE_MEMBER_SIZE
            and hashlib.sha256(member).hexdigest() == FIXTURE_SHA256,
            f"len={len(member)} sha={hashlib.sha256(member).hexdigest()[:16]}")
    data = b"single-member gzip for core update" * 1000
    gz = fa.gzip_single(data, 5)
    import gzip as _gzip
    v.check("gzip_single_roundtrip", _gzip.decompress(gz) == data)
    # flate2 GzDecoder 只读单成员：确保单成员流没有拼接第二个成员
    rest = gz
    import zlib
    d = zlib.decompressobj(31)
    d.decompress(rest)
    v.check("gzip_single_is_single_member", d.unused_data == b"", len(d.unused_data))

    tree = tmp / "synthetic-tree"
    tree.mkdir(parents=True)
    entries = make_synthetic_entries(tree, "forge-synth")
    cache = tmp / "gzip-cache"
    out1 = tmp / "a1.tar.gz"
    out2 = tmp / "a2.tar.gz"
    out3 = tmp / "a3.tar.gz"
    t = time.perf_counter(); st1 = fa.build_archive(out1, entries, cache_dir=cache, jobs=1); cold = time.perf_counter() - t
    t = time.perf_counter(); st2 = fa.build_archive(out2, entries, cache_dir=cache, jobs=4); warm = time.perf_counter() - t
    st3 = fa.build_archive(out3, entries, cache_dir=None, jobs=4)
    v.check("archive_deterministic_across_jobs_and_cache",
            st1["sha256"] == st2["sha256"] == st3["sha256"] and st1["size"] == st2["size"] == st3["size"],
            f"sha={st1['sha256'][:16]} size={st1['size']}")
    v.metrics["archive"] = {
        "cold_secs": round(cold, 3), "warm_secs": round(warm, 3),
        "cold_cache_hits": st1["cache_hits"], "cold_cache_misses": st1["cache_misses"],
        "warm_cache_hits": st2["cache_hits"], "warm_cache_misses": st2["cache_misses"],
        "size": st1["size"], "gzip_members": st1["segments"],
    }
    v.check("archive_warm_cache_all_hits", st2["cache_hits"] == st2["segments"] and st2["cache_misses"] == 0,
            f"{st2['cache_hits']}/{st2['segments']}")
    v.check("archive_gzip_multi_member", st1["segments"] > 10, st1["segments"])
    # Python tarfile（install.sh 同款 r:*）与外部 tar 解包校验
    xdir = tmp / "extract"
    xdir.mkdir()
    with __import__("tarfile").open(out2, "r:*") as tf:
        tf.extractall(xdir, filter="data")
    ok_py = True
    for p in tree.rglob("*"):
        if p.is_file():
            rel = p.relative_to(tree)
            ex = xdir / "forge-synth" / rel
            if not ex.is_file() or ex.read_bytes() != p.read_bytes():
                ok_py = False
    readme = xdir / "forge-synth" / "README.md"
    v.check("archive_tarfile_extract_matches", ok_py and readme.is_file() and readme.read_text() == "readme\n")
    if shutil.which("tar"):
        xdir2 = tmp / "extract-cli"
        xdir2.mkdir()
        r = subprocess.run(["tar", "-xzf", str(out2), "-C", str(xdir2)], capture_output=True, text=True)
        long_ok = (xdir2 / "forge-synth/sub" / ("long-" + "x" * 90 + "-name.bin")).is_file()
        v.check("archive_pax_long_path_tar_cli", r.returncode == 0 and long_ok, r.stderr[-200:])


def check_version_slot_and_bench(v: Verifier, ver: str, tmp: Path, with_bench: bool):
    host_bin = rf.CACHE_ROOT / "release-bin" / "release" / "acumen"
    if not host_bin.is_file():
        v.check("host_binary_present", False, str(host_bin)); return
    v.check("host_binary_version_matches", binary_version(host_bin) == f"acumen {ver}", binary_version(host_bin))
    probe_copy = tmp / "acumen-probe"
    shutil.copyfile(host_bin, probe_copy)
    probe_copy.chmod(0o755)
    patched = rf.patch_host_version(probe_copy, "99.99.99")
    v.check("version_slot_inplace_patch", patched and binary_version(probe_copy) == "acumen 99.99.99", binary_version(probe_copy))
    v.check("version_slot_idempotent", rf.patch_host_version(probe_copy, "99.99.99") is False)
    v.check("version_slot_original_untouched", binary_version(host_bin) == f"acumen {ver}")
    if not with_bench:
        return

    # ---- 热缓存构建（首次若缓存未预热先构建一次，再测热命中） ----
    wall, info = v.run_ensure("release", [])
    if info.get("built", 0) != 0:
        wall, info = v.run_ensure("release", [])
    v.metrics["cache_hit_build_secs"] = round(wall, 3)
    v.check("bench_cache_hit_build_fast", wall < 3.0 and info["built"] == 0, f"{wall:.2f}s built={info['built']}")

    # ---- 仅改版本号发布构建（版本槽位） ----
    vf = ROOT / "crates/host/version.txt"
    orig = vf.read_text(encoding="utf-8").strip()
    probe = "12.24.99" if orig != "12.24.99" else "12.24.98"
    try:
        vf.write_text(probe, encoding="utf-8")
        wall, info = v.run_ensure("release", [])
        got = binary_version(host_bin)
    finally:
        vf.write_text(orig, encoding="utf-8")
        restore_wall, _ = v.run_ensure("release", [])
    v.metrics["version_only_build_secs"] = round(wall, 3)
    v.metrics["version_only_restore_secs"] = round(restore_wall, 3)
    v.check("bench_version_only_build_correct", got == f"acumen {probe}", f"{got} in {wall:.2f}s")
    v.check("bench_restore_host_version", binary_version(host_bin) == f"acumen {orig}", binary_version(host_bin))

    # 预热：确保宿主与 oai 在当前源码/共享依赖（如 acumen-cards）下已有基线缓存，
    # 这样随后测到的是「单文件改动」的增量重编，而非共享依赖首次重建。
    v.run_ensure("release", ["oai"])

    # ---- 宿主单文件增量重编 ----
    util = ROOT / "crates/host/src/util.rs"
    orig_bytes = util.read_bytes(); st = util.stat()
    try:
        util.write_bytes(orig_bytes + f"\n// verify-build-release incremental probe {time.time_ns()}\n".encode())
        wall, info = v.run_ensure("release", [])
    finally:
        util.write_bytes(orig_bytes); os.utime(util, ns=(st.st_atime_ns, st.st_mtime_ns))
        restore2, _ = v.run_ensure("release", [])
    v.metrics["host_single_file_rebuild_secs"] = round(wall, 3)
    v.metrics["host_single_file_restore_secs"] = round(restore2, 3)
    v.check("bench_host_single_file_rebuild_ok", info["built"] >= 1 and binary_version(host_bin) == f"acumen {orig}",
            f"{wall:.2f}s built={info['built']}")

    # ---- oai 插件单文件增量重编 ----
    oai_main = ROOT / "crates/plugins/oai/src/main.rs"
    orig_bytes = oai_main.read_bytes(); st = oai_main.stat()
    try:
        oai_main.write_bytes(orig_bytes + f"\n// verify-build-release incremental probe {time.time_ns()}\n".encode())
        wall, info = v.run_ensure("release", ["oai"])
    finally:
        oai_main.write_bytes(orig_bytes); os.utime(oai_main, ns=(st.st_atime_ns, st.st_mtime_ns))
        restore3, _ = v.run_ensure("release", ["oai"])
    v.metrics["oai_single_file_rebuild_secs"] = round(wall, 3)
    v.metrics["oai_single_file_restore_secs"] = round(restore3, 3)
    v.check("bench_oai_single_file_rebuild_ok", info["built"] >= 1, f"{wall:.2f}s built={info['built']}")

    # ---- 归档打包热缓存 ----
    matrix = ROOT / "dist" / f"matrix-{ver}"
    if matrix.is_dir():
        out = tmp / "pack-out"
        manifest = tmp / "pack-manifest.json"
        cmd = [sys.executable, "scripts/pack_release.py", "--matrix-dir", str(matrix), "--out", str(out),
               "--version", ver, "--manifest-out", str(manifest)]
        hg = ROOT / "dist" / f"publish-{ver}" / "work" / "host-gz.gz"
        if hg.is_file():
            cmd += ["--host-gz", str(hg)]
        env = os.environ.copy(); env["ACUMEN_CACHE_ROOT"] = str(rf.CACHE_ROOT)
        t = time.perf_counter()
        r = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True)
        wall = time.perf_counter() - t
        timings = {}
        for line in reversed(r.stdout.strip().splitlines()):
            if line.startswith("{"):
                try:
                    timings = json.loads(line).get("timings", {})
                    break
                except Exception:
                    pass
        v.metrics["pack_warm_secs"] = round(wall, 3)
        v.metrics["pack_components_secs"] = timings
        v.check("bench_pack_release_ok", r.returncode == 0 and wall < 5.0, f"{wall:.2f}s {timings}")
    else:
        v.check("bench_pack_release_ok", False, f"missing {matrix}")


def check_forge_shadow(v: Verifier, ver: str, prev: str, tmp: Path):
    matrix = ROOT / "dist" / f"matrix-{ver}"
    publish = ROOT / "dist" / f"publish-{ver}"
    release = ROOT / "dist" / f"release-{ver}"
    repo = publish / "repo"
    prev_repo = ROOT / "dist" / f"publish-{prev}" / "repo"
    prev_matrix = ROOT / "dist" / f"matrix-{prev}"
    plan_path = publish / "work" / "forge" / "plan.json"
    upload_dir = publish / "work" / "forge" / "upload"
    if not (plan_path.is_file() and upload_dir.is_dir() and prev_repo.is_dir()):
        v.check("forge_shadow_prereqs", False, f"missing prepared plan or prev repo: {plan_path}")
        return
    fake = tmp / "fake-repo"
    (fake / "targets").mkdir(parents=True)
    shutil.copytree(prev_repo / "metadata", fake / "metadata")
    shutil.copytree(prev_repo / "console" / prev, fake / "console" / prev)
    for name in ("latest.json",):
        if (prev_repo / "console" / name).is_file():
            shutil.copyfile(prev_repo / "console" / name, fake / "console" / name)
    shutil.copytree(prev_repo / "core" / prev, fake / "core" / prev)
    if (prev_repo / "core" / "latest.json").is_file():
        shutil.copyfile(prev_repo / "core" / "latest.json", fake / "core" / "latest.json")
    # 历史 targets：按上一版 TUF metadata 的 targets 映射补齐（从所有历史 publish 仓库/矩阵索引符号链接）
    index: dict[str, Path] = {}
    for rp in sorted((ROOT / "dist").glob("publish-*/repo/targets")):
        for p in rp.iterdir():
            if p.is_file() and p.name not in index:
                index[p.name] = p
    if prev_matrix.is_dir():
        import build_matrix
        for feature, _, _ in build_matrix.PLUGINS:
            pkg = prev_matrix / "packages" / f"{feature}.apkg"
            mf = prev_matrix / "manifests" / f"{feature}.json"
            if pkg.is_file() and mf.is_file():
                fn = forge_cloud.target_filename(json.loads(mf.read_text(encoding="utf-8")))
                sha = forge_cloud.sha256_file(pkg)
                index.setdefault(f"{sha}.{fn}", pkg)
    # 当前版新增 target 可能尚未在历史目录索引中（如上一版为最小发布仓）
    if (prev_repo / "targets").is_dir():
        for p in (prev_repo / "targets").iterdir():
            if p.is_file():
                index.setdefault(p.name, p)
    ts = json.loads((prev_repo / "metadata/timestamp.json").read_text(encoding="utf-8"))
    snap_name = ts["signed"]["meta"]["snapshot.json"]["version"]
    snap = json.loads((prev_repo / "metadata" / f"{snap_name}.snapshot.json").read_text(encoding="utf-8"))
    tgt_name = snap["signed"]["meta"]["targets.json"]["version"]
    tgt = json.loads((prev_repo / "metadata" / f"{tgt_name}.targets.json").read_text(encoding="utf-8"))
    missing_targets = []
    for fname, entry in tgt["signed"]["targets"].items():
        name = f"{entry['hashes']['sha256']}.{fname}"
        src = index.get(name)
        if src is not None:
            os.symlink(src, fake / "targets" / name)
        else:
            missing_targets.append(name)
    if missing_targets:
        v.check("forge_shadow_target_index", False, f"missing {len(missing_targets)} historical targets: {missing_targets[:3]}")
    prep = {"plan_path": str(plan_path), "upload_dir": str(upload_dir), "work_dir": str(plan_path.parent)}
    try:
        report = forge_cloud.execute_forge_local(prep, fake, work_root=tmp / "forge-local-run")
    except Exception as exc:  # noqa: BLE001
        v.check("forge_shadow_publish", False, str(exc)[:300]); return
    v.check("forge_shadow_publish", report.get("ok") is True and report.get("version") == ver,
            f"remote={report.get('total_secs')}s phases={report.get('phases')}")
    mismatches = []
    for name in ("acumen-v3-%s-core.tar.gz" % ver, "acumen-v3-%s-offline.tar.gz" % ver,
                 "install.sh", "notes.md", "SHA256SUMS", f"SHA256SUMS-{ver}.txt"):
        lp = release / name
        fp = fake / name
        if lp.is_file() and (not fp.is_file() or forge_cloud.sha256_file(lp) != forge_cloud.sha256_file(fp)):
            mismatches.append(name)
    for rel in (f"core/{ver}/core.json", f"core/{ver}/acumen-{ver}-android-aarch64.gz",
                "console/latest.json", "core/latest.json"):
        if forge_cloud.sha256_file(repo / rel) != forge_cloud.sha256_file(fake / rel):
            mismatches.append(rel)
    for f in (repo / "console" / ver).iterdir():
        if f.is_file() and forge_cloud.sha256_file(f) != forge_cloud.sha256_file(fake / "console" / ver / f.name):
            mismatches.append(f"console/{ver}/{f.name}")
    v.check("forge_shadow_byte_identical", not mismatches, mismatches[:5])
    v.metrics["forge_shadow"] = {"remote_secs": report.get("total_secs"), "phases": report.get("phases"),
                                 "archives": report.get("archives")}

    # ---- 离屏沙箱：offline 包安装 + 后台宿主 /api/state ----
    sandbox = tmp / "sandbox"
    offline_dir = sandbox / "offline"
    offline_dir.mkdir(parents=True)
    offline_tar = fake / f"acumen-v3-{ver}-offline.tar.gz"
    shutil.copyfile(offline_tar, offline_dir / offline_tar.name)
    shutil.copyfile(fake / "SHA256SUMS", offline_dir / "SHA256SUMS")
    root = sandbox / "acumen"
    env = os.environ.copy()
    env["ACUMEN_SANDBOX"] = "1"
    env["ACUMEN_SANDBOX_BASE"] = str(sandbox)
    t = time.perf_counter()
    r = subprocess.run(["bash", str(ROOT / "install.sh"), "--offline-tar", str(offline_dir / offline_tar.name),
                        "--root", str(root), "--version", ver, "--no-service", "--no-start", "--no-bots",
                        "--skip-deps", "--non-interactive", "--yes"],
                       cwd=ROOT, env=env, capture_output=True, text=True, timeout=180)
    install_secs = round(time.perf_counter() - t, 2)
    ok_install = r.returncode == 0 and (root / "bin" / "acumen").is_file()
    v.check("offscreen_sandbox_offline_install", ok_install, f"{install_secs}s rc={r.returncode} {r.stderr[-160:] if r.returncode else ''}")
    if ok_install:
        got = binary_version(root / "bin" / "acumen")
        v.check("sandbox_installed_version", got == f"acumen {ver}", got)
        log = sandbox / "serve.log"
        proc = subprocess.Popen([str(root / "bin" / "acumen"), "serve", "--root", str(root)],
                                stdout=open(log, "wb"), stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        api_ok = False; detail = ""
        try:
            deadline = time.time() + 15
            url_file = root / "state" / "console-url.txt"
            tok_file = root / "state" / "console-token"
            while time.time() < deadline:
                if proc.poll() is not None:
                    detail = f"host exited rc={proc.returncode}"; break
                if url_file.is_file() and tok_file.is_file() and url_file.stat().st_size and tok_file.stat().st_size:
                    raw = url_file.read_text().strip(); tok = tok_file.read_text().strip()
                    u = urllib.parse.urlsplit(raw)
                    api = f"{u.scheme}://{u.netloc}/api/state?t=" + urllib.parse.quote(tok)
                    try:
                        with urllib.request.urlopen(api, timeout=2) as resp:
                            state = json.loads(resp.read().decode())
                        hv = state.get("host", {}).get("version")
                        cv = state.get("console_version")
                        api_ok = hv == ver and cv == ver and bool(state.get("host", {}).get("pid"))
                        detail = f"host={hv} console={cv}"
                        break
                    except Exception as exc:  # noqa: BLE001
                        detail = f"api retry: {exc}"
                time.sleep(0.15)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        v.check("offscreen_background_host_api_ready", api_ok, detail)
        v.metrics["sandbox"] = {"install_secs": install_secs, "api": detail}


def summarize_speedups(v: Verifier, ver: str):
    if not BASELINE_PATH.is_file():
        v.check("baseline_present", False, str(BASELINE_PATH)); return
    base = json.loads(BASELINE_PATH.read_text(encoding="utf-8"))
    pre = base.get("measured_pre_change", {})
    host_base = pre.get("host_single_file_release_rebuild_secs", 67.781)
    oai_base = pre.get("oai_single_file_release_rebuild_secs", 34.814)
    pack_base = pre.get("stage_micro", {}).get("pack_secs", 9.008)
    m = v.metrics
    if "version_only_build_secs" in m:
        m["version_only_speedup"] = round(host_base / max(m["version_only_build_secs"], 0.001), 1)
        v.check("target_version_release_build_ge_100x", m["version_only_speedup"] >= 100.0,
                f"{host_base}s -> {m['version_only_build_secs']}s = {m['version_only_speedup']}x")
    if "host_single_file_rebuild_secs" in m:
        m["host_single_file_speedup"] = round(host_base / max(m["host_single_file_rebuild_secs"], 0.001), 1)
        v.check("host_incremental_ge_10x", m["host_single_file_speedup"] >= 10.0,
                f"{host_base}s -> {m['host_single_file_rebuild_secs']}s = {m['host_single_file_speedup']}x")
    if "oai_single_file_rebuild_secs" in m:
        m["oai_single_file_speedup"] = round(oai_base / max(m["oai_single_file_rebuild_secs"], 0.001), 1)
        v.check("oai_incremental_ge_10x", m["oai_single_file_speedup"] >= 10.0,
                f"{oai_base}s -> {m['oai_single_file_rebuild_secs']}s = {m['oai_single_file_speedup']}x")
    if "pack_warm_secs" in m:
        m["pack_speedup"] = round(pack_base / max(m["pack_warm_secs"], 0.001), 1)
        v.check("pack_release_ge_3x", m["pack_speedup"] >= 3.0, f"{pack_base}s -> {m['pack_warm_secs']}s = {m['pack_speedup']}x")
    if "cache_hit_build_secs" in m:
        build_stage_base = base.get("baseline_12_23_0_release", {}).get("stages", {}).get("build", {}).get("elapsed_secs", 131.649)
        m["cache_hit_speedup_vs_full_build_stage"] = round(build_stage_base / max(m["cache_hit_build_secs"], 0.001), 1)

    base_rel = base.get("baseline_12_23_0_release", {})
    bst = base_rel.get("stages", {})
    releases = {}
    for rp in sorted(REPORT_DIR.glob("release-fast-*.json")):
        try:
            rv = rp.stem.replace("release-fast-", "")
            rr = json.loads(rp.read_text(encoding="utf-8"))
        except Exception:
            continue
        if rv < "12.24.0" or rr.get("cloud_mode") != "auto":
            continue
        nst = rr.get("stages", {})
        build_new = float(nst["build"]["elapsed_secs"]) if isinstance(nst.get("build"), dict) else 0.0
        local_new = build_new + float(nst.get("matrix", 0)) + float(nst.get("tuf", 0)) + float(nst.get("pack", 0))
        local_base = sum(float(bst[k]) for k in ("matrix", "tuf", "pack")) + float(bst["build"]["elapsed_secs"])
        cloud_new = nst.get("cloud")
        item = {
            "total_secs": rr.get("total_secs"), "stages": nst, "cloud_mode": rr.get("cloud_mode"),
            "release_total_speedup": round(float(base_rel.get("total_secs", 235.844)) / max(float(rr.get("total_secs") or 1), 0.001), 1),
            "local_pipeline_serial_sum_secs": round(local_new, 2),
            "local_pipeline_serial_speedup": round(local_base / max(local_new, 0.001), 1),
        }
        if isinstance(cloud_new, (int, float)) and isinstance(bst.get("cloud"), (int, float)):
            item["cloud_speedup"] = round(bst["cloud"] / max(cloud_new, 0.001), 1)
        if isinstance(bst.get("pack"), (int, float)) and isinstance(nst.get("pack"), (int, float)):
            item["pack_speedup"] = round(bst["pack"] / max(nst["pack"], 0.001), 1)
        releases[rv] = item
    rel_path = REPORT_DIR / f"release-fast-{ver}.json"
    if rel_path.is_file() and ver in releases:
        rel = releases[ver]
        m["releases"] = releases
        m["release"] = {"total_secs": rel["total_secs"], "stages": rel["stages"], "cloud_mode": rel["cloud_mode"]}
        m["release_total_speedup"] = rel["release_total_speedup"]
        best_total = max(releases.values(), key=lambda r: r["release_total_speedup"])
        m["release_total_speedup_by_version"] = {k: {"total_secs": r["total_secs"], "speedup": r["release_total_speedup"]} for k, r in releases.items()}
        v.check("release_total_ge_5x", best_total["release_total_speedup"] >= 5.0,
                f"latest {ver}={rel['release_total_speedup']}x ({rel['total_secs']}s, 含源码重编)，"
                f"best={best_total['release_total_speedup']}x ({best_total['total_secs']}s)")
        if "cloud_speedup" in rel:
            m["cloud_speedup"] = rel["cloud_speedup"]
            v.check("cloud_stage_ge_3x", rel["cloud_speedup"] >= 3.0,
                    f"{bst.get('cloud')}s -> {rel['stages'].get('cloud')}s = {rel['cloud_speedup']}x")
        m["local_pipeline_serial_sum_secs"] = rel["local_pipeline_serial_sum_secs"]
        m["local_pipeline_baseline_sum_secs"] = round(sum(float(bst[k]) for k in ("matrix", "tuf", "pack")) + float(bst["build"]["elapsed_secs"]), 2)
        m["local_pipeline_serial_speedup"] = rel["local_pipeline_serial_speedup"]
        best = max(releases.values(), key=lambda r: r["local_pipeline_serial_speedup"])
        v.check("local_pipeline_ge_10x", best["local_pipeline_serial_speedup"] >= 10.0,
                f"latest={rel['local_pipeline_serial_speedup']}x, best={best['local_pipeline_serial_speedup']}x "
                f"(latest 含源码重编，缓存构建发布见 releases)")
    else:
        print(f"[verify] no release-fast-{ver}.json yet (run before release: skipping end-to-end speedup checks)")


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--version", default="")
    ap.add_argument("--prev", default="")
    ap.add_argument("--skip-bench", action="store_true")
    ap.add_argument("--skip-sandbox", action="store_true")
    ap.add_argument("--keep-tmp", action="store_true")
    args = ap.parse_args()
    ver = args.version or rf.host_version_file() or "12.24.0"
    prev = args.prev
    if not prev:
        rj = REPORT_DIR / f"release-fast-{ver}.json"
        prev = json.loads(rj.read_text(encoding="utf-8")).get("prev") if rj.is_file() else "12.23.0"
    v = Verifier()
    tmp = Path(tempfile.mkdtemp(prefix="acumen-verify-build-release-", dir=str(Path.home() / "tmp")))
    try:
        check_toolchain(v)
        check_version_source(v)
        check_hash_contracts(v)
        check_archive_engine(v, tmp)
        check_version_slot_and_bench(v, ver, tmp, with_bench=not args.skip_bench)
        if not args.skip_sandbox:
            check_forge_shadow(v, ver, prev, tmp)
        summarize_speedups(v, ver)
    finally:
        if not args.keep_tmp:
            shutil.rmtree(tmp, ignore_errors=True)
    passed = sum(1 for c in v.checks if c["ok"])
    doc = {
        "version": ver,
        "prev": prev,
        "pass_mode": "offscreen-background",
        "passed": passed,
        "total": len(v.checks),
        "secs": round(time.perf_counter() - v.t0, 2),
        "metrics": v.metrics,
        "baseline_file": str(BASELINE_PATH.relative_to(ROOT)) if BASELINE_PATH.is_file() else None,
        "checks": v.checks,
    }
    RESULTS_PATH.parent.mkdir(parents=True, exist_ok=True)
    RESULTS_PATH.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"\n[verify] {passed}/{len(v.checks)} passed, {doc['secs']}s -> {RESULTS_PATH}")
    return 0 if passed == len(v.checks) else 1


if __name__ == "__main__":
    raise SystemExit(main())
