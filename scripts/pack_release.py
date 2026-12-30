#!/usr/bin/env python3
"""打包知微 V3 发布产物（与 install.sh 在线/离线契约严格对齐）。

输入：scripts/build_matrix.py 产出的矩阵目录（含 acumen ELF、packages/*.apkg、console-assets/、repo/、build-meta.json）。
输出（默认 dist/release-<version>/）：
  acumen-<version>-<os>-<arch>.gz          宿主裸二进制 gzip（install.sh fallback 使用）
  acumen-v3-<version>-core.tar.gz         核心包（acumen + console-assets/ + build-meta.json，默认一键安装）
  acumen-v3-<version>-offline.tar.gz      离线整包（acumen + packages/*.apkg + console-assets/ + build-meta.json）
  acumen-v3-<version>-repo.tar.gz         TUF 仓库快照 tar（含全部 .apkg target）
  acumen-sdk-<sdk_ver>.tar.gz             外部插件开发 SDK 源码包（sdk/ + proto/ 同层相邻，path 依赖开箱可用）
  SHA256SUMS-<version>.txt                上述四个压缩包的 sha256 清单
"""
import argparse, gzip, hashlib, json, os, shutil, subprocess, tarfile, tempfile, tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

def sha256_file(p: Path) -> str:
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()

def add_path(tar: tarfile.TarFile, src: Path, arc: str, mode=None):
    ti = tar.gettarinfo(str(src), arcname=arc)
    if mode is not None:
        ti.mode = mode
    if src.is_dir():
        tar.addfile(ti)
        for child in sorted(src.iterdir()):
            add_path(tar, child, arc + "/" + child.name, mode=None if child.is_dir() else (0o755 if os.access(child, os.X_OK) else 0o644))
    else:
        with src.open("rb") as f:
            tar.addfile(ti, f)


def _open_deterministic_tgz(path):
    raw = path.open("wb")
    gz = gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=6)
    tar = tarfile.open(fileobj=gz, mode="w")
    return raw, gz, tar


def _close_deterministic_tgz(raw, gz, tar):
    tar.close()
    gz.close()
    raw.close()

def _host_gz(args):
    host_src, out, version, plat_os, plat_arch = args
    host_gz = out / f"acumen-{version}-{plat_os}-{plat_arch}.gz"
    with host_src.open("rb") as fin, host_gz.open("wb") as fout:
        with gzip.GzipFile(filename="", mode="wb", fileobj=fout, mtime=0, compresslevel=9) as gz:
            shutil.copyfileobj(fin, gz)
    return str(host_gz)


def _core_tar(args):
    matrix, meta_p, out, version = args
    host_src = matrix / "acumen"
    core_tar = out / f"acumen-v3-{version}-core.tar.gz"
    top = f"acumen-v3-{version}-core"
    raw, gz, tar = _open_deterministic_tgz(core_tar)
    try:
        add_path(tar, host_src, f"{top}/acumen", mode=0o755)
        if meta_p.exists():
            add_path(tar, meta_p, f"{top}/build-meta.json", mode=0o644)
        add_path(tar, matrix / "console-assets", f"{top}/console-assets")
    finally:
        _close_deterministic_tgz(raw, gz, tar)
    return str(core_tar)


def _offline_tar(args):
    matrix, meta_p, out, version = args
    host_src = matrix / "acumen"
    offline_tar = out / f"acumen-v3-{version}-offline.tar.gz"
    top = f"acumen-v3-{version}-offline"
    raw, gz, tar = _open_deterministic_tgz(offline_tar)
    try:
        add_path(tar, host_src, f"{top}/acumen", mode=0o755)
        if meta_p.exists():
            add_path(tar, meta_p, f"{top}/build-meta.json", mode=0o644)
        add_path(tar, matrix / "packages", f"{top}/packages")
        add_path(tar, matrix / "console-assets", f"{top}/console-assets")
    finally:
        _close_deterministic_tgz(raw, gz, tar)
    return str(offline_tar)


def _repo_tar(args):
    matrix, out, version = args
    repo_tar = out / f"acumen-v3-{version}-repo.tar.gz"
    if not (matrix / "repo").is_dir():
        raise RuntimeError("missing repo dir in matrix dir")
    raw, gz, tar = _open_deterministic_tgz(repo_tar)
    try:
        add_path(tar, matrix / "repo", "repo")
    finally:
        _close_deterministic_tgz(raw, gz, tar)
    return str(repo_tar)


def _sdk_tar(args):
    root, out, sdk_ver = args
    sdk_tar = out / f"acumen-sdk-{sdk_ver}.tar.gz"
    sdk_top = f"acumen-sdk-{sdk_ver}"
    with tempfile.TemporaryDirectory(dir=str(out)) as tmpd:
        st = Path(tmpd) / sdk_top
        (st / "sdk").mkdir(parents=True)
        (st / "proto").mkdir(parents=True)
        for sub, dst in [("sdk", "sdk"), ("proto", "proto")]:
            sdir = root / "crates" / sub
            shutil.copy2(sdir / "Cargo.toml", st / dst / "Cargo.toml")
            shutil.copytree(sdir / "src", st / dst / "src")
            if (sdir / "README.md").exists():
                shutil.copy2(sdir / "README.md", st / dst / "README.md")
        (st / "README.md").write_text(
            f"# 知微插件 SDK {sdk_ver}\n\n"
            "解压后目录包含 sdk/（acumen-sdk）与 proto/（acumen-proto，路径依赖已互相指向 ../proto）。\n\n"
            "在插件 Cargo.toml 中写：\n\n"
            f"    acumen-sdk = {{ path = \"<本目录绝对路径>/sdk\" }}\n\n"
            "或使用宿主自带脚手架：acumen new-plugin <名字> --dir <目录> 自动接入当前 SDK。\n",
            encoding="utf-8",
        )
        raw, gz, tar = _open_deterministic_tgz(sdk_tar)
        try:
            add_path(tar, st, sdk_top)
        finally:
            _close_deterministic_tgz(raw, gz, tar)
    return str(sdk_tar)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--matrix-dir", default="", help="build_matrix.py 输出目录")
    ap.add_argument("--out", default="", help="发布产物输出目录")
    ap.add_argument("--version", default="", help="宿主版本（默认读 Cargo.toml）")
    ap.add_argument("--jobs", type=int, default=4, help="并行压缩进程数")
    args = ap.parse_args()

    ws_ver = tomllib.loads((ROOT / "crates/host/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    version = args.version or ws_ver
    sdk_ver = tomllib.loads((ROOT / "crates/sdk/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    matrix = Path(args.matrix_dir) if args.matrix_dir else ROOT / "dist" / f"acumen-v3-android-arm64"
    out = Path(args.out) if args.out else ROOT / "dist" / f"release-{version}"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)

    host_src = matrix / "acumen"
    if not host_src.exists():
        raise SystemExit(f"missing host binary in matrix dir: {host_src}")
    pkgs = sorted((matrix / "packages").glob("*.apkg"))
    if len(pkgs) < 28:
        raise SystemExit(f"expected >=28 signed .apkg in {matrix / 'packages'}, got {len(pkgs)}")
    if not (matrix / "console-assets" / "bundle.json").is_file():
        raise SystemExit("missing signed console-assets/bundle.json in matrix dir")

    # 1. 验证宿主二进制可执行且版本匹配
    chk = subprocess.run([str(host_src), "version"], cwd=ROOT, capture_output=True, text=True, timeout=30)
    if chk.returncode != 0 or version not in ((chk.stdout or "") + (chk.stderr or "")):
        raise SystemExit(f"host binary version mismatch: expect {version}, got {(chk.stdout or chk.stderr).strip()}")

    meta_p = matrix / "build-meta.json"
    meta = json.loads(meta_p.read_text(encoding="utf-8")) if meta_p.exists() else {}
    plat = meta.get("platform", {})
    plat_os, plat_arch = plat.get("os", "android"), plat.get("arch", "aarch64")

    # 2–6. 五路归档并行压缩（进程级并行，受 8 核 CPU 限制）
    from concurrent.futures import ProcessPoolExecutor
    jobs = [
        (_host_gz, (host_src, out, version, plat_os, plat_arch)),
        (_core_tar, (matrix, meta_p, out, version)),
        (_offline_tar, (matrix, meta_p, out, version)),
        (_repo_tar, (matrix, out, version)),
        (_sdk_tar, (ROOT, out, sdk_ver)),
    ]
    results = []
    with ProcessPoolExecutor(max_workers=max(1, min(args.jobs, len(jobs)))) as pool:
        futs = [pool.submit(fn, arg) for fn, arg in jobs]
        for f in futs:
            results.append(f.result())
    by_name = {Path(p).name: Path(p) for p in results}
    host_gz = by_name[f"acumen-{version}-{plat_os}-{plat_arch}.gz"]
    core_tar = by_name[f"acumen-v3-{version}-core.tar.gz"]
    offline_tar = by_name[f"acumen-v3-{version}-offline.tar.gz"]
    repo_tar = by_name[f"acumen-v3-{version}-repo.tar.gz"]
    sdk_tar = by_name[f"acumen-sdk-{sdk_ver}.tar.gz"]

    # 6. SHA256SUMS
    archives = [host_gz, core_tar, offline_tar, repo_tar, sdk_tar]
    sums_p = out / f"SHA256SUMS-{version}.txt"
    sums_p.write_text("".join(f"{sha256_file(p)}  {p.name}\n" for p in archives), encoding="utf-8")
    shutil.copy2(sums_p, out / "SHA256SUMS")

    summary = {p.name: {"size": p.stat().st_size, "sha256": sha256_file(p)} for p in archives}
    summary["version"] = version
    summary["sdk_version"] = sdk_ver
    (out / "pack-release-meta.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({"ok": True, "out": str(out), "version": version, "sdk_version": sdk_ver, "files": {k: v["size"] for k, v in summary.items() if isinstance(v, dict)}}, ensure_ascii=False))


if __name__ == "__main__":
    main()
