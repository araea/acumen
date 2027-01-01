#!/usr/bin/env bash
# Acumen 快速链接器入口（Forge 2030）。
# 优先 mold：多线程、低内存、确定性输出，在 aarch64 Android/Termux 上比默认 lld 明显缩短链接时间；
# mold 缺失或 ACUMEN_LINKER=lld 时回退系统 clang/lld，保证任意环境都能构建。
set -euo pipefail
CC="${ACUMEN_LINKER_CC:-clang}"
if [[ "${ACUMEN_LINKER:-auto}" != "lld" && "${ACUMEN_LINKER:-auto}" != "clang" ]] && command -v mold >/dev/null 2>&1; then
    exec "$CC" -fuse-ld=mold "$@"
fi
exec "$CC" "$@"
