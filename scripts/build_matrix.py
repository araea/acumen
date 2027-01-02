#!/usr/bin/env python3
"""v3 官方包矩阵构建：按当前平台改写清单 platform 并签名打包、生成 TUF 仓库与控制台资源。

用法：
  python3 scripts/build_matrix.py --profile release --out dist/acumen-v3-android-arm64
可选：--no-build 跳过 cargo build；--os/--arch/--abi 手动覆盖平台；
     --version 控制台资源版本（默认读 Cargo.toml）。
"""
import argparse, json, os, platform, shutil, subprocess, sys, tempfile
from pathlib import Path

from version_slot import patch_host_version

ROOT = Path(__file__).resolve().parent.parent
CACHE_ROOT = Path(os.environ.get("ACUMEN_CACHE_ROOT", Path.home() / ".cache/araea"))
PLUGINS = [
    ("echo", "crates/plugins/echo/manifest.json", "acumen-echo"),
    ("repeater", "crates/plugins/repeater/manifest.json", "acumen-repeater"),
    ("ai_news", "crates/plugins/ai-news/manifest.json", "acumen-ai-news"),
    ("help", "crates/plugins/help/manifest.json", "acumen-help"),
    ("gles", "crates/plugins/gles/manifest.json", "acumen-gles"),
    ("welcome", "crates/plugins/welcome/manifest.json", "acumen-welcome"),
    ("keyword_guard", "crates/plugins/keyword-guard/manifest.json", "acumen-keyword-guard"),
    ("anti_recall", "crates/plugins/anti-recall/manifest.json", "acumen-anti-recall"),
    ("stats", "crates/plugins/stats/manifest.json", "acumen-stats"),
    ("channel_info", "crates/plugins/channel-info/manifest.json", "acumen-channel-info"),
    ("group_title", "crates/plugins/group-title/manifest.json", "acumen-group-title"),
    ("essence", "crates/plugins/essence/manifest.json", "acumen-essence"),
    ("sticker", "crates/plugins/sticker/manifest.json", "acumen-sticker"),
    ("recall", "crates/plugins/recall/manifest.json", "acumen-recall"),
    ("autoreply", "crates/plugins/autoreply/manifest.json", "acumen-autoreply"),
    ("live_remind", "crates/plugins/live-remind/manifest.json", "acumen-live-remind"),
    ("media", "crates/plugins/media/manifest.json", "acumen-media"),
    ("image_split", "crates/plugins/image-split/manifest.json", "acumen-image-split"),
    ("gif", "crates/plugins/gif/manifest.json", "acumen-gif"),
    ("lurker", "crates/plugins/lurker/manifest.json", "acumen-lurker"),
    ("wordcloud", "crates/plugins/wordcloud/manifest.json", "acumen-wordcloud"),
    ("qr_scan", "crates/plugins/qr-scan/manifest.json", "acumen-qr-scan"),
    ("markdown", "crates/plugins/markdown/manifest.json", "acumen-markdown"),
    ("webshot", "crates/plugins/webshot/manifest.json", "acumen-webshot"),
    ("video_parse", "crates/plugins/video-parse/manifest.json", "acumen-video-parse"),
    ("song", "crates/plugins/song/manifest.json", "acumen-song"),
    ("oai", "crates/plugins/oai/manifest.json", "acumen-oai"),
    ("ambient", "crates/plugins/ambient/manifest.json", "acumen-ambient"),
    ("update", "crates/plugins/update/manifest.json", "acumen-update"),
]
EXTRA_FILES = {
    "lurker": [("crates/plugins/lurker/res/lurker.html", "res/lurker.html")],
    "gles": [("crates/plugins/gles/res/gles.html", "res/gles.html")],
}


def detect_target(args):
    if args.os:
        return args.os, args.arch or "aarch64", args.abi or "native"
    sysname = platform.system().lower()
    if os.environ.get("TERMUX_VERSION") or "com.termux" in os.environ.get("PREFIX", ""):
        return "android", "aarch64", "termux"
    os_name = {"linux": "linux", "darwin": "macos", "windows": "windows"}.get(sysname, sysname)
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    return os_name, arch, "native"


def run(cmd, cwd=ROOT, capture=True):
    r = subprocess.run([str(c) for c in cmd], cwd=cwd, capture_output=capture, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        sys.stderr.write((r.stdout or "")[-1500:] + "\n" + (r.stderr or "")[-2500:] + "\n")
        raise SystemExit(f"command failed: {' '.join(map(str, cmd))}")
    return r


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--profile", default="release", choices=["debug", "release"])
    ap.add_argument("--out", default="")
    ap.add_argument("--os", default="")
    ap.add_argument("--arch", default="")
    ap.add_argument("--abi", default="")
    ap.add_argument("--version", default="")
    ap.add_argument("--no-build", action="store_true")
    ap.add_argument("--bindir", default="", help="使用已有二进制目录（如 CI 下载的 ci-binaries）")
    ap.add_argument("--only", default="", help="只打包指定功能，逗号分隔，如 oai,ambient,video_parse")
    ap.add_argument("--reuse-from", default="", help="上一版矩阵目录：清单与包一致时直接复用，跳过重新签名打包")
    args = ap.parse_args()
    # Keep all build state in the shared cache.  Release builds are commonly
    # repeated for a single plugin while iterating on a fix, so prefer
    # sccache's content-addressed cache when it is available and fall back to
    # Cargo's incremental release compilation otherwise.
    os.environ.setdefault("CARGO_TARGET_DIR", str(CACHE_ROOT / "acumen-target"))
    os.environ.setdefault("SOURCE_DATE_EPOCH", os.environ.get("ACUMEN_SOURCE_DATE_EPOCH", "1767225600"))
    # Forge 2030：默认增量构建；sccache 仅在显式 ACUMEN_SCCACHE=1 时启用。
    os.environ.setdefault("CARGO_INCREMENTAL", "1")
    if os.environ.get("ACUMEN_SCCACHE") == "1" and shutil.which("sccache"):
        os.environ.setdefault("RUSTC_WRAPPER", "sccache")
        os.environ.setdefault("SCCACHE_DIR", str(CACHE_ROOT / "sccache"))
    host_os, host_arch, host_abi = detect_target(args)
    platform_label = f"{host_os}-{host_arch}"
    out = Path(args.out) if args.out else ROOT / "dist" / f"acumen-v3-{platform_label}"
    profile_dir = "debug" if args.profile == "debug" else "release"
    cargo_flags = [] if args.profile == "debug" else ["--release"]
    only = {x.strip() for x in args.only.split(",") if x.strip()}
    selected = [row for row in PLUGINS if not only or row[0] in only]
    unknown = sorted(only.difference({row[0] for row in PLUGINS}))
    if unknown:
        raise SystemExit(f"unknown --only plugin(s): {', '.join(unknown)}")
    if not args.no_build:
        cargo_cmd = ["cargo", "build", "--locked", *cargo_flags]
        # The matrix only consumes the host and the binaries listed in
        # ``PLUGINS``.  Building the complete workspace also compiles helper
        # crates (mock/probe and developer-only packages) that are never
        # copied into this release.  Keep the full matrix build on the same
        # single Cargo invocation, while limiting its package graph to the
        # artifacts that are actually packed.  ``--only`` is then just a
        # smaller version of this same path.
        package_names = ["acumen-host", *(row[2] for row in selected)]
        for package in dict.fromkeys(package_names):
            cargo_cmd.extend(["-p", package])
        run(cargo_cmd)
    bindir = Path(args.bindir).resolve() if args.bindir else CACHE_ROOT / "acumen-target" / profile_dir
    # Release metadata is a code-adjacent fixture. Generated reports belong in
    # the ignored work tree, so a build never mutates the repository's docs.
    meta_file = ROOT / "scripts" / "fixtures" / "release-meta.json"
    version_file = ROOT / "crates" / "host" / "version.txt"
    if args.version:
        version = args.version
    elif meta_file.exists():
        version = json.loads(meta_file.read_text(encoding="utf-8"))["version"]
    elif version_file.exists():
        version = version_file.read_text(encoding="utf-8").strip()
    else:
        version = "3.0.0"
    host_bin = bindir / ("acumen.exe" if host_os == "windows" else "acumen")
    if not host_bin.exists():
        raise SystemExit(f"missing host binary {host_bin}")
    if out.exists():
        shutil.rmtree(out)
    (out / "packages").mkdir(parents=True)
    (out / "manifests").mkdir(parents=True)
    local_host = bindir / host_bin.name
    if not local_host.exists():
        raise SystemExit(f"missing local host binary {local_host} for packing")
    host_copy = out / host_bin.name
    shutil.copy2(host_bin, host_copy)
    os.chmod(host_copy, 0o755)
    patch_host_version(host_copy, version)
    ac2 = str(host_copy)
    min_api = 24 if host_os == "android" else 0
    dyn_libs = ["libc.so", "libm.so", "libdl.so"] if host_os == "android" else []
    packages = []
    reuse_from = Path(args.reuse_from) if args.reuse_from else None
    reused_count = 0
    for feature, manifest_rel, binary_name in selected:
        if only and feature not in only:
            continue
        manifest = json.loads((ROOT / manifest_rel).read_text(encoding="utf-8"))
        manifest["platform"] = {"os": host_os, "arch": host_arch, "abi": host_abi, "min_api": min_api, "page_sizes": [4096, 16384], "dynamic_libs": dyn_libs}
        if host_os == "windows":
            manifest["entry"] = manifest["entry"] + ".exe"
        manifest_path = out / "manifests" / f"{feature}.json"
        pkg_path = out / "packages" / f"{feature}.apkg"
        if reuse_from is not None:
            prev_mf = reuse_from / "manifests" / f"{feature}.json"
            prev_pkg = reuse_from / "packages" / f"{feature}.apkg"
            if prev_mf.is_file() and prev_pkg.is_file():
                try:
                    prev_manifest = json.loads(prev_mf.read_text(encoding="utf-8"))
                except Exception:
                    prev_manifest = None
                if prev_manifest == manifest:
                    shutil.copy2(prev_mf, manifest_path)
                    shutil.copy2(prev_pkg, pkg_path)
                    packages.append(str(pkg_path))
                    reused_count += 1
                    print("reused", feature, manifest["version"])
                    continue
        manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
        binary_path = bindir / (binary_name + (".exe" if host_os == "windows" else ""))
        if not binary_path.exists():
            raise SystemExit(f"missing plugin binary {binary_path}")
        cmd = [ac2, "pack", "--manifest", str(manifest_path), "--binary", str(binary_path), "--entry", manifest["entry"], "--out", str(pkg_path)]
        for src, dest in EXTRA_FILES.get(feature, []):
            cmd += ["--file", f"{ROOT / src}:{dest}"]
        run(cmd)
        packages.append(str(pkg_path))
        print("packed", feature, manifest["version"])
    if reuse_from is not None:
        print(f"reused {reused_count} unchanged packages from {reuse_from.name}")
    repo = out / "repo"
    run([ac2, "repo", "init", "--dir", str(repo)])
    report = json.loads(run([ac2, "repo", "publish", "--dir", str(repo), *packages]).stdout)
    assets = out / "console-assets"
    assets_report = json.loads(run([ac2, "assets", "pack", "--dir", str(ROOT / "res/console"), "--out", str(assets), "--version", version]).stdout)
    import hashlib
    host_sha = hashlib.sha256(host_copy.read_bytes()).hexdigest()
    meta = {
        "version": version, "profile": args.profile, "platform": {"os": host_os, "arch": host_arch, "abi": host_abi},
        "host": host_copy.name, "host_sha256": host_sha,
        "packages": len(packages), "repo": str(repo.relative_to(out)), "assets": str(assets.relative_to(out)),
        "published": report, "assets_report": assets_report,
    }
    (out / "build-meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=2), encoding="utf-8")
    print("built", out)


if __name__ == "__main__":
    main()
