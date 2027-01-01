#!/usr/bin/env python3
"""打包知微 V3 发布产物（Forge 2030 确定性归档引擎，与 install.sh 在线/离线契约严格对齐）。

输入：scripts/build_matrix.py 产出的矩阵目录（含 acumen ELF、packages/*.apkg、console-assets/、repo/、build-meta.json）。
输出（默认 dist/release-<version>/）：
  acumen-<version>-<os>-<arch>.gz          宿主裸二进制 gzip（install.sh fallback 使用；与核心 TUF gz 同源同字节）
  acumen-v3-<version>-core.tar.gz         核心包（acumen + console-assets/ + build-meta.json，默认一键安装）
  acumen-v3-<version>-offline.tar.gz      离线整包（acumen + packages/*.apkg + console-assets/ + build-meta.json）
  acumen-v3-<version>-repo.tar.gz         TUF 仓库快照 tar（含全部 .apkg target）
  acumen-sdk-<sdk_ver>.tar.gz             外部插件开发 SDK 源码包（sdk/ + proto/ 同层相邻，path 依赖开箱可用）
  SHA256SUMS-<version>.txt                上述五个压缩包的 sha256 清单

Forge 2030 加速：
  - 归档由 forge_archive.py 生成：确定性 ustar + 分块并行多成员 gzip + 内容寻址压缩缓存；
  - --host-gz 可复用已在 TUF 发布阶段压好的单成员核心 gzip（避免 28MB 二进制重复压缩）；
  - --manifest-out 输出归档成员清单，云端 forge_server.py 据此用相同引擎逐字节重建 core/offline 归档。
"""
import argparse
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import forge_archive as fa  # noqa: E402


def sha256_file(p: Path) -> str:
    return fa.sha256_file(Path(p))


def _file_entry(arcname: str, path: Path, mode: int = 0o644, digest_cache: dict | None = None) -> dict:
    p = Path(path)
    st = p.stat()
    key = str(p)
    if digest_cache is not None and key in digest_cache and digest_cache[key][0] == (st.st_size, st.st_mtime_ns):
        sha = digest_cache[key][1]
    else:
        sha = sha256_file(p)
        if digest_cache is not None:
            digest_cache[key] = ((st.st_size, st.st_mtime_ns), sha)
    return {"name": arcname, "type": "file", "path": str(p), "size": st.st_size,
            "sha256": sha, "mode": mode}


def _tree_entries(top: str, root: Path, *, exec_default: bool = False,
                  digest_cache: dict | None = None, mode_override: dict | None = None) -> list[dict]:
    """按名称排序生成确定性目录树条目（与旧 pack_release.add_path 顺序一致）。"""
    entries: list[dict] = []

    def walk(path: Path, rel: str):
        arc_dir = top if not rel else f"{top}/{rel}"
        entries.append({"name": arc_dir, "type": "dir"})
        for child in sorted(path.iterdir(), key=lambda p: p.name):
            child_rel = f"{rel}/{child.name}" if rel else child.name
            arc = f"{top}/{child_rel}"
            if child.is_dir():
                walk(child, child_rel)
            else:
                mode = 0o644
                if mode_override and child.name in mode_override:
                    mode = mode_override[child.name]
                elif exec_default and os.access(child, os.X_OK):
                    mode = 0o755
                entries.append(_file_entry(arc, child, mode, digest_cache))

    walk(root, "")
    return entries


def _sdk_entries(sdk_ver: str) -> list[dict]:
    top = f"acumen-sdk-{sdk_ver}"
    entries = [{"name": top, "type": "dir"}]
    readme = (
        f"# 知微插件 SDK {sdk_ver}\n\n"
        "解压后目录包含 sdk/（acumen-sdk）与 proto/（acumen-proto，路径依赖已互相指向 ../proto）。\n\n"
        "在插件 Cargo.toml 中写：\n\n"
        f"    acumen-sdk = {{ path = \"<本目录绝对路径>/sdk\" }}\n\n"
        "或使用宿主自带脚手架：acumen new-plugin <名字> --dir <目录> 自动接入当前 SDK。\n"
    )
    entries.append({"name": f"{top}/README.md", "type": "bytes", "data": readme, "mode": 0o644})
    for sub in ("proto", "sdk"):  # 名称排序：proto 在 sdk 之前
        src = ROOT / "crates" / sub
        entries.append({"name": f"{top}/{sub}", "type": "dir"})
        files = []
        for name in ("Cargo.toml", "README.md"):
            if (src / name).is_file():
                files.append((src / name, name))
        src_dir = src / "src"
        if src_dir.is_dir():
            for p in sorted(src_dir.rglob("*")):
                if p.is_file():
                    files.append((p, "src/" + p.relative_to(src_dir).as_posix()))
        files.sort(key=lambda t: t[1])
        for p, rel in files:
            entries.append(_file_entry(f"{top}/{sub}/{rel}", p, 0o644))
    return entries


def archive_specs(matrix: Path, version: str, sdk_ver: str, meta_p: Path,
                  host_gz_name: str) -> dict[str, list[dict]]:
    """构造五个归档的成员清单（不含 host gz，单独处理）。"""
    host_src = matrix / "acumen"
    cache: dict = {}
    console_tree = _tree_entries("console-assets", matrix / "console-assets", digest_cache=cache)

    def prefixed(top: str) -> list[dict]:
        out = []
        for e in console_tree:
            e2 = dict(e)
            e2["name"] = f"{top}/{e['name']}"
            out.append(e2)
        return out

    core_top = f"acumen-v3-{version}-core"
    core_entries = [
        {"name": core_top, "type": "dir"},
        _file_entry(f"{core_top}/acumen", host_src, 0o755, cache),
        _file_entry(f"{core_top}/build-meta.json", meta_p, 0o644, cache),
        *prefixed(f"{core_top}"),
    ]

    offline_top = f"acumen-v3-{version}-offline"
    pkg_entries = []
    for p in sorted((matrix / "packages").glob("*.apkg"), key=lambda p: p.name):
        pkg_entries.append(_file_entry(f"{offline_top}/packages/{p.name}", p, 0o644, cache))
    offline_entries = [
        {"name": offline_top, "type": "dir"},
        _file_entry(f"{offline_top}/acumen", host_src, 0o755, cache),
        _file_entry(f"{offline_top}/build-meta.json", meta_p, 0o644, cache),
        {"name": f"{offline_top}/packages", "type": "dir"},
        *pkg_entries,
        *prefixed(f"{offline_top}"),
    ]

    repo_entries = _tree_entries("repo", matrix / "repo", exec_default=True, digest_cache=cache)
    sdk_entries = _sdk_entries(sdk_ver)
    return {
        "core": core_entries,
        "offline": offline_entries,
        "repo": repo_entries,
        "sdk": sdk_entries,
    }


def build_release(matrix: Path, out: Path, version: str, *, host_gz: Path | None = None,
                  jobs: int | None = None, cache_dir: Path | None = None,
                  manifest_out: Path | None = None, progress=print) -> dict:
    sdk_ver = tomllib.loads((ROOT / "crates/sdk/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    matrix = Path(matrix)
    out = Path(out)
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

    chk = subprocess.run([str(host_src), "version"], cwd=ROOT, capture_output=True, text=True, timeout=30)
    if chk.returncode != 0 or version not in ((chk.stdout or "") + (chk.stderr or "")):
        raise SystemExit(f"host binary version mismatch: expect {version}, got {(chk.stdout or chk.stderr).strip()}")

    meta_p = matrix / "build-meta.json"
    meta = json.loads(meta_p.read_text(encoding="utf-8")) if meta_p.exists() else {}
    plat = meta.get("platform", {})
    plat_os, plat_arch = plat.get("os", "android"), plat.get("arch", "aarch64")

    if cache_dir is None:
        cache_dir = fa.default_cache_dir()
    jobs = max(1, int(jobs or os.cpu_count() or 4))
    t_start = time.perf_counter()
    timings = {}

    # 1. 宿主单成员 gzip：优先复用 TUF 阶段（或调用方）已经压好的同源 gz
    t = time.perf_counter()
    host_gz_name = f"acumen-{version}-{plat_os}-{plat_arch}.gz"
    host_gz_path = out / host_gz_name
    if host_gz is not None and Path(host_gz).is_file():
        shutil.copyfile(host_gz, host_gz_path)
        raw_source = Path(host_gz).read_bytes()
        # 校验：解压必须与宿主二进制逐字节一致
        with gzip.open(host_gz_path, "rb") as fp:
            decoded = fp.read()
        if decoded != host_src.read_bytes():
            raise SystemExit("provided --host-gz does not match host binary")
        gz_info = {"size": len(raw_source), "sha256": hashlib.sha256(raw_source).hexdigest(), "reused": True}
    else:
        gz_info = fa.write_gzip_single(host_src, host_gz_path, level=fa.GZIP_LEVEL)
        gz_info["reused"] = False
    timings["host_gz"] = round(time.perf_counter() - t, 3)

    # 2. 四个 tar.gz 归档（共享内容寻址压缩缓存）
    specs = archive_specs(matrix, version, sdk_ver, meta_p, host_gz_name)
    archive_names = {
        "core": f"acumen-v3-{version}-core.tar.gz",
        "offline": f"acumen-v3-{version}-offline.tar.gz",
        "repo": f"acumen-v3-{version}-repo.tar.gz",
        "sdk": f"acumen-sdk-{sdk_ver}.tar.gz",
    }
    manifest_archives = []
    for kind in ("core", "offline", "repo", "sdk"):
        t = time.perf_counter()
        name = archive_names[kind]
        dest = out / name
        entries = specs[kind]
        st = fa.build_archive(dest, entries, cache_dir=cache_dir, jobs=jobs)
        timings[kind] = round(time.perf_counter() - t, 3)
        manifest_archives.append({
            "rel": name, "sha256": st["sha256"], "size": st["size"],
            "entries": [{k: v for k, v in e.items() if k not in ("path", "data")} |
                        ({"data": e["data"]} if e.get("type") == "bytes" else {})
                        for e in entries],
        })
        progress(f"[pack] {name} {st['size'] / 1e6:.2f}MB {timings[kind]}s "
                 f"(cache {st['cache_hits']}/{st['segments']})")

    # 3. SHA256SUMS 与元数据
    archives = [host_gz_path, out / archive_names["core"], out / archive_names["offline"],
                out / archive_names["repo"], out / archive_names["sdk"]]
    sums_p = out / f"SHA256SUMS-{version}.txt"
    sums_p.write_text("".join(f"{sha256_file(p)}  {p.name}\n" for p in archives), encoding="utf-8")
    shutil.copy2(sums_p, out / "SHA256SUMS")

    summary = {p.name: {"size": p.stat().st_size, "sha256": sha256_file(p)} for p in archives}
    summary["version"] = version
    summary["sdk_version"] = sdk_ver
    (out / "pack-release-meta.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    if manifest_out:
        manifest_out = Path(manifest_out)
        manifest_out.parent.mkdir(parents=True, exist_ok=True)
        manifest_out.write_text(json.dumps({
            "schema": "acumen-release-archive-manifest/v1",
            "version": version,
            "sdk_version": sdk_ver,
            "archives": manifest_archives,
        }, ensure_ascii=False), encoding="utf-8")
    if cache_dir:
        try:
            max_mb = int(os.environ.get("ACUMEN_GZIP_CACHE_MAX_MB", "2048"))
            fa.prune_cache(Path(cache_dir), max_mb * 1024 * 1024)
        except Exception:
            pass
    summary["_timings"] = {**timings, "total": round(time.perf_counter() - t_start, 3)}
    return summary


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--matrix-dir", default="", help="build_matrix.py 输出目录")
    ap.add_argument("--out", default="", help="发布产物输出目录")
    ap.add_argument("--version", default="", help="宿主版本（默认读 Cargo.toml）")
    ap.add_argument("--host-gz", default="", help="复用已生成的核心单成员 gzip（与宿主二进制同源）")
    ap.add_argument("--manifest-out", default="", help="写出归档成员清单（云端 forge 用）")
    ap.add_argument("--jobs", type=int, default=0, help="并行压缩线程数（0=CPU 数）")
    args = ap.parse_args()

    version_file = ROOT / "crates/host/version.txt"
    if version_file.is_file():
        ws_ver = version_file.read_text(encoding="utf-8").strip()
    else:
        ws_ver = tomllib.loads((ROOT / "crates/host/Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    version = args.version or ws_ver
    matrix = Path(args.matrix_dir) if args.matrix_dir else ROOT / "dist" / "acumen-v3-android-arm64"
    out = Path(args.out) if args.out else ROOT / "dist" / f"release-{version}"
    summary = build_release(matrix, out, version, host_gz=Path(args.host_gz) if args.host_gz else None,
                            jobs=args.jobs or None, manifest_out=Path(args.manifest_out) if args.manifest_out else None,
                            progress=lambda m: print(m, flush=True))
    timings = summary.pop("_timings", {})
    print(json.dumps({"ok": True, "out": str(out), "version": version, "sdk_version": summary["sdk_version"],
                      "timings": timings,
                      "files": {k: v["size"] for k, v in summary.items() if isinstance(v, dict)}}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
