#!/usr/bin/env python3
"""阿里云静态镜像发布核验（通用版）：TUF 元数据链、目标包、控制台资源、核心包、extras 与历史保留。"""
import argparse, hashlib, json, ssl, time, urllib.request
from pathlib import Path

BASE = "https://120.26.241.127/bot-updates/acumen-v3/"
ctx = ssl._create_unverified_context()


def sha(b):
    return hashlib.sha256(b).hexdigest()


def fsha(p: Path):
    return sha(p.read_bytes())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--version", required=True)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--release", required=True)
    ap.add_argument("--matrix", default="")
    ap.add_argument("--baseline-repo", default="")
    ap.add_argument("--out", default="")
    ap.add_argument("--base", default=BASE)
    args = ap.parse_args()
    V = args.version
    REPO = Path(args.repo)
    REL = Path(args.release)
    base = args.base
    checks = []

    def add(name, ok, detail=None):
        checks.append({"name": name, "ok": bool(ok), "detail": str(detail)[:400] if detail is not None else None})

    def req(path, headers=None):
        r = urllib.request.Request(base + path, headers=headers or {})
        with urllib.request.urlopen(r, timeout=30, context=ctx) as resp:
            return resp.status, {k.lower(): v for k, v in resp.headers.items()}, resp.read()

    def head(path, headers=None):
        r = urllib.request.Request(base + path, headers=headers or {}, method="HEAD")
        with urllib.request.urlopen(r, timeout=30, context=ctx) as resp:
            return resp.status, {k.lower(): v for k, v in resp.headers.items()}

    # latest markers
    for k in ("console", "core"):
        st, h, b = req(f"{k}/latest.json")
        d = json.loads(b)
        add(f"{k}_latest_version", d.get("version") == V and d.get("path") == f"{k}/{V}", d)
        add(f"{k}_latest_no_cache", "no-cache" in h.get("cache-control", ""), h.get("cache-control"))

    # TUF chain
    ts = json.loads((REPO / "metadata/timestamp.json").read_text())
    ver = ts["signed"]["version"]
    st, h, b = req("metadata/timestamp.json")
    add("timestamp_hash_matches_local", sha(b) == fsha(REPO / "metadata/timestamp.json"), sha(b))
    add("timestamp_no_cache", "no-cache" in h.get("cache-control", ""), h.get("cache-control"))
    snap_name = ts["signed"]["meta"]["snapshot.json"]["version"]
    st, h, b = req(f"metadata/{snap_name}.snapshot.json")
    add(f"snapshot_{snap_name}_hash", sha(b) == fsha(REPO / f"metadata/{snap_name}.snapshot.json"), snap_name)
    tgt_name = json.loads(b)["signed"]["meta"]["targets.json"]["version"]
    st, h, b = req(f"metadata/{tgt_name}.targets.json")
    tg = json.loads(b)
    targets = tg["signed"]["targets"]
    add(f"targets_{tgt_name}_hash", sha(b) == fsha(REPO / f"metadata/{tgt_name}.targets.json"), len(targets))
    add("tuf_version_matches_local", ver == json.loads((REPO / "metadata/timestamp.json").read_text())["signed"]["version"], ver)

    # changed targets (new/changed package names vs baseline)
    base_targets = {}
    if args.baseline_repo:
        bts = json.loads((Path(args.baseline_repo) / "metadata/timestamp.json").read_text())
        bsn = bts["signed"]["meta"]["snapshot.json"]["version"]
        bsnap = json.loads((Path(args.baseline_repo) / f"metadata/{bsn}.snapshot.json").read_text())
        btn = bsnap["signed"]["meta"]["targets.json"]["version"]
        base_targets = json.loads((Path(args.baseline_repo) / f"metadata/{btn}.targets.json").read_text())["signed"]["targets"]
    new_names = []
    if args.matrix:
        matrix = Path(args.matrix)
        for apkg in sorted((matrix / "packages").glob("*.apkg")):
            mf = json.loads((matrix / "manifests" / f"{apkg.stem}.json").read_text())
            fname = f"{mf['id']}-{mf['version']}-e{mf.get('version_epoch', 1)}-{mf['platform']['os']}-{mf['platform']['arch']}-{mf['platform']['abi']}.apkg"
            psha = fsha(apkg)
            if not base_targets or fname not in base_targets or base_targets[fname]["hashes"]["sha256"] != psha:
                new_names.append(fname)
    for name in new_names:
        entry = targets.get(name)
        add(f"target_present_{name}", bool(entry))
        if not entry:
            continue
        expect = entry["hashes"]["sha256"]
        st, h, b = req(f"targets/{expect}.{name}", {"Accept-Encoding": "identity"})
        add(f"target_hash_{name}", sha(b) == expect, (len(b), sha(b)))
        add(f"target_immutable_{name}", "immutable" in h.get("cache-control", ""), h.get("cache-control"))
    if base_targets:
        # 基线目标仍在 TUF 中
        missing_base = [n for n in base_targets if n not in targets]
        add("baseline_targets_preserved", not missing_base, missing_base[:3])

    # console bundle + all files + sidecars
    st, h, b = req(f"console/{V}/bundle.json", {"Accept-Encoding": "identity"})
    add("console_bundle_hash", sha(b) == fsha(REPO / f"console/{V}/bundle.json"), sha(b))
    bundle = json.loads(b)
    add("console_bundle_files", len(bundle.get("files", [])) >= 25 and bundle.get("version") == V, len(bundle.get("files", [])))
    bad = []
    for rel in sorted(p.relative_to(REPO / f"console/{V}").as_posix() for p in (REPO / f"console/{V}").rglob("*") if p.is_file() and not p.name.endswith(".zst")):
        st, h, b = req(f"console/{V}/{rel}", {"Accept-Encoding": "identity"})
        if sha(b) != fsha(REPO / f"console/{V}/{rel}"):
            bad.append(rel)
    add("console_all_files_hash", not bad, bad[:5])
    for name in ("console.css", "app.js", "theme.js", "index.html"):
        st, h = head(f"console/{V}/{name}", {"Accept-Encoding": "gzip"})
        gz = (REPO / f"console/{V}/{name}.gz")
        ok = h.get("content-encoding") == "gzip" and "immutable" in h.get("cache-control", "")
        add(f"console_{name}_gzip", ok and (not gz.exists() or int(h.get("content-length", -1)) == gz.stat().st_size), (h.get("content-encoding"), h.get("content-length"), gz.stat().st_size if gz.exists() else None))
    for name in ("console.css", "app.js", "theme.js", "index.html"):
        zst = REPO / f"console/{V}/{name}.zst"
        if not zst.exists():
            continue
        st, h = head(f"console/{V}/{name}", {"Accept-Encoding": "zstd"})
        ok = h.get("content-encoding") == "zstd" and "immutable" in h.get("cache-control", "") and int(h.get("content-length", -1)) == zst.stat().st_size
        add(f"console_{name}_zstd_sidecar", ok, (h.get("content-encoding"), h.get("content-length"), zst.stat().st_size))

    # core
    core_meta = json.loads((REPO / f"core/{V}/core.json").read_text())
    core_signed = core_meta.get("signed", core_meta)
    st, h, b = req(f"core/{V}/core.json", {"Accept-Encoding": "identity"})
    add("core_json_hash", sha(b) == fsha(REPO / f"core/{V}/core.json"), core_signed.get("version"))
    gz_name = core_signed.get("filename") or next(p.name for p in (REPO / f"core/{V}").glob("*.gz"))
    st, h, b = req(f"core/{V}/{gz_name}", {"Accept-Encoding": "identity"})
    add("core_gz_hash", sha(b) == fsha(REPO / f"core/{V}/{gz_name}") and len(b) == core_signed.get("size"), (len(b), sha(b)))
    add("core_gz_immutable", "immutable" in h.get("cache-control", ""), h.get("cache-control"))

    # extras
    for name, local, immutable in [
        ("install.sh", REL / "install.sh", False),
        ("notes.md", REL / "notes.md", False),
        ("SHA256SUMS", REL / "SHA256SUMS", False),
        (f"SHA256SUMS-{V}.txt", REL / f"SHA256SUMS-{V}.txt", True),
        (f"acumen-v3-{V}-core.tar.gz", REL / f"acumen-v3-{V}-core.tar.gz", True),
        (f"acumen-v3-{V}-offline.tar.gz", REL / f"acumen-v3-{V}-offline.tar.gz", True),
    ]:
        if not local.exists():
            continue
        st, h, b = req(name, {"Accept-Encoding": "identity"})
        add("extra_" + name, sha(b) == fsha(local) and len(b) == local.stat().st_size, (len(b), sha(b)))
        cc = h.get("cache-control", "")
        add("extra_header_" + name, ("immutable" in cc) if immutable else ("no-cache" in cc), cc)
    st, _, body = req("install.sh", {"Accept-Encoding": "identity"})
    add("install_sh_default_ver", f'DEFAULT_VERSION="{V}"' in body.decode("utf-8", "replace"), V)

    # history preserved
    for f in (f"metadata/{ver - 1 if isinstance(ver, int) else ver}.targets.json", "console/12.4.0/bundle.json", "core/12.4.0/core.json", "console/12.5.0/bundle.json", "core/12.5.0/core.json"):
        try:
            st, _ = head(f)
            add("history_" + f.replace("/", "_"), st == 200, st)
        except Exception as e:
            add("history_" + f.replace("/", "_"), False, str(e)[:80])

    doc = {"version": V, "recorded_at": int(time.time()), "passed": sum(1 for c in checks if c["ok"]), "total": len(checks), "checks": checks}
    if args.out:
        Path(args.out).write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(doc["passed"], "/", doc["total"])
    for c in checks:
        if not c["ok"]:
            print("FAIL", c["name"], str(c["detail"])[:160])
    return 0 if doc["passed"] == doc["total"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
