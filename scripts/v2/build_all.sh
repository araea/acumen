#!/data/data/com.termux/files/usr/bin/bash
# 构建并发布本地 Acumen 2.0 仓库与签名控制台资源。
# 默认使用 target/release 产物；ACUMEN2_PROFILE=debug 切到调试产物。
set -euo pipefail
cd "$(dirname "$0")/../.."
PROFILE="${ACUMEN2_PROFILE:-release}"
if [ "$PROFILE" = "debug" ]; then
  BIN=target/debug
  CARGO_FLAGS=""
else
  BIN=target/release
  CARGO_FLAGS="--release"
fi
ac2() { "$BIN/acumen2" "$@"; }
OUT=dist/acumen-v2
rm -rf "$OUT"
mkdir -p "$OUT/packages"
cargo build $CARGO_FLAGS -p acumen-host -p acumen-echo -p acumen-repeater -p acumen-ai-news
for spec in "echo crates/plugins/echo/manifest.json acumen-echo" "repeater crates/plugins/repeater/manifest.json acumen-repeater" "ai_news crates/plugins/ai-news/manifest.json acumen-ai-news"; do
  set -- $spec
  ac2 pack --manifest "$2" --binary "$BIN/$3" --out "$OUT/packages/$1.apkg" >/dev/null
done
ac2 repo init --dir "$OUT/repo" >/dev/null
ac2 repo publish --dir "$OUT/repo" "$OUT/packages/echo.apkg" "$OUT/packages/repeater.apkg" "$OUT/packages/ai_news.apkg" > "$OUT/repo-report.json"
ac2 assets pack --dir res/console-v2 --out "$OUT/console-assets" --version "2.0.0" > "$OUT/assets-report.json"
echo "built $OUT/repo and $OUT/console-assets with $BIN"
