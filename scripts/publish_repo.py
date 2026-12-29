#!/usr/bin/env python3
"""Publish a verified Acumen 3.0 TUF repo to the isolated /bot-updates/acumen-v3/ tree.

Order: upload immutable targets and versioned metadata, verify hashes, then atomically switch timestamp.json.
Never touches /bot-updates/acumen/ (v1) or any release latest marker.
"""
import argparse, hashlib, io, json, os, shlex, subprocess, sys, tarfile, tempfile
from pathlib import Path

ROOT = "/var/www/bot-updates/acumen-v3"
INSTALL = r'''
set -eu
umask 022
root="$1"
mkdir -p "$root"
cd "$root"
exec 9>.publish.lock
flock -x 9
tmp=$(mktemp -d .incoming.XXXXXXXX)
trap 'rm -rf "$tmp"' EXIT
tar -xf - -C "$tmp"
(cd "$tmp" && sha256sum --check --strict SHA256SUMS)
find "$tmp" -type f ! -name SHA256SUMS ! -name timestamp.json | while IFS= read -r f; do
  rel=$(printf '%s' "$f" | sed "s|^$tmp/||")
  mkdir -p "$(dirname "$rel")"
  case "$rel" in
    console/latest.json|core/latest.json|metadata/*)
      cp "$f" "$rel.new" && mv -f "$rel.new" "$rel"
      continue;;
  esac
  if [ -e "$rel" ]; then
    cmp -s "$f" "$rel" || { echo "conflict on immutable file: $rel" >&2; exit 1; }
  else
    cp "$f" "$rel.new" && mv "$rel.new" "$rel"
  fi
done
if [ -f "$tmp/metadata/timestamp.json" ]; then
  cp "$tmp/metadata/timestamp.json" metadata/timestamp.json.new
  mv -f metadata/timestamp.json.new metadata/timestamp.json
fi
'''

def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()

def collect(repo: Path) -> dict:
    files = {}
    for p in sorted(repo.rglob("*")):
        if p.is_file():
            rel = p.relative_to(repo).as_posix()
            if rel.startswith(".") or rel == "metadata/timestamp.json":
                continue
            files[rel] = p.read_bytes()
    ts = repo / "metadata/timestamp.json"
    if not ts.exists():
        raise SystemExit("missing metadata/timestamp.json")
    files["metadata/timestamp.json"] = ts.read_bytes()
    return files

def validate(files: dict, allow_missing_targets: bool = False) -> None:
    for rel in files:
        if rel.startswith("/") or ".." in Path(rel).parts:
            raise SystemExit(f"unsafe path {rel}")
    ts = json.loads(files["metadata/timestamp.json"])
    if ts.get("signed", {}).get("_type") != "timestamp":
        raise SystemExit("timestamp metadata has wrong type")
    snap_meta = ts["signed"]["meta"]["snapshot.json"]
    snap_name = f"metadata/{snap_meta['version']}.snapshot.json"
    if digest(files[snap_name]) != snap_meta["hashes"]["sha256"]:
        raise SystemExit("snapshot hash mismatch")
    snap = json.loads(files[snap_name])
    tgt_meta = snap["signed"]["meta"]["targets.json"]
    tgt_name = f"metadata/{tgt_meta['version']}.targets.json"
    if digest(files[tgt_name]) != tgt_meta["hashes"]["sha256"]:
        raise SystemExit("targets hash mismatch")
    tgt = json.loads(files[tgt_name])
    for name, entry in tgt["signed"]["targets"].items():
        sha = entry["hashes"]["sha256"]
        path = f"targets/{sha}.{entry['custom']['filename']}"
        if path not in files:
            if allow_missing_targets:
                continue
            raise SystemExit(f"missing target {path}")
        if digest(files[path]) != sha:
            raise SystemExit(f"target hash mismatch {path}")

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("host")
    ap.add_argument("repo", type=Path)
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--skip-identical", default="", help="已从线上同步的本地基线目录；与基线字节相同的文件不再重复上传（仍逐项校验）")
    ap.add_argument("--allow-missing-targets", action="store_true", help="增量发布：仅校验本地已有的 target 文件；线上旧 target 保持不变（配合已从线上拉回的基线 metadata 使用）")
    args = ap.parse_args()
    files = collect(args.repo)
    validate(files, allow_missing_targets=args.allow_missing_targets)
    if args.skip_identical:
        base = Path(args.skip_identical)
        before = len(files)
        files = {rel: data for rel, data in files.items() if not ((base / rel).is_file() and (base / rel).read_bytes() == data)}
        print(f"skip {before - len(files)} unchanged base files; uploading {len(files)} files")
    if not files:
        print("nothing to publish")
        return 0
    checksums = "".join(f"{digest(data)}  {rel}\n" for rel, data in sorted(files.items())).encode()
    with tempfile.TemporaryFile() as stream:
        with tarfile.open(mode="w", fileobj=stream) as tar:
            for rel, data in (files | {"SHA256SUMS": checksums}).items():
                info = tarfile.TarInfo(rel); info.size = len(data); info.mode = 0o644
                tar.addfile(info, io.BytesIO(data))
        stream.seek(0)
        cmd = shlex.join(["sh", "-c", INSTALL, "publish", ROOT])
        if args.dry_run:
            print(f"would publish {len(files)} files to {args.host}:{ROOT}")
            print(checksums.decode(), end="")
            return 0
        subprocess.run(["ssh", "-oBatchMode=yes", "-oConnectTimeout=10", "--", args.host, cmd], stdin=stream, check=True)
    print(f"Published {len(files)} files to {args.host}:{ROOT}")
    return 0

if __name__ == "__main__":
    sys.exit(main())
