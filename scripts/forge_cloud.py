#!/usr/bin/env python3
"""Forge 2030 云端发布客户端：只上传「不可推导的最小增量」，云端重建大归档并原子发布。

流程：
  prepare_forge(...)  -> 生成 plan.json + upload/（宿主/插件 zstd 补丁、签名元数据、小文件）
  execute_forge_ssh(...) -> 打包 payload 经 ssh stdin 投递到镜像主机，云端 forge_server.py
                            重建全部大文件、校验哈希后原子发布，返回 JSON 报告
  execute_forge_local(...) -> 同一套服务端脚本在本机隔离目录重放（离屏/后台验证用）
"""
from __future__ import annotations

import gzip
import hashlib
import io
import json
import os
import shlex
import shutil
import subprocess
import tarfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCHEMA = "acumen-forge-plan/v1"
REMOTE_ROOT = "/var/www/bot-updates/acumen-v3"


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fp:
        for b in iter(lambda: fp.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def target_filename(manifest: dict) -> str:
    pl = manifest["platform"]
    return (f"{manifest['id']}-{manifest['version']}-e{manifest.get('version_epoch', 1)}-"
            f"{pl['os']}-{pl['arch']}-{pl['abi']}.apkg")


def zstd_patch(base: Path, new: Path, patch: Path, level: int | None = None) -> dict | None:
    level = int(level or os.environ.get("ACUMEN_PATCH_LEVEL", "10"))
    patch.parent.mkdir(parents=True, exist_ok=True)
    cmd = ["zstd", "-q", f"--patch-from={base}", f"-{level}", "-f", str(new), "-o", str(patch), "--no-progress"]
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return {"size": patch.stat().st_size, "sha256": sha256_file(patch)}


class UploadDir:
    def __init__(self, root: Path, clean: bool = True):
        self.root = Path(root)
        if clean and self.root.exists():
            shutil.rmtree(self.root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.meta: dict[str, dict] = {}

    def add_file(self, src: Path, rel: str) -> dict:
        dest = self.root / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dest)
        st = dest.stat()
        info = {"sha256": sha256_file(dest), "size": st.st_size}
        self.meta[rel] = info
        return info

    def add_bytes(self, data: bytes, rel: str) -> dict:
        dest = self.root / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        info = {"sha256": sha256_bytes(data), "size": len(data)}
        self.meta[rel] = info
        return info

    def register(self, rel: str) -> dict:
        dest = self.root / rel
        info = {"sha256": sha256_file(dest), "size": dest.stat().st_size}
        self.meta[rel] = info
        return info


def _prev_host_raw(prev: str, prev_repo: Path | None, prev_matrix: Path | None, work_dir: Path):
    """返回 (raw_path, sha256) 或 (None, None)。"""
    if prev_matrix and (prev_matrix / "acumen").is_file():
        p = prev_matrix / "acumen"
        return p, sha256_file(p)
    if prev_repo:
        core_dir = prev_repo / "core" / prev
        if (core_dir / "core.json").is_file():
            signed = json.loads((core_dir / "core.json").read_text(encoding="utf-8")).get("signed", {})
            fname = signed.get("filename")
            gz = core_dir / fname if fname else None
            if gz and gz.is_file():
                out = work_dir / f"prev-host-{prev}.bin"
                with gzip.open(gz, "rb") as fin, open(out, "wb") as fout:
                    shutil.copyfileobj(fin, fout)
                return out, sha256_file(out)
    return None, None


def prepare_binary_patches(*, version: str, prev: str, matrix: Path, prev_repo: Path | None,
                           prev_matrix: Path | None, work_dir: Path, changed_apkgs: list[Path],
                           progress=print) -> dict:
    """只生成二进制补丁/上传文件（可提前与 TUI/pack 并行执行）。"""
    t0 = time.perf_counter()
    matrix, work_dir = Path(matrix), Path(work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    upload_dir = UploadDir(work_dir / "upload", clean=True)

    def host_task():
        t = time.perf_counter()
        host_src = matrix / "acumen"
        host_sha = sha256_file(host_src)
        host_size = host_src.stat().st_size
        prev_raw, prev_sha = _prev_host_raw(prev, prev_repo, prev_matrix, work_dir)
        prev_core_rel = f"core/{prev}/acumen-{prev}-android-aarch64.gz"
        if prev_repo:
            pj = prev_repo / "core" / prev / "core.json"
            if pj.is_file():
                fn = json.loads(pj.read_text(encoding="utf-8")).get("signed", {}).get("filename")
                if fn:
                    prev_core_rel = f"core/{prev}/{fn}"
        host_spec = {"sha256": host_sha, "size": host_size}
        if prev_raw and prev_sha == host_sha:
            host_spec.update({"op": "reuse", "from": prev_core_rel, "base_encoding": "gzip", "base_sha256": prev_sha})
            note = "host reuse"
        elif prev_raw and prev_sha:
            patch_path = upload_dir.root / "host.patch.zst"
            pinfo = zstd_patch(prev_raw, host_src, patch_path)
            if pinfo and pinfo["size"] < host_size * 0.95:
                host_spec.update({"op": "patch", "base": prev_core_rel, "base_encoding": "gzip",
                                  "base_sha256": prev_sha, "patch": "host.patch.zst"})
                note = f"host patch {pinfo['size'] / 1e6:.2f}MB"
            else:
                info = upload_dir.add_file(host_src, "host.bin")
                host_spec.update({"op": "upload", "file": "host.bin"})
                note = f"host full {info['size'] / 1e6:.2f}MB"
        else:
            info = upload_dir.add_file(host_src, "host.bin")
            host_spec.update({"op": "upload", "file": "host.bin"})
            note = f"host full {info['size'] / 1e6:.2f}MB"
        return host_spec, note, round(time.perf_counter() - t, 3)

    def targets_task():
        t = time.perf_counter()
        target_specs = []
        notes = []
        for pkg in changed_apkgs:
            pkg = Path(pkg)
            feature = pkg.stem
            mf = json.loads((matrix / "manifests" / f"{feature}.json").read_text(encoding="utf-8"))
            fname = target_filename(mf)
            sha = sha256_file(pkg)
            size = pkg.stat().st_size
            spec = {"filename": fname, "sha256": sha, "size": size}
            base_raw = None
            base_fname = None
            base_sha = None
            if prev_matrix:
                cand = Path(prev_matrix) / "packages" / f"{feature}.apkg"
                pmf_path = Path(prev_matrix) / "manifests" / f"{feature}.json"
                if cand.is_file() and pmf_path.is_file():
                    pmf = json.loads(pmf_path.read_text(encoding="utf-8"))
                    base_raw = cand
                    base_fname = target_filename(pmf)
                    base_sha = sha256_file(cand)
            patched = False
            if base_raw and base_sha and base_sha != sha:
                patch_rel = f"targets/{feature}.patch.zst"
                pinfo = zstd_patch(base_raw, pkg, upload_dir.root / patch_rel)
                if pinfo and pinfo["size"] < size * 0.9:
                    spec.update({"op": "patch", "base": f"targets/{base_sha}.{base_fname}",
                                 "base_sha256": base_sha, "patch": patch_rel})
                    notes.append(f"{feature} patch {pinfo['size'] / 1e6:.2f}MB")
                    patched = True
            elif base_raw and base_sha == sha:
                spec.update({"op": "reuse", "from": f"targets/{base_sha}.{base_fname}", "base_sha256": base_sha})
                patched = True
                notes.append(f"{feature} reuse")
            if not patched:
                rel = f"targets/{feature}.apkg"
                info = upload_dir.add_file(pkg, rel)
                spec.update({"op": "upload", "file": rel})
                notes.append(f"{feature} full {info['size'] / 1e6:.2f}MB")
            target_specs.append(spec)
        return target_specs, notes, round(time.perf_counter() - t, 3)

    with ThreadPoolExecutor(max_workers=2) as pool:
        hf = pool.submit(host_task)
        tf = pool.submit(targets_task)
        host_spec, host_note, host_secs = hf.result()
        target_specs, target_notes, target_secs = tf.result()
    notes = [host_note] + target_notes
    timings = {"host_patch": host_secs, "targets_patch": target_secs,
               "patches_total": round(time.perf_counter() - t0, 3)}
    progress(f"[forge] patches ({timings['patches_total']}s): {', '.join(notes) or 'none'}")
    return {"host": host_spec, "targets": target_specs, "notes": notes, "timings": timings}


def prepare_forge(*, version: str, prev: str, matrix: Path, publish_repo: Path, release: Path,
                  prev_repo: Path | None, prev_matrix: Path | None, work_dir: Path,
                  changed_apkgs: list[Path], manifest_path: Path, host_gz_info: dict,
                  jobs: int | None = None, progress=print, prepared_binaries: dict | None = None) -> dict:
    t0 = time.perf_counter()
    matrix, publish_repo, release, work_dir = Path(matrix), Path(publish_repo), Path(release), Path(work_dir)
    work_dir.mkdir(parents=True, exist_ok=True)
    if prepared_binaries is None:
        prepared_binaries = prepare_binary_patches(
            version=version, prev=prev, matrix=matrix, prev_repo=prev_repo,
            prev_matrix=prev_matrix, work_dir=work_dir, changed_apkgs=changed_apkgs, progress=progress)
    upload_dir = UploadDir(work_dir / "upload", clean=False)
    host_spec = prepared_binaries["host"]
    target_specs = prepared_binaries["targets"]
    uploaded_notes = list(prepared_binaries.get("notes", []))
    timings = dict(prepared_binaries.get("timings", {}))
    host_sha = host_spec["sha256"]

    # ---- 3. 控制台资源（与上一版逐文件比较：相同则云端复制） ----
    t = time.perf_counter()
    console_dir = publish_repo / "console" / version
    prev_console_dir = (prev_repo / "console" / prev) if prev_repo else None
    console_files = []
    for p in sorted(console_dir.rglob("*"), key=lambda q: q.as_posix()):
        if not p.is_file():
            continue
        rel = p.relative_to(console_dir).as_posix()
        sha = sha256_file(p)
        size = p.stat().st_size
        spec = {"rel": rel, "sha256": sha, "size": size}
        prev_p = (prev_console_dir / rel) if prev_console_dir else None
        if prev_p and prev_p.is_file() and prev_p.stat().st_size == size and sha256_file(prev_p) == sha:
            spec.update({"op": "copy", "from": f"console/{prev}/{rel}"})
        else:
            urel = f"console/{rel}"
            upload_dir.add_file(p, urel)
            spec.update({"op": "upload", "file": urel})
        console_files.append(spec)
    if not console_files:
        raise RuntimeError(f"missing console files in {console_dir}")
    timings["console_plan"] = round(time.perf_counter() - t, 3)

    # ---- 4. 核心 gzip 元数据 ----
    core_dir = publish_repo / "core" / version
    core_json_path = core_dir / "core.json"
    core_json_bytes = core_json_path.read_bytes()
    core_signed = json.loads(core_json_bytes.decode("utf-8"))["signed"]
    gz_name = core_signed["filename"]
    gz_sha = core_signed["sha256"]
    gz_size = int(core_signed["size"])
    local_gz = core_dir / gz_name
    if not local_gz.is_file() or sha256_file(local_gz) != gz_sha:
        raise RuntimeError("local core gz missing or hash mismatch")
    if core_signed.get("binary_sha256") != host_sha:
        raise RuntimeError("core.json binary_sha256 mismatch")
    core_spec = {
        "version": version, "gz_name": gz_name, "gz_sha256": gz_sha, "gz_size": gz_size,
        "core_json": {"file": "core/core.json", **upload_dir.add_bytes(core_json_bytes, "core/core.json")},
    }

    # ---- 5. 静态文件：latest.json + extras ----
    static_files = []
    for rel in ("console/latest.json", "core/latest.json"):
        p = publish_repo / rel
        if not p.is_file():
            raise RuntimeError(f"missing {rel} in publish repo")
        urel = "static/console-latest.json" if rel.startswith("console/") else "static/core-latest.json"
        static_files.append({"rel": rel, "file": urel, **upload_dir.add_file(p, urel)})
    for name in ("install.sh", "notes.md", "SHA256SUMS", f"SHA256SUMS-{version}.txt"):
        p = release / name
        if not p.is_file():
            continue
        urel = f"static/{name}"
        static_files.append({"rel": name, "file": urel, **upload_dir.add_file(p, urel)})
    # 归档清单所需的 build-meta.json
    bm = matrix / "build-meta.json"
    if bm.is_file():
        upload_dir.add_file(bm, "build-meta.json")

    # ---- 6. TUF 元数据（只上传新/变更文件） ----
    t = time.perf_counter()
    meta_dir = publish_repo / "metadata"
    prev_meta_dir = (prev_repo / "metadata") if prev_repo else None
    metadata = []
    ts_spec = None
    for p in sorted(meta_dir.iterdir(), key=lambda q: q.name):
        if not p.is_file():
            continue
        data = p.read_bytes()
        prev_p = (prev_meta_dir / p.name) if prev_meta_dir else None
        if prev_p and prev_p.is_file() and prev_p.read_bytes() == data:
            continue
        rel = f"metadata/{p.name}"
        urel = f"metadata/{p.name}"
        info = upload_dir.add_bytes(data, urel)
        spec = {"rel": rel, "file": urel, "sha256": info["sha256"], "size": info["size"]}
        if p.name == "timestamp.json":
            ts_spec = spec
        else:
            metadata.append(spec)
    if ts_spec is not None:
        metadata.append(ts_spec)
    timings["metadata_plan"] = round(time.perf_counter() - t, 3)

    # ---- 7. 归档成员清单（core / offline）翻译为云端 ref ----
    manifest = json.loads(Path(manifest_path).read_text(encoding="utf-8"))
    pkg_meta = json.loads((release / "pack-release-meta.json").read_text(encoding="utf-8"))
    archives = []
    for arch in manifest["archives"]:
        rel = arch["rel"]
        if not (rel.endswith("-core.tar.gz") or rel.endswith("-offline.tar.gz")):
            continue
        lf = release / rel
        if not lf.is_file() or sha256_file(lf) != arch["sha256"] or lf.stat().st_size != arch["size"]:
            raise RuntimeError(f"release archive mismatch vs manifest: {rel}")
        if pkg_meta.get(rel, {}).get("sha256") not in (None, arch["sha256"]):
            raise RuntimeError(f"pack-release-meta mismatch for {rel}")
        top = rel[: -len(".tar.gz")]
        entries = []
        for e in arch["entries"]:
            et = e.get("type", "file")
            if et == "dir":
                entries.append({"name": e["name"], "type": "dir"})
                continue
            if et == "bytes":
                entries.append({"name": e["name"], "type": "bytes", "data": e["data"], "mode": e.get("mode", 0o644)})
                continue
            name = e["name"]
            if name == f"{top}/acumen":
                ref = {"kind": "host"}
            elif name == f"{top}/build-meta.json":
                ref = {"kind": "upload", "path": "build-meta.json"}
            elif name.startswith(f"{top}/packages/") and name.endswith(".apkg"):
                feature = Path(name).stem
                mf = json.loads((matrix / "manifests" / f"{feature}.json").read_text(encoding="utf-8"))
                ref = {"kind": "target", "sha256": e["sha256"], "filename": target_filename(mf)}
            elif name.startswith(f"{top}/console-assets/"):
                crel = name[len(f"{top}/console-assets/"):]
                ref = {"kind": "console", "rel": crel}
            else:
                raise RuntimeError(f"unmapped archive member: {name}")
            entries.append({"name": name, "type": "file", "sha256": e["sha256"], "size": e["size"],
                            "mode": e.get("mode", 0o644), "ref": ref})
        archives.append({"rel": rel, "sha256": arch["sha256"], "size": arch["size"], "entries": entries})

    uploads = {}
    for p in sorted(upload_dir.root.rglob("*")):
        if p.is_file():
            rel = p.relative_to(upload_dir.root).as_posix()
            uploads[rel] = {"sha256": sha256_file(p), "size": p.stat().st_size}
    plan = {
        "schema": SCHEMA,
        "version": version,
        "prev": prev,
        "mtime": 1767225600,
        "chunk_bytes": 4 * 1024 * 1024,
        "gzip_level": 6,
        "core_gz_level": 5,
        "format": "forge-gzip-v1",
        "jobs": int(jobs or os.cpu_count() or 2),
        "uploads": uploads,
        "host": host_spec,
        "targets": target_specs,
        "console": {"version": version, "files": console_files},
        "core": core_spec,
        "static_files": static_files,
        "metadata": metadata,
        "archives": archives,
    }
    plan_path = work_dir / "plan.json"
    plan_path.write_text(json.dumps(plan, ensure_ascii=False, indent=2), encoding="utf-8")
    uploaded_bytes = sum(v["size"] for v in uploads.values())
    timings["prepare_total"] = round(time.perf_counter() - t0, 3)
    summary = {
        "plan": plan, "plan_path": str(plan_path), "upload_dir": str(upload_dir.root),
        "work_dir": str(work_dir), "uploaded_bytes": uploaded_bytes,
        "uploaded_files": len(uploads), "notes": uploaded_notes, "timings": timings,
    }
    progress(f"[forge] plan: {len(uploads)} uploads, {uploaded_bytes / 1e6:.2f}MB "
             f"({', '.join(uploaded_notes) or 'no binary upload'}), "
             f"archives {[a['rel'] for a in archives]}")
    return summary


def _payload_tar(plan_path: Path, upload_dir: Path) -> bytes:
    buf = io.BytesIO()
    now = 0
    with tarfile.open(fileobj=buf, mode="w", format=tarfile.USTAR_FORMAT) as tf:
        def add_bytes(name: str, data: bytes):
            ti = tarfile.TarInfo(name)
            ti.size = len(data)
            ti.mode = 0o644
            ti.mtime = now
            ti.uid = 0
            ti.gid = 0
            ti.uname = ""
            ti.gname = ""
            tf.addfile(ti, io.BytesIO(data))

        add_bytes("forge_server.py", (ROOT / "scripts/forge_server.py").read_bytes())
        add_bytes("forge_archive.py", (ROOT / "scripts/forge_archive.py").read_bytes())
        add_bytes("plan.json", Path(plan_path).read_bytes())
        for p in sorted(Path(upload_dir).rglob("*")):
            if p.is_file():
                rel = p.relative_to(upload_dir).as_posix()
                ti = tarfile.TarInfo(f"upload/{rel}")
                ti.size = p.stat().st_size
                ti.mode = 0o644
                ti.mtime = now
                ti.uid = 0
                ti.gid = 0
                ti.uname = ""
                ti.gname = ""
                with open(p, "rb") as fp:
                    tf.addfile(ti, fp)
    return buf.getvalue()


class ForgeError(RuntimeError):
    pass


def execute_forge_ssh(prep: dict, host: str = "bot", remote_root: str = REMOTE_ROOT, timeout: int = 600) -> dict:
    t0 = time.perf_counter()
    payload = _payload_tar(Path(prep["plan_path"]), Path(prep["upload_dir"]))
    t_payload = time.perf_counter()
    script = (
        'set -eu\n'
        'root="$1"\n'
        'parent=$(dirname "$root")\n'
        'tmp=$(mktemp -d "$parent/.forge.XXXXXXXX")\n'
        'trap \'rm -rf "$tmp"\' EXIT HUP INT TERM\n'
        'tar -xf - -C "$tmp"\n'
        'python3 "$tmp/forge_server.py" "$root" "$tmp"\n'
    )
    cmd = ["ssh", "-oBatchMode=yes", "-oConnectTimeout=10", "--", host,
           f"sh -c {shlex.quote(script)} _ {shlex.quote(remote_root)}"]
    t_up = time.perf_counter()
    r = subprocess.run(cmd, input=payload, capture_output=True, timeout=timeout)
    t_done = time.perf_counter()
    out = r.stdout.decode("utf-8", "replace").strip()
    if r.returncode != 0:
        err = r.stderr.decode("utf-8", "replace")[-1200:]
        raise ForgeError(f"remote forge failed (rc={r.returncode}): {err or out[-600:]}")
    report = None
    for line in reversed(out.splitlines()):
        line = line.strip()
        if line.startswith("{"):
            try:
                report = json.loads(line)
                break
            except Exception:
                continue
    if not report or not report.get("ok"):
        raise ForgeError(f"remote forge returned no ok report: {out[-600:]}")
    report["client"] = {
        "payload_bytes": len(payload),
        "payload_secs": round(t_up - t_payload, 3),
        "ssh_secs": round(t_done - t_up, 3),
        "total_secs": round(t_done - t0, 3),
    }
    return report


def execute_forge_local(prep: dict, fake_repo_root: Path, work_root: Path | None = None) -> dict:
    """在本机隔离目录重放服务端脚本（不触网，用于离屏/后台验证与演练）。"""
    work_root = Path(work_root) if work_root else Path(prep["work_dir"]).parent / "forge-local-run"
    if work_root.exists():
        shutil.rmtree(work_root)
    work_root.mkdir(parents=True)
    shutil.copyfile(ROOT / "scripts/forge_server.py", work_root / "forge_server.py")
    shutil.copyfile(ROOT / "scripts/forge_archive.py", work_root / "forge_archive.py")
    shutil.copyfile(prep["plan_path"], work_root / "plan.json")
    shutil.copytree(prep["upload_dir"], work_root / "upload")
    t0 = time.perf_counter()
    env = os.environ.copy()
    cache_root = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
    env.setdefault("ACUMEN_FORGE_CACHE", str(cache_root / "forge-cache" / "v1"))
    r = subprocess.run(["python3", str(work_root / "forge_server.py"), str(fake_repo_root), str(work_root)],
                       capture_output=True, text=True, timeout=600, env=env)
    if r.returncode != 0:
        raise ForgeError(f"local forge simulation failed: {r.stderr[-1200:]}")
    report = None
    for line in reversed(r.stdout.strip().splitlines()):
        if line.strip().startswith("{"):
            report = json.loads(line.strip())
            break
    if not report or not report.get("ok"):
        raise ForgeError("local forge simulation returned no ok report")
    report["client"] = {"simulated": True, "total_secs": round(time.perf_counter() - t0, 3)}
    return report
