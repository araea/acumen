#!/usr/bin/env bash
# Shared build environment.  Keeping target output outside the checkout prevents dex/APK/release
# payloads and multi-gigabyte Rust incremental state from polluting the source workspace.
set -euo pipefail

ACUMEN_CACHE_ROOT="${ACUMEN_CACHE_ROOT:-${XDG_CACHE_HOME:-$HOME/.cache}/araea}"
export ACUMEN_CACHE_ROOT
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ACUMEN_CACHE_ROOT/acumen-target}"
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-false}"
if command -v sccache >/dev/null 2>&1; then
    export RUSTC_WRAPPER="${RUSTC_WRAPPER:-sccache}"
    export SCCACHE_DIR="${SCCACHE_DIR:-$ACUMEN_CACHE_ROOT/sccache}"
    # Incremental rustc artifacts cannot be reused by sccache.  Prefer the
    # shared content-addressed cache when it is installed, while retaining
    # incremental release builds on lean Termux setups without sccache.
    export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
    mkdir -p "$SCCACHE_DIR"
else
    export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
fi
if [[ -z "${SOURCE_DATE_EPOCH:-}" ]]; then
    # 固定构建时间戳：让相同源码在任意提交/任意机器产出字节一致的二进制与签名包，
    # 内容寻址构建缓存才真正可复用（此前取 git 最近提交时间，提交后必然全量失效）。
    SOURCE_DATE_EPOCH="${ACUMEN_SOURCE_DATE_EPOCH:-1767225600}"
    export SOURCE_DATE_EPOCH
fi
mkdir -p "$CARGO_TARGET_DIR"
