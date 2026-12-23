#!/usr/bin/env python3
"""把 CI 四目标产出的生产信任根二进制在本机用官方密钥重新签名打包，并生成跨平台 TUF 仓库。

流程：
  gh run download <run-id> --dir dist/ci-artifacts
  python3 scripts/v3/assemble_release.py --artifacts dist/ci-artifacts --out dist/release-3.1.0 \
      --base-repo dist/release-3.1.0/combined-repo [已含从线上同步的 metadata/targets]
默认 Android 只重打本次改动插件（避免重复发布同版本内容）；其余平台打包全部 28 个包。
"""
import argparse, json, os, shutil, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
HOST = ROOT / "target/release/acumen2"
TARGETS = {
    "linux-x86_64": ("linux", "x86_64", "native", "acumen-v3-linux-x86_64-binaries"),
    "linux-aarch64": ("linux", "aarch64", "native", "acumen-v3-linux-aarch64-binaries"),
    "windows-x86_64": ("windows", "x86_64", "native", "acumen-v3-windows-x86_64-binaries"),
    "macos-aarch64": ("macos", "aarch64", "native", "acumen-v3-macos-aarch64-binaries"),
}
ANDROID_ONLY = "video_parse,webshot,song,ai_news,ambient,anti_recall,help,keyword_guard,oai,stats,welcome"


def run(cmd, **kw):
    print("+", " ".join(map(str, cmd)), flush=True)
    p = subprocess.run([str(c) for c in cmd], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace", **kw)
    if p.returncode != 0:
        sys.stderr.write((p.stdout or "")[-1000:] + "\n" + (p.stderr or "")[-2000:] + "\n")
        raise SystemExit(f"command failed: {' '.join(map(str, cmd))}")
    return p


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--artifacts", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--base-repo", default="", help="已同步线上 metadata/targets 的本地仓库目录")
    ap.add_argument("--android-only", default=ANDROID_ONLY, help="Android 只重打的包，逗号分隔")
    ap.add_argument("--version", default="3.3.0")
    args = ap.parse_args()
    artifacts = Path(args.artifacts)
    out = Path(args.out)
    if not out.is_absolute(): out = ROOT / out
    platforms = out / "platforms"
    platforms.mkdir(parents=True, exist_ok=True)
    trust = json.loads((ROOT / "crates/host/assets/trust-root.json").read_text(encoding="utf-8"))
    publisher = trust["publishers"]["araea"]["public"].encode()
    hosts = out / "hosts"
    hosts.mkdir(exist_ok=True)

    # 1. Android：本机 Termux release 构建（生产信任根），只重打本次改动的包
    android_out = platforms / "android-aarch64"
    run(["python3", "scripts/v3/build_matrix.py", "--profile", "release", "--no-build", "--bindir", "target/release",
         "--only", args.android_only, "--out", android_out])
    shutil.copy2(ROOT / "target/release/acumen2", hosts / "acumen2")
    android_pkgs = sorted((android_out / "packages").glob("*.apkg"))

    # 2. 其他平台：使用 CI 产出的二进制（宿主内嵌生产信任根）
    platform_pkgs = list(android_pkgs)
    for label, (os_name, arch, abi, artifact) in TARGETS.items():
        bindir = artifacts / artifact
        if not bindir.is_dir():
            raise SystemExit(f"missing CI artifact dir {bindir}")
        host_name = "acumen2.exe" if os_name == "windows" else "acumen2"
        host_bin = bindir / host_name
        if not host_bin.exists():
            raise SystemExit(f"missing host binary {host_bin}")
        if publisher not in host_bin.read_bytes():
            raise SystemExit(f"host binary {host_bin} does not embed production publisher key")
        pd = hosts / label
        pd.mkdir(exist_ok=True)
        shutil.copy2(host_bin, pd / host_name)
        pdir = platforms / label
        run(["python3", "scripts/v3/build_matrix.py", "--profile", "release", "--no-build", "--bindir", bindir,
             "--os", os_name, "--arch", arch, "--abi", abi, "--version", args.version, "--out", pdir])
        platform_pkgs.extend(sorted((pdir / "packages").glob("*.apkg")))

    # 3. 合并 TUF 仓库（基线上追加本次新目标）
    combined = out / "combined-repo"
    if args.base_repo:
        base = Path(args.base_repo)
        if not base.is_absolute(): base = ROOT / base
        if combined.exists(): shutil.rmtree(combined)
        shutil.copytree(base, combined)
    elif not combined.exists():
        run([HOST, "repo", "init", "--dir", combined])
    published = json.loads(run([HOST, "repo", "publish", "--dir", combined, *platform_pkgs]).stdout)
    report = {
        "version": args.version,
        "hosts": {label: str((hosts / label / ("acumen2.exe" if "windows" in label else "acumen2")).relative_to(out)) for label in TARGETS},
        "android_host": str((hosts / "acumen2").relative_to(out)),
        "platform_packages": {p.name: len(list((p / "packages").glob("*.apkg"))) for p in sorted(platforms.iterdir()) if p.is_dir()},
        "published_count": len(published.get("packages", [])),
        "targets_version": published.get("targets_version"),
        "snapshot_version": published.get("snapshot_version"),
        "timestamp_version": published.get("timestamp_version"),
        "packages": [p["filename"] for p in published.get("packages", [])],
    }
    (out / "assemble-report.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(json.dumps({k: v for k, v in report.items() if k != "packages"}, ensure_ascii=False, indent=2), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
