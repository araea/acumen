#!/usr/bin/env python3
"""CI 专用一次性签名密钥与内嵌信任根准备。

工作流没有 ~/.config/acumen2/keys，且宿主在编译期内嵌 crates/host/assets/trust-root.json。
本脚本先生成/复用 ACUMEN2_KEYS 目录下的临时密钥，输出 trust-root 到内嵌路径并 touch
trust.rs 触发重编，保证 CI 构建的宿主、签名包、TUF 仓库和协议测试使用同一信任根。
私钥只留在 runner 临时目录，不写入仓库、不打印。"""
import argparse, json, os, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
EMBED = ROOT / "crates" / "host" / "assets" / "trust-root.json"


def key_dir() -> Path:
    if os.environ.get("ACUMEN2_KEYS"):
        return Path(os.environ["ACUMEN2_KEYS"])
    return Path(os.environ.get("HOME", ".")) / ".config" / "acumen2" / "keys"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--profile", default="debug", choices=["debug", "release"])
    args = ap.parse_args()
    exe = "acumen2.exe" if sys.platform.startswith("win") else "acumen2"
    host = ROOT / "target" / args.profile / exe
    if not host.exists():
        subprocess.run(["cargo", "build", "--locked", "--workspace"], cwd=ROOT, check=True)
    if not host.exists():
        raise SystemExit(f"missing host binary {host}")
    if not key_dir().joinpath("trust-root.json").exists():
        use_dummy = not os.environ.get("ACUMEN2_KEYS")
        if use_dummy:
            raise SystemExit("ACUMEN2_KEYS 未设置，拒绝写入真实用户密钥目录")
        subprocess.run([str(host), "keygen"], cwd=ROOT, check=True, stdout=subprocess.DEVNULL)
    trust = key_dir() / "trust-root.json"
    data = trust.read_bytes()
    json.loads(data.decode("utf-8"))
    EMBED.write_bytes(data)
    os.utime(ROOT / "crates" / "host" / "src" / "trust.rs", None)
    print(f"CI trust ready: keys={key_dir()} embedded={EMBED.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
