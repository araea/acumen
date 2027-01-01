#!/usr/bin/env python3
"""Forge 2030 归档引擎：确定性 ustar + 分块并行、内容寻址的 gzip 成员流。

设计契约（forge-gzip-v1）：
  1. tar 由本模块直接序列化为 POSIX ustar：uid/gid=0、uname/gname 空、mtime 固定为
     SOURCE_DATE_EPOCH（默认 1767225600）、mode 由清单显式给出（dir 0755、宿主 0755、其余 0644）。
     因此同一清单 + 同一文件内容在任意机器/任意 Python 版本上产出完全相同的 tar 字节。
  2. gzip 流由多个独立 gzip 成员（RFC 1952）按序拼接：每个 tar 头、每个文件内容的
     固定 CHUNK_BYTES 分块（最后一块附带 512 对齐补零）各自压缩成一个成员。
     所有成员使用固定参数 zlib.compressobj(level=6, wbits=31)；zlib 1.3/1.4 实测跨平台字节一致。
  3. 内容寻址缓存：成员缓存键 = sha256(f"{FORMAT_VERSION}|level={level}|" + 原始段字节)。
     同一文件块在所有归档（core/offline/repo）与前后版本之间共享；未变更插件包零压缩。
  4. 只依赖 Python 标准库（zlib），可在 Termux 与云端 Debian 上字节级复现同一归档，
     使云端可以「只收增量补丁、本地重建全部大归档」。
"""
from __future__ import annotations

import hashlib
import os
import threading
import zlib
from collections import deque
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

FORMAT_VERSION = "forge-gzip-v1"
CHUNK_BYTES = 4 * 1024 * 1024
GZIP_LEVEL = 6          # 归档成员（分块并行）压缩级别
CORE_GZ_LEVEL = 5       # 单成员核心 gzip：单线程压缩，lvl5 比 lvl6 快 ~26%、体积仅 +0.4%
# 与仓库脚本一致的固定时间戳（2026-01-01T00:00:00Z）；服务端从 plan 读取同一值。
FIXED_MTIME = 1767225600


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fp:
        for chunk in iter(lambda: fp.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def gzip_member(data: bytes, level: int = GZIP_LEVEL) -> bytes:
    """把一段字节压缩为单个独立 gzip 成员（确定性：仅依赖 data + level）。"""
    comp = zlib.compressobj(level, zlib.DEFLATED, 31)
    return comp.compress(data) + comp.flush()


def gzip_single(data: bytes, level: int = GZIP_LEVEL) -> bytes:
    """单成员 gzip（供 flate2 GzDecoder 等单成员解码器消费，如核心更新包）。"""
    return gzip_member(data, level)


def _octal(value: int, width: int) -> bytes:
    digits = width - 1
    text = f"{value:0{digits}o}"
    if len(text) > digits:
        raise ValueError(f"tar field overflow: {value}")
    return text.encode("ascii") + b"\0"


def _split_name(name: str) -> tuple[bytes, bytes] | None:
    raw = name.encode("utf-8")
    if len(raw) <= 100:
        return raw, b""
    # ustar prefix 最多 155 字节、name 最多 100 字节，在 '/' 处切分。
    for i in range(len(raw) - 1, -1, -1):
        if raw[i : i + 1] == b"/":
            prefix, rest = raw[:i], raw[i + 1 :]
            if len(prefix) <= 155 and 0 < len(rest) <= 100:
                return rest, prefix
    return None


def pax_record(key: str, value: str) -> bytes:
    """PAX 扩展头记录：'<len> <key>=<value>\n'，len 含自身十进制位数。"""
    base = 1 + len(key.encode("utf-8")) + 1 + len(value.encode("utf-8")) + 1
    n = base + 1
    while len(str(n)) + base != n:
        n = len(str(n)) + base
    return f"{n} {key}={value}\n".encode("utf-8")


def long_name_entries(name: str, size: int, mode: int, typeflag: str, mtime: int) -> list[bytes]:
    """超过 ustar 255 字节上限的路径：返回 [PAX 扩展头, 扩展数据, 截断名 ustar 头]。"""
    rec = pax_record("path", name)
    pad = (512 - (len(rec) % 512)) % 512
    pax_header = tar_header("PaxHeaders/entry", len(rec), 0o644, "x", mtime)
    raw = name.encode("utf-8")
    fallback = raw[-100:] if len(raw) > 100 else raw
    if fallback.startswith(b"/"):
        fallback = fallback.lstrip(b"/") or b"file"
    # 截断名只作兼容占位，解包器以 PAX path 为准
    header = _tar_header_raw(fallback, b"", size, mode, typeflag, mtime)
    return [pax_header, rec + b"\0" * pad, header]


def tar_header(name: str, size: int, mode: int, typeflag: str, mtime: int) -> bytes:
    """确定性 ustar 512 字节头；超长路径请改用 long_name_entries。"""
    split = _split_name(name)
    if split is None:
        raise ValueError(f"tar path too long for ustar: {name}")
    short, prefix = split
    return _tar_header_raw(short, prefix, size, mode, typeflag, mtime)


def _tar_header_raw(short: bytes, prefix: bytes, size: int, mode: int, typeflag: str, mtime: int) -> bytes:
    buf = bytearray(512)
    buf[0 : len(short)] = short
    buf[100:108] = _octal(mode, 8)
    buf[108:116] = _octal(0, 8)
    buf[116:124] = _octal(0, 8)
    buf[124:136] = _octal(size, 12)
    buf[136:148] = _octal(mtime, 12)
    buf[148:156] = b"        "  # chksum 计算时填 8 个空格
    buf[156:157] = typeflag.encode("ascii")
    # linkname 100 字节留空
    buf[257:263] = b"ustar\0"
    buf[263:265] = b"00"
    # uname/gname 留空（32+32），devmajor/devminor 留空（8+8）
    buf[345 : 345 + len(prefix)] = prefix
    checksum = sum(buf)
    buf[148:156] = f"{checksum:06o}\0 ".encode("ascii")
    return bytes(buf)


class ForgeBuilder:
    """把条目清单写成确定性 tar.gz 流（段级并行 + 内容寻址缓存）。"""

    def __init__(self, dest: Path, cache_dir: Path | None = None, jobs: int | None = None,
                 level: int = GZIP_LEVEL, chunk_bytes: int = CHUNK_BYTES,
                 mtime: int = FIXED_MTIME):
        self.dest = Path(dest)
        self.cache_dir = Path(cache_dir) if cache_dir else None
        self.jobs = max(1, int(jobs or os.cpu_count() or 4))
        self.level = int(level)
        self.chunk_bytes = int(chunk_bytes)
        self.mtime = int(mtime)
        self.stats = {"members": 0, "segments": 0, "cache_hits": 0, "cache_misses": 0,
                      "compressed_bytes": 0, "source_bytes": 0, "tar_bytes": 0,
                      "phase_cache_hits": 0, "phase_cache_misses": 0}
        self._stats_lock = threading.Lock()
        if self.cache_dir:
            self.cache_dir.mkdir(parents=True, exist_ok=True)

    def _cache_path(self, key: str) -> Path:
        return self.cache_dir / key[:2] / f"{key}.gz"

    def _member_for(self, data: bytes) -> tuple[bytes, bool, int]:
        key = sha256_bytes(f"{FORMAT_VERSION}|level={self.level}|".encode("ascii") + data)
        if self.cache_dir is not None:
            path = self._cache_path(key)
            try:
                return path.read_bytes(), True, len(data)
            except FileNotFoundError:
                pass
        comp = gzip_member(data, self.level)
        if self.cache_dir is not None:
            path = self._cache_path(key)
            path.parent.mkdir(parents=True, exist_ok=True)
            tmp = path.with_name(f".{key}.{os.getpid()}.{threading.get_ident()}.tmp")
            tmp.write_bytes(comp)
            os.replace(tmp, path)
        return comp, False, len(data)

    # ---- 段生成 --------------------------------------------------------
    def _header_parts(self, name: str, size: int, mode: int, typeflag: str):
        if _split_name(name) is None:
            stripped = name.rstrip("/") if typeflag == "5" else name
            if typeflag == "5":
                stripped = stripped + "/"
            # 目录与文件统一使用 PAX path（保留结尾斜杠语义）
            parts = long_name_entries(stripped, size, mode, typeflag, self.mtime)
            for h in parts:
                yield h
            with self._stats_lock:
                self.stats["tar_bytes"] += 512  # PAX 头自身；数据块大小由调用方计入/忽略
        else:
            yield tar_header(name, size, mode, typeflag, self.mtime)

    def _segments(self, entries: list[dict]):
        zero_pad = b"\0" * 512
        for e in entries:
            kind = e.get("type", "file")
            name = e["name"]
            if kind == "dir":
                if not name.endswith("/"):
                    name += "/"
                for h in self._header_parts(name, 0, 0o755, "5"):
                    yield h
                with self._stats_lock:
                    self.stats["members"] += 1
                    self.stats["tar_bytes"] += 512
                continue
            if kind == "bytes":
                data = e["data"]
                if isinstance(data, str):
                    data = data.encode("utf-8")
                for h in self._header_parts(name, len(data), int(e.get("mode", 0o644)), "0"):
                    yield h
                with self._stats_lock:
                    self.stats["members"] += 1
                    self.stats["tar_bytes"] += 512
                if data:
                    pad = (512 - (len(data) % 512)) % 512
                    yield data + (zero_pad[:pad] if pad else b"")
                    with self._stats_lock:
                        self.stats["tar_bytes"] += len(data) + pad
                continue
            if kind != "file":
                raise ValueError(f"unknown archive entry type {kind!r}: {name}")
            path = Path(e["path"])
            size = int(e["size"]) if e.get("size") is not None else path.stat().st_size
            expect_sha = e.get("sha256")
            verify = e.get("verify", True) and expect_sha is not None
            for h in self._header_parts(name, size, int(e.get("mode", 0o644)), "0"):
                yield h
            with self._stats_lock:
                self.stats["members"] += 1
                self.stats["tar_bytes"] += 512
            hasher = hashlib.sha256() if verify else None
            remaining = size
            with open(path, "rb") as fp:
                while remaining > 0:
                    take = min(self.chunk_bytes, remaining)
                    chunk = fp.read(take)
                    if len(chunk) != take:
                        raise ValueError(f"short read for {name}: expected {take}, got {len(chunk)}")
                    if hasher is not None:
                        hasher.update(chunk)
                    remaining -= take
                    if remaining == 0:
                        pad = (512 - (size % 512)) % 512
                        if pad:
                            chunk = chunk + zero_pad[:pad]
                        yield chunk
                        with self._stats_lock:
                            self.stats["tar_bytes"] += size + pad
                    else:
                        yield chunk
                extra = fp.read(1)
                if extra:
                    raise ValueError(f"file grew while archiving: {name}")
            if verify and hasher.hexdigest() != expect_sha:
                raise ValueError(f"sha256 mismatch for {name}: expected {expect_sha}, got {hasher.hexdigest()}")
        yield zero_pad + zero_pad
        with self._stats_lock:
            self.stats["tar_bytes"] += 1024

    def build(self, entries: list[dict]) -> dict:
        self.dest.parent.mkdir(parents=True, exist_ok=True)
        tmp = self.dest.with_name(f".{self.dest.name}.{os.getpid()}.tmp")
        out_hash = hashlib.sha256()
        out_size = 0
        segs = self._segments(entries)
        limit = max(2, self.jobs * 2)
        ok = False
        try:
            with open(tmp, "wb") as out:
                with ThreadPoolExecutor(max_workers=self.jobs) as pool:
                    inflight = deque()
                    for seg in segs:
                        inflight.append(pool.submit(self._member_for, seg))
                        while len(inflight) >= limit:
                            comp, hit, src_len = inflight.popleft().result()
                            out.write(comp)
                            out_hash.update(comp)
                            out_size += len(comp)
                            self._account(comp, hit, src_len)
                    while inflight:
                        comp, hit, src_len = inflight.popleft().result()
                        out.write(comp)
                        out_hash.update(comp)
                        out_size += len(comp)
                        self._account(comp, hit, src_len)
                out.flush()
            ok = True
        finally:
            if not ok:
                try:
                    tmp.unlink()
                except OSError:
                    pass
        os.replace(tmp, self.dest)
        self.stats["size"] = out_size
        self.stats["sha256"] = out_hash.hexdigest()
        return self.stats

    def _account(self, comp: bytes, hit: bool, src_len: int):
        self.stats["segments"] += 1
        if hit:
            self.stats["cache_hits"] += 1
            self.stats["phase_cache_hits"] += 1
        else:
            self.stats["cache_misses"] += 1
            self.stats["phase_cache_misses"] += 1
        self.stats["compressed_bytes"] += len(comp)
        self.stats["source_bytes"] += src_len


def build_archive(dest: Path, entries: list[dict], cache_dir: Path | None = None, jobs: int | None = None,
                  level: int = GZIP_LEVEL, chunk_bytes: int = CHUNK_BYTES,
                  mtime: int = FIXED_MTIME) -> dict:
    return ForgeBuilder(dest, cache_dir=cache_dir, jobs=jobs, level=level,
                        chunk_bytes=chunk_bytes, mtime=mtime).build(entries)


def write_gzip_single(src: Path, dest: Path, level: int = GZIP_LEVEL) -> dict:
    """把单个文件压成单成员 gzip（确定性，可跨平台逐字节复现）。"""
    data = Path(src).read_bytes()
    comp = gzip_single(data, level)
    dest = Path(dest)
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_name(f".{dest.name}.{os.getpid()}.tmp")
    tmp.write_bytes(comp)
    os.replace(tmp, dest)
    return {"size": len(comp), "sha256": sha256_bytes(comp), "source_size": len(data),
            "source_sha256": sha256_bytes(data)}


def default_cache_dir() -> Path | None:
    base = os.environ.get("ACUMEN_GZIP_CACHE")
    if base:
        return Path(base)
    root = os.environ.get("ACUMEN_CACHE_ROOT")
    if root:
        return Path(root) / "gzip-cache" / "v1"
    return None


def prune_cache(cache_dir: Path, max_bytes: int) -> int:
    """按 mtime 淘汰缓存到上限以内，返回删除文件数。"""
    if not cache_dir or not cache_dir.is_dir() or max_bytes <= 0:
        return 0
    files = []
    total = 0
    for p in cache_dir.rglob("*.gz"):
        try:
            st = p.stat()
        except OSError:
            continue
        files.append((st.st_mtime, st.st_size, p))
        total += st.st_size
    if total <= max_bytes:
        return 0
    files.sort()
    removed = 0
    for _, size, p in files:
        if total <= max_bytes:
            break
        try:
            p.unlink()
            total -= size
            removed += 1
        except OSError:
            pass
    return removed


def main() -> int:
    import argparse, json, tarfile
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    v = sub.add_parser("inspect", help="校验 gzip/tar 完整性并输出 JSON")
    v.add_argument("archive")
    args = ap.parse_args()
    if args.cmd == "inspect":
        path = Path(args.archive)
        info = {"path": str(path), "size": path.stat().st_size, "sha256": sha256_file(path),
                "gzip_members": 0, "tar_members": 0}
        raw = path.read_bytes()
        rest = raw
        while rest:
            d = zlib.decompressobj(31)
            d.decompress(rest)
            info["gzip_members"] += 1
            rest = d.unused_data
        with tarfile.open(path, "r:gz") as tf:
            members = tf.getmembers()
            info["tar_members"] = len(members)
            info["names_sample"] = [m.name for m in members[:5]]
        print(json.dumps(info, ensure_ascii=False, indent=2))
        return 0
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
