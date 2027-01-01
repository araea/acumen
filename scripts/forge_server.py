#!/usr/bin/env python3
"""Forge 2030 云端锻造端（运行在静态镜像主机，纯标准库 + zstd CLI）。

用法（由 forge_cloud.py 通过 ssh stdin 投递临时目录后调用）：
    python3 forge_server.py <repo_root> <work_dir>

职责：
  1. 校验 payload 中 plan.json 与所有上传文件（sha256 + size）；
  2. 基于上一版本已存在的文件 + 少量 zstd 二进制补丁，重建宿主二进制与新 .apkg；
  3. 用 forge_archive.py 在云端逐字节重建 core/offline 归档（内容寻址压缩缓存，
     未变更插件包零压缩）以及核心单成员 gzip；
  4. 校验 TUF 元数据链、core.json 签名声明、归档哈希，全部通过后原子发布，
     最后写入 timestamp.json（与 publish_repo.py 相同的安全次序）。
"""
from __future__ import annotations

import fcntl
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import forge_archive as fa  # noqa: E402

SCHEMA = "acumen-forge-plan/v1"
DEFAULT_CACHE = os.environ.get("ACUMEN_FORGE_CACHE", "/var/cache/acumen-forge/gzip-cache/v1")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fp:
        for b in iter(lambda: fp.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def safe_rel(rel: str) -> Path:
    if not isinstance(rel, str) or not rel or rel.startswith("/"):
        raise ValueError(f"unsafe relative path: {rel!r}")
    p = Path(rel)
    if any(part in ("..", "") for part in p.parts) or "." in p.parts:
        raise ValueError(f"unsafe relative path: {rel!r}")
    return p


def verify_file(path: Path, sha256: str, size: int, what: str) -> None:
    if not path.is_file():
        raise ValueError(f"missing {what}: {path}")
    actual_size = path.stat().st_size
    if actual_size != int(size):
        raise ValueError(f"{what} size mismatch: expected {size}, got {actual_size}")
    actual_sha = sha256_file(path)
    if actual_sha != sha256:
        raise ValueError(f"{what} sha256 mismatch: expected {sha256}, got {actual_sha}")


def atomic_write(path: Path, data: bytes, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.forge.{os.getpid()}.tmp")
    with open(tmp, "wb") as fp:
        fp.write(data)
    os.chmod(tmp, mode)
    os.replace(tmp, path)


def publish_immutable_or_identical(path: Path, src: Path, mode: int = 0o644) -> None:
    """不可变文件：已存在则必须字节一致；否则原子落盘。"""
    if path.exists():
        if path.is_file() and sha256_file(path) == sha256_file(src):
            return
        raise ValueError(f"conflict on immutable file: {path}")
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.forge.{os.getpid()}.tmp")
    shutil.copyfile(src, tmp)
    os.chmod(tmp, mode)
    os.replace(tmp, path)


def replace_file(path: Path, src: Path, mode: int = 0o644) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.forge.{os.getpid()}.tmp")
    shutil.copyfile(src, tmp)
    os.chmod(tmp, mode)
    os.replace(tmp, path)


def resolve_base(repo_root: Path, rel: str | None) -> Path:
    if not rel:
        raise ValueError("missing base path")
    path = repo_root / safe_rel(rel)
    if not path.is_file():
        raise ValueError(f"missing base file on server: {rel}")
    return path


def zstd_apply_patch(base: Path, patch: Path, out: Path) -> None:
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(f".{out.name}.forge.{os.getpid()}.tmp")
    cmd = ["zstd", "-q", "-d", f"--patch-from={base}", "-f", str(patch), "-o", str(tmp), "--no-progress"]
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode != 0:
        raise ValueError(f"zstd patch apply failed: {r.stderr[-400:]}")
    os.replace(tmp, out)


def materialize(entry: dict, repo_root: Path, work_dir: Path, out_path: Path, upload_dir: Path,
                base_dir: Path, label: str) -> None:
    """按 op 产出 out_path 并校验 sha256/size。"""
    op = entry.get("op")
    expect_sha = entry["sha256"]
    expect_size = int(entry["size"])
    if op == "upload":
        src = upload_dir / safe_rel(entry["file"])
        verify_file(src, expect_sha, expect_size, f"{label} upload")
        out_path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, out_path)
    elif op == "copy":
        src = resolve_base(repo_root, entry.get("from"))
        verify_file(src, expect_sha, expect_size, f"{label} copy source")
        out_path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, out_path)
    elif op == "patch":
        src = resolve_base(repo_root, entry.get("base"))
        base_sha = entry.get("base_sha256")
        patch = upload_dir / safe_rel(entry["patch"])
        if not patch.is_file():
            raise ValueError(f"{label} missing patch file")
        base_path = src
        if entry.get("base_encoding") == "gzip":
            base_path = base_dir / f"{label}.base"
            # 解压 gzip 基座（核心包）到 raw 二进制
            with gzip.open(src, "rb") as fin, open(base_path, "wb") as fout:
                shutil.copyfileobj(fin, fout)
        if base_sha and sha256_file(base_path) != base_sha:
            raise ValueError(f"{label} base sha mismatch: {entry.get('base')}")
        zstd_apply_patch(base_path, patch, out_path)
    elif op == "reuse":
        src = resolve_base(repo_root, entry.get("from"))
        base_path = src
        if entry.get("base_encoding") == "gzip":
            base_path = base_dir / f"{label}.base"
            with gzip.open(src, "rb") as fin, open(base_path, "wb") as fout:
                shutil.copyfileobj(fin, fout)
        verify_file(base_path, expect_sha, expect_size, f"{label} reuse")
        out_path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(base_path, out_path)
    else:
        raise ValueError(f"{label} unsupported op {op!r}")
    verify_file(out_path, expect_sha, expect_size, label)


def verify_tuf_chain(repo_root: Path, metadata_files: list[dict], upload_dir: Path) -> dict:
    """校验新 metadata 文件链（timestamp -> snapshot -> targets），返回 targets 字典。"""
    def load(rel: str) -> bytes:
        for m in metadata_files:
            if m["rel"] == rel:
                return (upload_dir / safe_rel(m["file"])).read_bytes()
        p = repo_root / safe_rel(rel)
        if p.is_file():
            return p.read_bytes()
        raise ValueError(f"TUF chain missing metadata file: {rel}")

    ts_path = "metadata/timestamp.json"
    ts = json.loads(load(ts_path))
    snap_meta = ts["signed"]["meta"]["snapshot.json"]
    snap_name = f"metadata/{snap_meta['version']}.snapshot.json"
    snap_bytes = load(snap_name)
    if hashlib.sha256(snap_bytes).hexdigest() != snap_meta["hashes"]["sha256"]:
        raise ValueError("TUF snapshot hash mismatch")
    snap = json.loads(snap_bytes)
    tgt_meta = snap["signed"]["meta"]["targets.json"]
    tgt_name = f"metadata/{tgt_meta['version']}.targets.json"
    tgt_bytes = load(tgt_name)
    if hashlib.sha256(tgt_bytes).hexdigest() != tgt_meta["hashes"]["sha256"]:
        raise ValueError("TUF targets hash mismatch")
    tgt = json.loads(tgt_bytes)
    if tgt["signed"].get("_type") != "targets":
        raise ValueError("TUF targets metadata wrong type")
    return tgt["signed"]["targets"]


def prune_cache(cache_dir: Path, max_bytes: int) -> int:
    return fa.prune_cache(cache_dir, max_bytes)


def main() -> int:
    if len(sys.argv) != 3:
        print("usage: forge_server.py <repo_root> <work_dir>", file=sys.stderr)
        return 2
    repo_root = Path(sys.argv[1]).resolve()
    work_dir = Path(sys.argv[2]).resolve()
    t_all = time.perf_counter()
    phases = {}
    plan_path = work_dir / "plan.json"
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    if plan.get("schema") != SCHEMA:
        raise ValueError(f"unsupported plan schema: {plan.get('schema')}")
    version = plan["version"]
    upload_dir = work_dir / "upload"
    build_dir = work_dir / "build"
    build_dir.mkdir(parents=True, exist_ok=True)
    cache_dir = Path(plan.get("cache_dir") or DEFAULT_CACHE)
    jobs = int(plan.get("jobs") or os.cpu_count() or 2)
    level = int(plan.get("gzip_level", fa.GZIP_LEVEL))
    core_gz_level = int(plan.get("core_gz_level", fa.CORE_GZ_LEVEL))
    chunk_bytes = int(plan.get("chunk_bytes", fa.CHUNK_BYTES))
    mtime = int(plan.get("mtime", fa.FIXED_MTIME))

    # 0. 上传文件完整性 + 白名单
    t = time.perf_counter()
    uploads = plan.get("uploads", {})
    present = set()
    if upload_dir.is_dir():
        for p in upload_dir.rglob("*"):
            if p.is_file():
                rel = p.relative_to(upload_dir).as_posix()
                present.add(rel)
                if rel not in uploads:
                    raise ValueError(f"unexpected upload file: {rel}")
    for rel, meta in uploads.items():
        verify_file(upload_dir / safe_rel(rel), meta["sha256"], meta["size"], f"upload {rel}")
    missing = set(uploads) - present
    if missing:
        raise ValueError(f"missing upload files: {sorted(missing)}")
    phases["verify_uploads"] = round(time.perf_counter() - t, 3)
    uploaded_bytes = sum(int(m["size"]) for m in uploads.values())

    # 发布锁：与历史 publish_repo.py 相同的 .publish.lock
    repo_root.mkdir(parents=True, exist_ok=True)
    lock_fp = open(repo_root / ".publish.lock", "a+")
    fcntl.flock(lock_fp.fileno(), fcntl.LOCK_EX)
    srv_tmp_base = repo_root.parent
    srv_tmp = Path(tempfile.mkdtemp(prefix=".forge-build.", dir=str(srv_tmp_base)))
    try:
        # 1. 宿主核心二进制
        t = time.perf_counter()
        host_spec = plan["host"]
        host_bin = build_dir / "host.bin"
        materialize(host_spec, repo_root, work_dir, host_bin, upload_dir, srv_tmp, "host")
        phases["host"] = round(time.perf_counter() - t, 3)

        # 2. 新目标包（changed .apkg）
        t = time.perf_counter()
        target_specs = plan.get("targets", [])
        new_target_files: dict[str, Path] = {}
        for spec in target_specs:
            fname = spec["filename"]
            if "/" in fname or not fname.endswith(".apkg"):
                raise ValueError(f"bad target filename: {fname}")
            if len(spec["sha256"]) != 64:
                raise ValueError(f"bad target sha256 for {fname}")
            out = build_dir / "targets" / fname
            materialize(spec, repo_root, work_dir, out, upload_dir, srv_tmp, f"target:{fname}")
            new_target_files[fname] = out
        phases["targets"] = round(time.perf_counter() - t, 3)

        # 3. 控制台资源
        t = time.perf_counter()
        console = plan["console"]
        console_dir_rel = f"console/{console['version']}"
        console_build = build_dir / "console"
        console_map: dict[str, Path] = {}
        for spec in console["files"]:
            rel = safe_rel(spec["rel"]).as_posix()
            out = console_build / rel
            materialize(spec, repo_root, work_dir, out, upload_dir, srv_tmp, f"console:{rel}")
            console_map[rel] = out
        phases["console"] = round(time.perf_counter() - t, 3)

        # 4. 核心 gzip 与 core.json
        t = time.perf_counter()
        core = plan["core"]
        core_json_spec = core["core_json"]
        core_json_src = upload_dir / safe_rel(core_json_spec["file"])
        verify_file(core_json_src, core_json_spec["sha256"], core_json_spec["size"], "core.json upload")
        core_json = json.loads(core_json_src.read_text(encoding="utf-8"))
        signed = core_json.get("signed", {})
        host_bytes = host_bin.read_bytes()
        host_sha = hashlib.sha256(host_bytes).hexdigest()
        if signed.get("kind") != "core" or signed.get("version") != core["version"]:
            raise ValueError("core.json kind/version mismatch")
        if signed.get("binary_sha256") != host_sha or int(signed.get("binary_size", -1)) != len(host_bytes):
            raise ValueError("core.json binary hash/size mismatch with reconstructed host")
        if signed.get("sha256") != core["gz_sha256"] or int(signed.get("size", -1)) != int(core["gz_size"]):
            raise ValueError("core.json gz hash/size mismatch with plan")
        if signed.get("filename") != core["gz_name"]:
            raise ValueError("core.json filename mismatch with plan")
        gz_bytes = fa.gzip_single(host_bytes, level=core_gz_level)
        gz_sha = hashlib.sha256(gz_bytes).hexdigest()
        if gz_sha != core["gz_sha256"] or len(gz_bytes) != int(core["gz_size"]):
            raise ValueError(
                f"core gz not reproducible on server: local={core['gz_sha256']}/{core['gz_size']} "
                f"server={gz_sha}/{len(gz_bytes)}")
        (build_dir / "core").mkdir(parents=True, exist_ok=True)
        gz_path = build_dir / "core" / core["gz_name"]
        gz_path.write_bytes(gz_bytes)
        phases["core_gz"] = round(time.perf_counter() - t, 3)

        # 5. 静态文件（install.sh / notes.md / SHA256SUMS / latest.json 等）
        t = time.perf_counter()
        static_files = []
        for spec in plan.get("static_files", []):
            rel = safe_rel(spec["rel"]).as_posix()
            src = upload_dir / safe_rel(spec["file"])
            verify_file(src, spec["sha256"], spec["size"], f"static {rel}")
            static_files.append((rel, src))
        phases["static_verify"] = round(time.perf_counter() - t, 3)

        # 6. 元数据校验（TUF 链）
        t = time.perf_counter()
        metadata_files = plan.get("metadata", [])
        for m in metadata_files:
            rel = safe_rel(m["rel"]).as_posix()
            if not rel.startswith("metadata/"):
                raise ValueError(f"metadata path outside metadata/: {rel}")
            src = upload_dir / safe_rel(m["file"])
            verify_file(src, m["sha256"], m["size"], f"metadata {rel}")
        if metadata_files and metadata_files[-1]["rel"] != "metadata/timestamp.json":
            raise ValueError("metadata list must end with metadata/timestamp.json")
        targets_meta = verify_tuf_chain(repo_root, metadata_files, upload_dir)
        # 新目标必须在已签名 targets 元数据中且哈希一致
        for spec in target_specs:
            fname = spec["filename"]
            entry = targets_meta.get(fname)
            if not entry:
                raise ValueError(f"new target not present in TUF targets metadata: {fname}")
            if entry["hashes"]["sha256"] != spec["sha256"] or int(entry["length"]) != int(spec["size"]):
                raise ValueError(f"TUF metadata entry mismatch for {fname}")
        phases["metadata_verify"] = round(time.perf_counter() - t, 3)

        # 7. 云端重建归档（core.tar.gz / offline.tar.gz）
        t = time.perf_counter()
        archive_specs = plan.get("archives", [])
        built_archives = []
        archive_out_dir = build_dir / "archives"
        archive_out_dir.mkdir(parents=True, exist_ok=True)

        def resolve_ref(ref: dict) -> Path:
            kind = ref["kind"]
            if kind == "host":
                return host_bin
            if kind == "upload":
                p = upload_dir / safe_rel(ref["path"])
                if not p.is_file():
                    raise ValueError(f"archive ref missing upload: {ref['path']}")
                return p
            if kind == "console":
                rel = safe_rel(ref["rel"]).as_posix()
                if rel not in console_map:
                    raise ValueError(f"archive console ref not planned: {rel}")
                return console_map[rel]
            if kind == "target":
                fname = ref["filename"]
                if fname in new_target_files:
                    return new_target_files[fname]
                p = repo_root / "targets" / f"{ref['sha256']}.{fname}"
                if not p.is_file():
                    raise ValueError(f"archive ref missing existing target: {p.name}")
                return p
            raise ValueError(f"unknown archive ref kind: {kind}")

        for aspec in archive_specs:
            rel = safe_rel(aspec["rel"]).as_posix()
            out = archive_out_dir / rel
            entries = []
            for e in aspec["entries"]:
                if e.get("type") == "dir":
                    entries.append({"name": e["name"], "type": "dir"})
                    continue
                if e.get("type") == "bytes":
                    entries.append({"name": e["name"], "type": "bytes", "data": e["data"].encode("utf-8"),
                                    "mode": int(e.get("mode", 0o644))})
                    continue
                src = resolve_ref(e["ref"])
                entries.append({"name": e["name"], "type": "file", "path": str(src),
                                "size": int(e["size"]), "sha256": e["sha256"],
                                "mode": int(e.get("mode", 0o644)), "verify": True})
            ta = time.perf_counter()
            st = fa.build_archive(out, entries, cache_dir=cache_dir, jobs=jobs, level=level,
                                  chunk_bytes=chunk_bytes, mtime=mtime)
            if st["sha256"] != aspec["sha256"] or int(st["size"]) != int(aspec["size"]):
                raise ValueError(
                    f"archive {rel} not byte-identical: expected {aspec['sha256']}/{aspec['size']} "
                    f"got {st['sha256']}/{st['size']}")
            built_archives.append({"rel": rel, "size": st["size"], "sha256": st["sha256"],
                                   "members": st["members"], "segments": st["segments"],
                                   "cache_hits": st["cache_hits"], "cache_misses": st["cache_misses"],
                                   "secs": round(time.perf_counter() - ta, 3)})
        phases["archives"] = round(time.perf_counter() - t, 3)

        # 8. 原子发布（顺序：targets -> console -> core -> extras -> static -> metadata -> timestamp）
        t = time.perf_counter()
        for fname, src in new_target_files.items():
            sha = sha256_file(src)
            dest = repo_root / "targets" / f"{sha}.{fname}"
            publish_immutable_or_identical(dest, src)
        for rel, src in console_map.items():
            dest = repo_root / console_dir_rel / rel
            publish_immutable_or_identical(dest, src)
        publish_immutable_or_identical(repo_root / f"core/{core['version']}/{core['gz_name']}", gz_path)
        publish_immutable_or_identical(repo_root / f"core/{core['version']}/core.json", core_json_src)
        for aspec, built in zip(archive_specs, built_archives):
            rel = built["rel"]
            src = archive_out_dir / rel
            publish_immutable_or_identical(repo_root / rel, src)
        for rel, src in static_files:
            # latest.json / install.sh / notes.md / SHA256SUMS* 均按原子替换语义发布
            replace_file(repo_root / rel, src)
        for m in metadata_files:
            rel = safe_rel(m["rel"]).as_posix()
            src = upload_dir / safe_rel(m["file"])
            if rel == "metadata/timestamp.json":
                continue
            replace_file(repo_root / rel, src)
        if metadata_files:
            last = metadata_files[-1]
            replace_file(repo_root / last["rel"], upload_dir / safe_rel(last["file"]))
        # 目标存在性终检（旧目标只需存在且长度匹配）
        for fname, entry in targets_meta.items():
            sha = entry["hashes"]["sha256"]
            p = repo_root / "targets" / f"{sha}.{fname}"
            if not p.is_file():
                raise ValueError(f"published repo missing target {p.name}")
            if p.stat().st_size != int(entry["length"]):
                raise ValueError(f"published repo target length mismatch {p.name}")
        phases["publish"] = round(time.perf_counter() - t, 3)

        pruned = 0
        try:
            pruned = prune_cache(cache_dir, int(plan.get("cache_max_bytes", 4 * 1024 * 1024 * 1024)))
        except Exception:
            pass
        total = round(time.perf_counter() - t_all, 3)
        report = {
            "ok": True,
            "schema": "acumen-forge-report/v1",
            "version": version,
            "total_secs": total,
            "phases": phases,
            "uploaded_bytes": uploaded_bytes,
            "uploaded_files": len(uploads),
            "targets": [s["filename"] for s in target_specs],
            "console_files": len(console_map),
            "archives": built_archives,
            "core_gz": {"sha256": gz_sha, "size": len(gz_bytes)},
            "cache_pruned": pruned,
        }
        print(json.dumps(report, ensure_ascii=False), flush=True)
        return 0
    finally:
        try:
            fcntl.flock(lock_fp.fileno(), fcntl.LOCK_UN)
            lock_fp.close()
        except Exception:
            pass
        shutil.rmtree(srv_tmp, ignore_errors=True)


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except SystemExit:
        raise
    except Exception as exc:  # noqa: BLE001
        print(f"forge_server error: {exc}", file=sys.stderr)
        raise
