#!/usr/bin/env python3
"""收集 CI 构建出的宿主与插件二进制（保留生产信任根嵌入的宿主），供本地产线重签发布。"""
import argparse, shutil, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
from build_matrix import PLUGINS  # noqa: E402


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--profile", default="release", choices=["debug", "release"])
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    bindir = ROOT / "target" / args.profile
    out = Path(args.out)
    if not out.is_absolute():
        out = ROOT / out
    out.mkdir(parents=True, exist_ok=True)
    exe_suffix = ".exe" if sys.platform.startswith("win") else ""
    host = bindir / ("acumen2" + exe_suffix)
    if not host.exists():
        raise SystemExit(f"missing host binary {host}")
    shutil.copy2(host, out / host.name)
    count = 1
    missing = []
    for _, _, name in PLUGINS:
        src = bindir / (name + exe_suffix)
        if not src.exists():
            missing.append(src.name)
            continue
        shutil.copy2(src, out / src.name)
        count += 1
    print(f"collected {count} binaries to {out} (missing {len(missing)}: {missing[:5]})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
