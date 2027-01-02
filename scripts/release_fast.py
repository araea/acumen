#!/usr/bin/env python3
"""知微 Forge 2030 构建与发布编排器（内容寻址缓存 + 增量秒编 + 增量上云 + 云端锻造）。

用法：
  python3 scripts/release_fast.py build [--profile fast|release|lto] [--only oai,stats] [--all]
  python3 scripts/release_fast.py release --version 12.24.0 --prev 12.23.0 [--profile fast|release]
      [--features oai,stats,help] [--notes-file notes.md] [--publish-base DIR]
      [--cloud-mode auto|forge|legacy] [--jobs N]
      [--skip-build] [--skip-pack] [--skip-cloud] [--skip-deploy] [--dry-run]
  python3 scripts/release_fast.py github --version 12.24.0 --notes-file notes.md

设计（Forge 2030）：
- 每个二进制按「源码+共享依赖+锁文件+编译器/链接器/构建配置+profile」内容哈希缓存；未变更 0 编译。
- 默认发布档 = 增量 + 无跨 crate LTO + opt2 + 高并行 CGU + mold 链接器：单 crate 修改秒级重编，
  依赖与之前版本编译产物全部命中；不再每次改动重跑分钟级 LTO 代码生成。
- 插件清单 manifest.json 运行时加载（不再 include_str!），改版本号/文案/配置说明零编译，仅重新签名打包。
- 归档由 forge_archive.py（确定性 ustar + 分块并行 + 内容寻址 gzip 成员缓存）生成；
  TUF 核心 gzip 只压一次并同时作为 release 宿主 gzip 产物。
- 云端发布：只上传 zstd 二进制补丁与小文件，云端 forge_server.py 重建归档并原子发布；
  失败时自动回退旧的 publish_repo.py + upload_extras 全量上传路径。
- pack 与本地部署并行；TUF 只复制 metadata 不再复制 500MB+ 历史 targets。
"""
import argparse, concurrent.futures, hashlib, json, os, re, shutil, subprocess, sys, time, tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
os.environ.setdefault("ACUMEN_CACHE_ROOT", str(Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))))
import build_matrix  # noqa: E402
import forge_archive  # noqa: E402
import forge_cloud  # noqa: E402

PLUGINS = build_matrix.PLUGINS
CACHE_ROOT = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
BUILD_CACHE = CACHE_ROOT / "build-cache" / "v2"
EPOCH = os.environ.get("ACUMEN_SOURCE_DATE_EPOCH", "1767225600")
HOST_DEPS = [
    "crates/proto", "crates/contract", "crates/storage", "crates/adapter", "crates/bus",
    "crates/auth", "crates/outbox", "crates/history", "crates/scheduler", "crates/package",
    "crates/media", "crates/sdk", "crates/video-links", "crates/cards",
]
SKIP_NAMES = {".git", "target", ".work", "node_modules", "__pycache__", ".DS_Store"}
FILE_HASH_CACHE_PATH = CACHE_ROOT / "build-cache" / "file-hashes-v1.json"
_FILE_HASH_CACHE = None
_FILE_HASH_DIRTY = False


def _file_hash_cache():
    global _FILE_HASH_CACHE
    if _FILE_HASH_CACHE is None:
        try:
            _FILE_HASH_CACHE = json.loads(FILE_HASH_CACHE_PATH.read_text(encoding="utf-8"))
        except Exception:
            _FILE_HASH_CACHE = {}
    return _FILE_HASH_CACHE


def save_file_hash_cache():
    global _FILE_HASH_DIRTY
    if _FILE_HASH_CACHE is not None and _FILE_HASH_DIRTY:
        try:
            FILE_HASH_CACHE_PATH.parent.mkdir(parents=True, exist_ok=True)
            tmp = FILE_HASH_CACHE_PATH.with_suffix(".tmp")
            tmp.write_text(json.dumps(_FILE_HASH_CACHE, ensure_ascii=False), encoding="utf-8")
            os.replace(tmp, FILE_HASH_CACHE_PATH)
            _FILE_HASH_DIRTY = False
        except Exception:
            pass


def file_digest(p: Path) -> str:
    global _FILE_HASH_DIRTY
    st = p.stat()
    key = str(p)
    cache = _file_hash_cache()
    hit = cache.get(key)
    if hit and hit[0] == st.st_mtime_ns and hit[1] == st.st_size:
        return hit[2]
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    digest = h.hexdigest()
    cache[key] = [st.st_mtime_ns, st.st_size, digest]
    _FILE_HASH_DIRTY = True
    return digest


def sha256_file(path: Path) -> str:
    return forge_archive.sha256_file(Path(path))


_RUSTC_ID = None


def rustc_id() -> str:
    global _RUSTC_ID
    if _RUSTC_ID is None:
        try:
            _RUSTC_ID = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, timeout=10).stdout.strip()
        except Exception:
            _RUSTC_ID = "unknown-rustc"
    return _RUSTC_ID


_TOOLCHAIN_ID = None


def toolchain_id() -> str:
    """编译器 + 链接器身份：rustc/mold/clang 版本变化时自动失效内容寻址缓存。"""
    global _TOOLCHAIN_ID
    if _TOOLCHAIN_ID is None:
        parts = [rustc_id()]
        for tool, flag in (("mold", "--version"), ("clang", "--version"), ("ld.lld", "--version")):
            path = shutil.which(tool)
            if path:
                try:
                    out = subprocess.run([path, flag], capture_output=True, text=True, timeout=10).stdout
                    parts.append(f"{tool}:{out.splitlines()[0].strip() if out.strip() else '?'}")
                except Exception:
                    parts.append(f"{tool}:?")
        _TOOLCHAIN_ID = "\n".join(parts)
    return _TOOLCHAIN_ID


def build_config_fingerprint() -> str:
    """影响产物字节的构建配置指纹：Cargo 配置、链接器包装脚本、外部 RUSTFLAGS。"""
    h = hashlib.sha256()
    for rel in (".cargo/config.toml", "scripts/fast-linker.sh"):
        p = ROOT / rel
        h.update(rel.encode() + b"\0")
        h.update(file_digest(p).encode() if p.is_file() else b"missing")
    for key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS", "ACUMEN_LINKER"):
        h.update(f"\0{key}={os.environ.get(key, '')}".encode())
    return h.hexdigest()


_TREE_DIGEST_CACHE = {}


def tree_digest(base: Path, skip_manifest: bool = False, skip_files: tuple[str, ...] = ()) -> str:
    key = (str(base), skip_manifest, skip_files)
    hit = _TREE_DIGEST_CACHE.get(key)
    if hit is not None:
        return hit
    h = hashlib.sha256()
    if base.is_file():
        files = [base]
    elif base.exists():
        files = []
        for dirpath, dirnames, filenames in os.walk(base):
            dirnames[:] = sorted(d for d in dirnames if d not in SKIP_NAMES)
            for name in sorted(filenames):
                if name.endswith((".pyc", ".pyo")):
                    continue
                if skip_manifest and name == "manifest.json" and Path(dirpath) == base:
                    continue
                if name in skip_files and Path(dirpath) == base:
                    continue
                files.append(Path(dirpath) / name)
    else:
        files = []
    for p in files:
        rel = p.relative_to(ROOT).as_posix() if p.is_relative_to(ROOT) else p.name
        h.update(rel.encode())
        h.update(b"\0")
        h.update(file_digest(p).encode())
        h.update(b"\0")
    digest = h.hexdigest()
    _TREE_DIGEST_CACHE[key] = digest
    return digest


def external_lock_bytes() -> bytes:
    """Cargo.lock 中仅外部依赖（带 source）的确定性摘要；工作区包版本号变更不影响它。"""
    try:
        data = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    except Exception:
        return b""
    rows = []
    for pkg in data.get("package", []):
        if not pkg.get("source"):
            continue
        rows.append((pkg.get("name", ""), pkg.get("version", ""), pkg.get("source", ""), pkg.get("checksum", "")))
    rows.sort()
    return json.dumps(rows, ensure_ascii=False).encode()


class Hasher:
    def __init__(self):
        self.h = hashlib.sha256()
        self.h.update(toolchain_id().encode())
        self.h.update(f"|epoch={EPOCH}|".encode())
        self.h.update(external_lock_bytes())
        self.h.update(b"|forge-config|" + build_config_fingerprint().encode())
        self.h.update(b"\0isolated-build-v3\0")

    def add_path(self, rel: str, skip_manifest: bool = False, skip_files: tuple[str, ...] = ()):
        p = ROOT / rel
        self.h.update(f"path:{rel}\0".encode())
        self.h.update(tree_digest(p, skip_manifest=skip_manifest, skip_files=skip_files).encode())
        self.h.update(b"\0")

    def add_text(self, text: str):
        self.h.update(text.encode())
        self.h.update(b"\0")

    def hexdigest(self) -> str:
        return self.h.hexdigest()


RUNTIME_MANIFEST_PLUGINS = {"oai", "stats", "help"}
HOST_VERSION_FILE = ROOT / "crates/host/version.txt"
HOST_VERSION_SLOT = 16
HOST_VERSION_PREFIX = b"ACUMENVER["


def host_version_file() -> str:
    try:
        return HOST_VERSION_FILE.read_text(encoding="utf-8").strip()
    except Exception:
        return ""


def patch_host_version(binary: Path, version: str) -> bool:
    """原位改写 ELF 中的 16 字节版本槽位（同长度替换，不改变二进制布局）。返回是否发生改写。"""
    raw = version.encode("ascii")
    if not raw or len(raw) > HOST_VERSION_SLOT:
        raise SystemExit(f"host version too long for 16-byte slot: {version!r}")
    data = bytearray(Path(binary).read_bytes())
    patched = 0
    found = 0
    pos = 0
    needle = HOST_VERSION_PREFIX
    while True:
        i = data.find(needle, pos)
        if i < 0:
            break
        start = i + len(needle)
        end = start + HOST_VERSION_SLOT
        if end >= len(data) or data[end:end + 1] != b"]":
            # 跳过 strip_prefix("ACUMENVER[") 等相邻字符串字面量，不是版本槽位
            pos = i + 1
            continue
        slot = bytes(data[start:end])
        if any((c < 0x20 or c > 0x7e) for c in slot):
            pos = i + 1
            continue
        found += 1
        replacement = raw.ljust(HOST_VERSION_SLOT, b" ")
        if bytes(data[start:end]) != replacement:
            data[start:end] = replacement
            patched += 1
        pos = end + 1
    if found == 0:
        raise SystemExit(f"host version marker not found in {binary}")
    if patched:
        tmp = Path(str(binary) + ".vpatch")
        tmp.write_bytes(data)
        os.chmod(tmp, 0o755)
        os.replace(tmp, binary)
    return patched > 0


def plugin_hashes(profile: str, crate_rel: str) -> str:
    h = Hasher()
    h.add_text(f"profile={profile}|plugin={crate_rel}")
    h.add_path("Cargo.toml")
    h.add_path("crates/cards")
    h.add_path("crates/sdk")
    h.add_path("crates/proto")
    h.add_path("crates/contract")
    h.add_path("crates/video-links")
    skip_manifest = Path(crate_rel).name in RUNTIME_MANIFEST_PLUGINS
    h.add_path(crate_rel, skip_manifest=skip_manifest)
    return h.hexdigest()


def host_hash(profile: str) -> str:
    h = Hasher()
    h.add_text(f"profile={profile}|host")
    h.add_path("Cargo.toml")
    # version.txt 不进入缓存键：版本号由构建后 16 字节版本槽位原位改写，
    # 仅改版本号的发布因此直接命中旧二进制缓存（~0.3s），不再触发 cargo/link。
    h.add_path("crates/host", skip_files=("version.txt",))
    for dep in HOST_DEPS:
        # 整目录哈希：包含 src、assets（如 cards 的 lumen-card.css include_str!）与清单，
        # 避免非 src 资源变更时误命中旧宿主二进制。
        h.add_path(dep)
    return h.hexdigest()


def profile_paths(profile: str):
    if profile == "fast":
        return "release-fast", CACHE_ROOT / "acumen-target-fast", CACHE_ROOT / "acumen-target-fast" / "release-fast"
    if profile == "lto":
        return "release-lto", CACHE_ROOT / "acumen-target-lto", CACHE_ROOT / "acumen-target-lto" / "release-lto"
    return "release", CACHE_ROOT / "acumen-target", CACHE_ROOT / "acumen-target" / "release"


def build_env(profile: str):
    env = os.environ.copy()
    env["SOURCE_DATE_EPOCH"] = EPOCH
    env["CARGO_NET_OFFLINE"] = "false"
    if profile == "fast":
        env["CARGO_TARGET_DIR"] = str(CACHE_ROOT / "acumen-target-fast")
    elif profile == "lto":
        env["CARGO_TARGET_DIR"] = str(CACHE_ROOT / "acumen-target-lto")
    else:
        env["CARGO_TARGET_DIR"] = str(CACHE_ROOT / "acumen-target")
    # Forge 2030：增量编译（单 crate 修改秒级重编）是默认路径；release-lto 体积对照档保持非增量。
    env["CARGO_INCREMENTAL"] = "0" if profile == "lto" else "1"
    if os.environ.get("ACUMEN_SCCACHE") == "1" and shutil.which("sccache"):
        env["RUSTC_WRAPPER"] = "sccache"
        env["SCCACHE_DIR"] = str(CACHE_ROOT / "sccache")
        env["SCCACHE_ALLOW_INCREMENTAL"] = env.get("SCCACHE_ALLOW_INCREMENTAL", "cache")
    else:
        env.pop("RUSTC_WRAPPER", None)
    return env


def target_list(profile: str, only: list[str] | None, all_targets: bool, include_host: bool = True):
    """返回 [(pkg_name, bin_name, cache_key, crate_rel)]。"""
    cargo_profile, _, _ = profile_paths(profile)
    out = []
    if include_host:
        out.append(("acumen-host", "acumen", host_hash(cargo_profile), "crates/host"))
    for feature, manifest_rel, pkg in PLUGINS:
        if only is not None and not all_targets and feature not in only:
            continue
        crate_rel = str(Path(manifest_rel).parent)
        out.append((pkg, pkg, plugin_hashes(cargo_profile, crate_rel), crate_rel))
    return out


def ensure_binaries(profile: str, features: list[str] | None, all_targets: bool = False,
                    verbose: bool = True, include_host: bool = True):
    cargo_profile, _, out_dir = profile_paths(profile)
    bindir = CACHE_ROOT / "release-bin" / profile
    bindir.mkdir(parents=True, exist_ok=True)
    t0 = time.perf_counter()
    targets = target_list(profile, features, all_targets, include_host)
    host_version = host_version_file()
    need = []
    cached = 0
    for pkg, bin_name, key, _ in targets:
        cache_file = BUILD_CACHE / profile / pkg / key / bin_name
        dest = bindir / bin_name
        if cache_file.is_file():
            cst, dst = cache_file.stat(), dest.stat() if dest.exists() else None
            if dst is None or dst.st_size != cst.st_size or dst.st_mtime_ns != cst.st_mtime_ns:
                shutil.copy2(cache_file, dest)
            os.chmod(dest, 0o755)
            if pkg == "acumen-host" and host_version:
                patch_host_version(dest, host_version)
            cached += 1
        else:
            need.append((pkg, bin_name, key))
    built = 0
    build_secs = 0.0
    if need:
        t1 = time.perf_counter()
        env = build_env(profile)
        # 逐包独立调用 Cargo：避免把全部插件一起构建造成的跨包特性统一
        # （image 等共享依赖被开启多余格式，宿主/插件体积会膨胀 20–45%）。
        for pkg, bin_name, key in need:
            cmd = ["cargo", "build", "--locked", "--offline", "--profile", cargo_profile, "-p", pkg]
            if verbose:
                print(f"[build] {' '.join(cmd)}", flush=True)
            r = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=not verbose, text=True)
            if r.returncode != 0:
                if not verbose:
                    sys.stderr.write((r.stdout or "")[-2000:] + "\n" + (r.stderr or "")[-4000:] + "\n")
                raise SystemExit(f"cargo build failed: {r.returncode}")
            src = out_dir / bin_name
            if not src.is_file():
                raise SystemExit(f"missing built binary {src}")
            dest = bindir / bin_name
            shutil.copy2(src, dest)
            os.chmod(dest, 0o755)
            cache_file = BUILD_CACHE / profile / pkg / key / bin_name
            cache_file.parent.mkdir(parents=True, exist_ok=True)
            tmp = cache_file.with_suffix(".tmp")
            # 缓存保存未打版本槽位的规范二进制；bindir 副本再原位写入版本号
            shutil.copy2(src, tmp)
            os.replace(tmp, cache_file)
            if pkg == "acumen-host" and host_version:
                patch_host_version(dest, host_version)
            built += 1
        build_secs = time.perf_counter() - t1
    total = time.perf_counter() - t0
    save_file_hash_cache()
    info = {"profile": profile, "bindir": str(bindir), "total": len(targets), "cached": cached,
            "built": built, "build_secs": round(build_secs, 3), "elapsed_secs": round(total, 3),
            "host_version": host_version}
    if verbose:
        print(f"[build] {json.dumps(info, ensure_ascii=False)}", flush=True)
    return info


def run(cmd, cwd=ROOT, capture=False, env=None):
    r = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=capture, text=True, env=env)
    if r.returncode != 0:
        sys.stderr.write((r.stdout or "")[-2000:] + "\n" + (r.stderr or "")[-3000:] + "\n")
        raise SystemExit(f"command failed: {' '.join(map(str, cmd))}")
    return r


def current_tuf_targets(repo: Path) -> dict:
    ts = json.loads((repo / "metadata/timestamp.json").read_text())
    snap_name = ts["signed"]["meta"]["snapshot.json"]["version"]
    snap = json.loads((repo / "metadata" / f"{snap_name}.snapshot.json").read_text())
    tgt_name = snap["signed"]["meta"]["targets.json"]["version"]
    tgt = json.loads((repo / "metadata" / f"{tgt_name}.targets.json").read_text())
    return tgt["signed"]["targets"], tgt["signed"]["version"]


def changed_packages(matrix: Path, repo: Path, prev_matrix: Path | None = None):
    """与上一版矩阵逐包比对（退化时查 TUF 目标哈希）；只返回真正新增/变更的包。"""
    changed = []
    if prev_matrix and (prev_matrix / "packages").is_dir():
        for pkg_file in sorted((matrix / "packages").glob("*.apkg")):
            old = prev_matrix / "packages" / pkg_file.name
            if not old.is_file():
                changed.append(pkg_file)
                continue
            so, sn = old.stat(), pkg_file.stat()
            # build_matrix --reuse-from 用 copy2 复用旧包：size+mtime_ns 一致即可认定未变更，
            # 免去每版重读 254MB 哈希；否则回退内容哈希（并命中跨版本文件哈希缓存）。
            if so.st_size == sn.st_size and so.st_mtime_ns == sn.st_mtime_ns:
                continue
            if file_digest(old) != file_digest(pkg_file):
                changed.append(pkg_file)
        return changed
    targets, _ = current_tuf_targets(repo)
    existing = {}
    for name, entry in targets.items():
        existing.setdefault(name, set()).add(entry["hashes"]["sha256"])
    for pkg_file in sorted((matrix / "packages").glob("*.apkg")):
        manifest = json.loads((matrix / "manifests" / f"{pkg_file.stem}.json").read_text())
        fname = f"{manifest['id']}-{manifest['version']}-e{manifest.get('version_epoch', 1)}-{manifest['platform']['os']}-{manifest['platform']['arch']}-{manifest['platform']['abi']}.apkg"
        sha = sha256_file(pkg_file)
        if sha not in existing.get(fname, set()):
            changed.append(pkg_file)
    return changed


def generate_console_zst(repo: Path, version: str):
    """为版本化控制台资源生成 .zst 预压缩侧车（Caddy precompressed zstd 零 CPU 直出）。"""
    console_dir = repo / "console" / version
    files = [p for p in sorted(console_dir.iterdir(), key=lambda p: p.name)
             if p.is_file() and p.suffix in (".js", ".css", ".html", ".svg", ".json", ".webmanifest")]
    made = []

    def one(p: Path):
        if not p.stat().st_size or p.name == "bundle.json":
            return None
        zst = p.with_name(p.name + ".zst")
        r = subprocess.run(["zstd", "-q", "-19", "-f", "--no-progress", str(p), "-o", str(zst)], capture_output=True, text=True)
        if r.returncode != 0:
            raise SystemExit(f"zstd failed for {p.name}: {r.stderr[-300:]}")
        return zst.name

    with concurrent.futures.ThreadPoolExecutor(max_workers=min(4, max(1, len(files)))) as pool:
        for name in pool.map(one, files):
            if name:
                made.append(name)
    return made


def apply_cloud_caddy(version: str):
    """把仓库内 dist/40-bot-updates.caddy 特化配置原子同步到阿里云并校验热重载。"""
    local = ROOT / "dist/40-bot-updates.caddy"
    if not local.is_file():
        local = ROOT / "scripts/cloud-caddy/40-bot-updates.caddy"
    if not local.is_file():
        return "missing-local"
    local_sha = sha256_file(local)
    remote_sha = subprocess.run(
        ["ssh", "-oBatchMode=yes", "bot", "sha256sum /etc/caddy/routes/40-bot-updates.caddy | cut -d' ' -f1"],
        capture_output=True, text=True,
    ).stdout.strip()
    if remote_sha == local_sha:
        return "unchanged"
    remote = f"/etc/caddy/routes/40-bot-updates.caddy.new.{version}"
    subprocess.run(["scp", "-q", "-oBatchMode=yes", str(local), f"bot:{remote}"], check=True)
    script = f"""set -eu
cp /etc/caddy/routes/40-bot-updates.caddy /etc/caddy/routes/40-bot-updates.caddy.bak-{version}
install -m 0644 {remote} /etc/caddy/routes/40-bot-updates.caddy
rm -f {remote}
set -a; [ -f /etc/caddy/chx.env ] && . /etc/caddy/chx.env; [ -f /etc/caddy/edge.env ] && . /etc/caddy/edge.env; set +a
caddy validate --config /etc/caddy/Caddyfile >/dev/null
systemctl reload caddy
sleep 0.4
systemctl is-active --quiet caddy
"""
    r = subprocess.run(["ssh", "-oBatchMode=yes", "bot", "sh -c " + __import__("shlex").quote(script)], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"cloud caddy reload failed: {r.stderr[-500:]}")
    return "updated"


def upload_extras(version: str, release: Path):
    files = ["install.sh", "notes.md", "SHA256SUMS", f"SHA256SUMS-{version}.txt", f"acumen-v3-{version}-core.tar.gz", f"acumen-v3-{version}-offline.tar.gz"]
    present = [release / f for f in files if (release / f).is_file()]
    checksums = "".join(f"{sha256_file(p)}  {p.name}\n" for p in present).encode()
    import io, shlex, tarfile
    script = r'''
set -eu
umask 022
root="$1"
cd "$root"
exec 9>.publish.lock
flock -x 9
tmp=$(mktemp -d .incoming.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
tar -xf - -C "$tmp"
(cd "$tmp" && sha256sum --check --strict .extras.sha256)
for f in "$tmp"/*; do
  name=$(basename "$f")
  [ "$name" = ".extras.sha256" ] && continue
  cp "$f" "$name.new" && chmod 0644 "$name.new" && mv -f "$name.new" "$name"
done
'''
    with __import__("tempfile").TemporaryFile() as stream:
        with tarfile.open(mode="w", fileobj=stream) as tar:
            for p in present:
                data = p.read_bytes()
                ti = tarfile.TarInfo(p.name); ti.size = len(data); ti.mode = 0o644
                tar.addfile(ti, io.BytesIO(data))
            ti = tarfile.TarInfo(".extras.sha256"); ti.size = len(checksums); ti.mode = 0o644
            tar.addfile(ti, io.BytesIO(checksums))
        stream.seek(0)
        cmd = shlex.join(["sh", "-c", script, "publish-extras", "/var/www/bot-updates/acumen-v3"])
        subprocess.run(["ssh", "-oBatchMode=yes", "-oConnectTimeout=10", "--", "bot", cmd], stdin=stream, check=True)
    return [p.name for p in present]


def update_install_default(version: str) -> str:
    p = ROOT / "install.sh"
    s = p.read_text(encoding="utf-8")
    s2, n = re.subn(r'DEFAULT_VERSION="[^"]*"', f'DEFAULT_VERSION="{version}"', s, count=1)
    if n != 1:
        raise SystemExit("install.sh DEFAULT_VERSION not found")
    if s2 != s:
        p.write_text(s2, encoding="utf-8")
    return sha256_file(p)


def cmd_build(args):
    features = [x.strip() for x in args.only.split(",") if x.strip()] if args.only else None
    info = ensure_binaries(args.profile, features, all_targets=args.all)
    print(json.dumps(info, ensure_ascii=False))


def reuse_unchanged_packages(version: str, prev: str, matrix: Path) -> list[str]:
    """只复用清单和已打包内容都一致的插件，保持 TUF 目标稳定。"""
    prev_matrix = ROOT / "dist" / f"matrix-{prev}"
    if not prev_matrix.is_dir():
        return []
    reused = []
    for feature, manifest_rel, pkg in PLUGINS:
        new_mf = matrix / "manifests" / f"{feature}.json"
        old_mf = prev_matrix / "manifests" / f"{feature}.json"
        old_pkg = prev_matrix / "packages" / f"{feature}.apkg"
        new_pkg = matrix / "packages" / f"{feature}.apkg"
        if not (new_mf.is_file() and old_mf.is_file() and new_pkg.is_file() and old_pkg.is_file()):
            continue
        if (new_mf.read_bytes() == old_mf.read_bytes()
                and sha256_file(new_pkg) == sha256_file(old_pkg)):
            shutil.copy2(old_pkg, new_pkg)
            shutil.copy2(old_mf, new_mf)
            reused.append(feature)
    return reused


def changed_features(prev: str) -> list[str]:
    """对比上一版本矩阵清单：版本号或清单内容变更的插件需要重新编译打包。"""
    prev_matrix = ROOT / "dist" / f"matrix-{prev}"
    out = []
    for feature, manifest_rel, _ in PLUGINS:
        cur = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8"))
        old_p = prev_matrix / "manifests" / f"{feature}.json"
        if old_p.is_file():
            old = json.loads(old_p.read_text(encoding="utf-8"))
            if cur.get("version") == old.get("version") and cur.get("version_epoch", 1) == old.get("version_epoch", 1):
                continue
        out.append(feature)
    return out


def _deploy_local(ver: str, acumen: Path, matrix: Path, changed: list[Path]) -> float:
    t = time.perf_counter()
    cmd = ["bash", str(ROOT / "scripts/deploy_local.sh"), "--root", str(Path.home() / "acumen"),
           "--binary", str(acumen), "--assets", str(matrix / "console-assets"), "--service", "acumen"]
    for p in changed:
        cmd += ["--package", str(p)]
    run(cmd, capture=True)
    return round(time.perf_counter() - t, 3)


def _pack_local(ver: str, matrix: Path, release: Path, host_gz: Path, manifest_path: Path,
                notes_path: Path, jobs: int) -> float:
    t = time.perf_counter()
    cmd = [sys.executable, "scripts/pack_release.py", "--matrix-dir", str(matrix), "--out", str(release),
           "--version", ver, "--host-gz", str(host_gz), "--manifest-out", str(manifest_path)]
    if jobs:
        cmd += ["--jobs", str(jobs)]
    run(cmd, capture=True)
    return round(time.perf_counter() - t, 3)


def cmd_release(args):
    ver = args.version
    prev = args.prev
    profile = args.profile
    vf = host_version_file()
    if vf and vf != ver:
        raise SystemExit(f"crates/host/version.txt={vf!r} 与 --version {ver!r} 不一致；请先更新版本唯一事实来源")
    features = [x.strip() for x in args.features.split(",") if x.strip()] if args.features else None
    timings = {}
    t_all = time.perf_counter()
    report = {"version": ver, "prev": prev, "profile": profile, "stages": {}}

    if not args.skip_build:
        build_features = features if features is not None else changed_features(prev)
        info = ensure_binaries(profile, build_features, all_targets=False)
        timings["build"] = info
        print(f"[release] build {info['elapsed_secs']}s (cached {info['cached']}, built {info['built']}, cargo {info['build_secs']}s)")

    bindir = CACHE_ROOT / "release-bin" / profile
    matrix = ROOT / "dist" / f"matrix-{ver}"
    prev_matrix = ROOT / "dist" / f"matrix-{prev}"
    if not args.skip_build:
        t = time.perf_counter()
        cmd = [sys.executable, "scripts/build_matrix.py", "--profile", "release", "--no-build",
               "--bindir", str(bindir), "--out", str(matrix), "--version", ver]
        if prev_matrix.is_dir():
            cmd += ["--reuse-from", str(prev_matrix)]
        r = run(cmd, capture=True)
        timings["matrix"] = round(time.perf_counter() - t, 3)
        print(f"[release] matrix {timings['matrix']}s -> {matrix} "
              f"({r.stdout.strip().splitlines()[-1] if r.stdout.strip() else 'ok'})")

    notes_path = Path(args.notes_file) if args.notes_file else ROOT / "README.md"
    notes_title = ver
    if notes_path.is_file():
        notes_title = next((ln.lstrip("# ").strip() for ln in notes_path.read_text(encoding="utf-8").splitlines() if ln.strip()), ver)

    publish = ROOT / "dist" / f"publish-{ver}"
    repo = publish / "repo"
    work_dir = publish / "work"
    base = Path(args.publish_base) if args.publish_base else ROOT / "dist" / f"publish-{prev}/repo"
    acumen = matrix / "acumen"
    release = ROOT / "dist" / f"release-{ver}"
    manifest_path = work_dir / "archive-manifest.json"
    host_gz_path = work_dir / "host-gz.gz"
    changed: list[Path] = []
    host_gz_info = None

    # ---- Forge 2030 流水线：gz/patch 预处理与 TUF 签名并行；publish-core/pack/deploy 三路并行 ----
    cloud_mode = args.cloud_mode or os.environ.get("ACUMEN_CLOUD_MODE", "auto")
    forge_report = None
    if not args.dry_run:
        shas = update_install_default(ver)
        t_tuf = time.perf_counter()
        if publish.exists():
            shutil.rmtree(publish)
        work_dir.mkdir(parents=True)
        if (base / "metadata").is_dir():
            shutil.copytree(base / "metadata", repo / "metadata")
        if not (repo / "metadata/1.targets.json").is_file():
            run([str(acumen), "repo", "init", "--dir", str(repo)], capture=True)
        changed = changed_packages(matrix, repo, prev_matrix if prev_matrix.is_dir() else None)
        pool = concurrent.futures.ThreadPoolExecutor(max_workers=6)
        try:
            # 1) 并行启动：核心单成员 gzip（单线程最耗时） + 云端二进制补丁预计算
            gz_fut = pool.submit(forge_archive.write_gzip_single, acumen, host_gz_path, forge_archive.CORE_GZ_LEVEL)
            patch_fut = None
            if not args.skip_cloud and cloud_mode in ("auto", "forge"):
                patch_fut = pool.submit(
                    forge_cloud.prepare_binary_patches, version=ver, prev=prev, matrix=matrix,
                    prev_repo=base if base.is_dir() else None,
                    prev_matrix=prev_matrix if prev_matrix.is_dir() else None,
                    work_dir=work_dir / "forge", changed_apkgs=changed)
            # 2) 主线程做轻量的包/控制台签名发布与 zstd 侧车（与 gzip/补丁重叠）
            if changed:
                run([str(acumen), "repo", "publish", "--dir", str(repo), *[str(p) for p in changed]], capture=True)
            run([str(acumen), "repo", "publish-console", "--dir", str(repo), "--assets", str(matrix / "console-assets"), "--version", ver], capture=True)
            zst_files = generate_console_zst(repo, ver)
            host_gz_info = gz_fut.result()
            gz_secs = round(time.perf_counter() - t_tuf, 3)
            # 3) 三路并行：核心 TUF 发布 / 归档打包 / 本机原子部署
            fcore = pool.submit(run, [str(acumen), "repo", "publish-core", "--dir", str(repo), "--binary", str(acumen),
                                      "--binary-gz", str(host_gz_path), "--version", ver, "--notes", notes_title], capture=True)
            fpack = None if args.skip_pack else pool.submit(_pack_local, ver, matrix, release, host_gz_path, manifest_path, notes_path, args.jobs)
            fdeploy = None if args.skip_deploy else pool.submit(_deploy_local, ver, acumen, matrix, changed)
            fcore.result()
            timings["tuf"] = round(time.perf_counter() - t_tuf, 3)
            print(f"[release] tuf {timings['tuf']}s (changed plugins: {[p.stem for p in changed] or 'none'}, console zst {len(zst_files)}, host-gz {gz_secs}s)")
            pack_secs = None
            if fpack is not None:
                pack_secs = fpack.result()
                shutil.copy2(ROOT / "install.sh", release / "install.sh")
                if notes_path.is_file():
                    shutil.copy2(notes_path, release / "notes.md")
                timings["pack"] = pack_secs
                print(f"[release] pack {pack_secs}s -> {release} (install.sh {shas[:12]})")
            deploy_secs = None
            if fdeploy is not None:
                deploy_secs = fdeploy.result()
                timings["deploy"] = deploy_secs
                print(f"[release] deploy {deploy_secs}s")

            # 4) 云端发布：补丁已提前算好，pack 完成后只做 plan 收尾 + 增量上传/云端重建
            if not args.skip_cloud:
                t_cloud = time.perf_counter()
                if cloud_mode in ("auto", "forge"):
                    try:
                        prepared = patch_fut.result() if patch_fut is not None else None
                        t_prep = time.perf_counter()
                        prep = forge_cloud.prepare_forge(
                            version=ver, prev=prev, matrix=matrix, publish_repo=repo, release=release,
                            prev_repo=base if base.is_dir() else None,
                            prev_matrix=prev_matrix if prev_matrix.is_dir() else None,
                            work_dir=work_dir / "forge", changed_apkgs=changed, manifest_path=manifest_path,
                            host_gz_info=host_gz_info, jobs=None, prepared_binaries=prepared)
                        t_prep_done = time.perf_counter()
                        forge_report = forge_cloud.execute_forge_ssh(prep, host="bot", remote_root=args.remote_root or forge_cloud.REMOTE_ROOT)
                        t_forge_done = time.perf_counter()
                        caddy = apply_cloud_caddy(ver)
                        timings["cloud"] = round(time.perf_counter() - t_cloud, 3)
                        forge_report["client"]["prepare_tail_secs"] = round(t_prep_done - t_prep, 3)
                        forge_report["client"]["ssh_secs"] = round(t_forge_done - t_prep_done, 3)
                        forge_report["caddy"] = caddy
                        forge_report["prepatch_secs"] = prepared.get("timings", {}).get("patches_total") if prepared else None
                        print(f"[release] cloud {timings['cloud']}s [forge] upload {prep['uploaded_bytes'] / 1e6:.2f}MB/"
                              f"{prep['uploaded_files']} files, remote {forge_report.get('total_secs')}s, "
                              f"archives {[(a['rel'].split('-' + ver)[-1], a['secs'], a['cache_hits']) for a in forge_report.get('archives', [])]}, caddy: {caddy}")
                    except Exception as exc:  # noqa: BLE001
                        if cloud_mode == "forge":
                            raise
                        print(f"[release] forge 路径失败，回退全量上传：{exc}", flush=True)
                        cloud_mode = "legacy"
                if cloud_mode == "legacy":
                    t_leg = time.perf_counter()
                    r = subprocess.run([sys.executable, "scripts/publish_repo.py", "bot", str(repo),
                                        "--skip-identical", str(base), "--allow-missing-targets"],
                                       cwd=ROOT, capture_output=True, text=True)
                    if r.returncode != 0:
                        sys.stderr.write(r.stdout[-2000:] + "\n" + r.stderr[-3000:] + "\n")
                        raise SystemExit("publish_repo failed")
                    print("[release] " + (r.stdout.strip().splitlines()[-1] if r.stdout.strip() else "repo published"))
                    extras = upload_extras(ver, release)
                    caddy = apply_cloud_caddy(ver)
                    timings["cloud"] = round(time.perf_counter() - t_leg, 3)
                    print(f"[release] cloud {timings['cloud']}s [legacy] (extras: {', '.join(extras)}, caddy: {caddy})")
        finally:
            pool.shutdown(wait=True)

    save_file_hash_cache()
    total = round(time.perf_counter() - t_all, 3)
    report["stages"] = timings
    report["total_secs"] = total
    report["changed_packages"] = [p.name for p in changed] if not args.dry_run else []
    report["cloud_mode"] = cloud_mode if not args.dry_run else "dry-run"
    if forge_report is not None:
        report["forge"] = {k: forge_report.get(k) for k in
                           ("total_secs", "phases", "uploaded_bytes", "uploaded_files", "targets",
                            "console_files", "archives", "core_gz", "client", "caddy") if k in forge_report}
    print(f"[release] total {total}s")
    if not args.dry_run:
        report_dir = Path(os.environ.get("ACUMEN_REPORT_DIR", ROOT / ".work" / "reports"))
        report_dir.mkdir(parents=True, exist_ok=True)
        out = report_dir / f"release-fast-{ver}.json"
        out.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def cmd_github(args):
    ver = args.version
    release = ROOT / "dist" / f"release-{ver}"
    assets = sorted(p for p in release.iterdir() if p.is_file() and not p.name.endswith("pack-release-meta.json"))
    notes = Path(args.notes_file) if args.notes_file else release / "notes.md"
    title = args.title or f"知微 Acumen {ver}"
    cmd = ["gh", "release", "create", f"v{ver}", *[str(p) for p in assets], "--title", title, "--notes-file", str(notes)]
    r = subprocess.run(cmd, cwd=ROOT, text=True)
    if r.returncode != 0:
        raise SystemExit("gh release create failed")
    print(f"[github] released v{ver} with {len(assets)} assets")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    b = sub.add_parser("build")
    b.add_argument("--profile", default="fast", choices=["fast", "release", "lto"])
    b.add_argument("--only", default="")
    b.add_argument("--all", action="store_true")
    b.set_defaults(func=cmd_build)

    r = sub.add_parser("release")
    r.add_argument("--version", required=True)
    r.add_argument("--prev", required=True)
    r.add_argument("--profile", default="fast", choices=["fast", "release", "lto"])
    r.add_argument("--features", default="")
    r.add_argument("--notes-file", default="")
    r.add_argument("--publish-base", default="")
    r.add_argument("--cloud-mode", default="", choices=["", "auto", "forge", "legacy"])
    r.add_argument("--remote-root", default="", help="覆盖云端镜像仓库根目录（演练/测试用）")
    r.add_argument("--jobs", type=int, default=0)
    r.add_argument("--skip-build", action="store_true")
    r.add_argument("--skip-pack", action="store_true")
    r.add_argument("--skip-cloud", action="store_true")
    r.add_argument("--skip-deploy", action="store_true")
    r.add_argument("--dry-run", action="store_true")
    r.set_defaults(func=cmd_release)

    g = sub.add_parser("github")
    g.add_argument("--version", required=True)
    g.add_argument("--notes-file", default="")
    g.add_argument("--title", default="")
    g.set_defaults(func=cmd_github)

    args = ap.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
