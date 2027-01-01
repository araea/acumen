#!/usr/bin/env bash
# Shared build environment.  Keeping target output outside the checkout prevents dex/APK/release
# payloads and multi-gigabyte Rust incremental state from polluting the source workspace.
set -euo pipefail

ACUMEN_CACHE_ROOT="${ACUMEN_CACHE_ROOT:-${XDG_CACHE_HOME:-$HOME/.cache}/araea}"
export ACUMEN_CACHE_ROOT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ACUMEN_CACHE_ROOT/acumen-target}"
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-false}"
# Forge 2030：增量编译是单 crate 修改秒级重建的第一杠杆（rustc 增量对象不可被 sccache 复用）。
# 因此默认始终开启增量；sccache 仅在显式 ACUMEN_SCCACHE=1 时作为 RUSTC_WRAPPER 启用
# （用于清理 target 目录后复用、或在多个工作区/目标目录之间共享冷缓存）。
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
if [[ "${ACUMEN_SCCACHE:-0}" == 1 ]] && command -v sccache >/dev/null 2>&1; then
    export RUSTC_WRAPPER="${RUSTC_WRAPPER:-sccache}"
    export SCCACHE_DIR="${SCCACHE_DIR:-$ACUMEN_CACHE_ROOT/sccache}"
    mkdir -p "$SCCACHE_DIR"
fi
if [[ -z "${SOURCE_DATE_EPOCH:-}" ]]; then
    # 固定构建时间戳：让相同源码在任意提交/任意机器产出字节一致的二进制与签名包，
    # 内容寻址构建缓存才真正可复用（此前取 git 最近提交时间，提交后必然全量失效）。
    SOURCE_DATE_EPOCH="${ACUMEN_SOURCE_DATE_EPOCH:-1767225600}"
    export SOURCE_DATE_EPOCH
fi
mkdir -p "$CARGO_TARGET_DIR"
