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
cargo build $CARGO_FLAGS -p acumen-host -p acumen-echo -p acumen-repeater -p acumen-ai-news -p acumen-help -p acumen-gles -p acumen-welcome -p acumen-keyword-guard -p acumen-anti-recall -p acumen-stats -p acumen-channel-info -p acumen-group-title -p acumen-essence -p acumen-sticker -p acumen-recall -p acumen-autoreply -p acumen-live-remind -p acumen-media -p acumen-image-split -p acumen-gif -p acumen-lurker -p acumen-wordcloud -p acumen-qr-scan -p acumen-markdown -p acumen-webshot -p acumen-video-parse -p acumen-song -p acumen-oai -p acumen-ambient
for spec in "echo crates/plugins/echo/manifest.json acumen-echo" "repeater crates/plugins/repeater/manifest.json acumen-repeater" "ai_news crates/plugins/ai-news/manifest.json acumen-ai-news" "help crates/plugins/help/manifest.json acumen-help" "gles crates/plugins/gles/manifest.json acumen-gles" "welcome crates/plugins/welcome/manifest.json acumen-welcome" "keyword_guard crates/plugins/keyword-guard/manifest.json acumen-keyword-guard" "anti_recall crates/plugins/anti-recall/manifest.json acumen-anti-recall" "stats crates/plugins/stats/manifest.json acumen-stats" "channel_info crates/plugins/channel-info/manifest.json acumen-channel-info" "group_title crates/plugins/group-title/manifest.json acumen-group-title" "essence crates/plugins/essence/manifest.json acumen-essence" "sticker crates/plugins/sticker/manifest.json acumen-sticker" "recall crates/plugins/recall/manifest.json acumen-recall" "autoreply crates/plugins/autoreply/manifest.json acumen-autoreply" "live_remind crates/plugins/live-remind/manifest.json acumen-live-remind" "media crates/plugins/media/manifest.json acumen-media" "image_split crates/plugins/image-split/manifest.json acumen-image-split" "gif crates/plugins/gif/manifest.json acumen-gif" "lurker crates/plugins/lurker/manifest.json acumen-lurker" "wordcloud crates/plugins/wordcloud/manifest.json acumen-wordcloud" "qr_scan crates/plugins/qr-scan/manifest.json acumen-qr-scan" "markdown crates/plugins/markdown/manifest.json acumen-markdown" "webshot crates/plugins/webshot/manifest.json acumen-webshot" "video_parse crates/plugins/video-parse/manifest.json acumen-video-parse" "song crates/plugins/song/manifest.json acumen-song" "oai crates/plugins/oai/manifest.json acumen-oai" "ambient crates/plugins/ambient/manifest.json acumen-ambient"; do
  set -- $spec
  if [ "$1" = "lurker" ]; then
    ac2 pack --manifest "$2" --binary "$BIN/$3" --file crates/plugins/lurker/res/lurker.html:res/lurker.html --out "$OUT/packages/$1.apkg" >/dev/null
  elif [ "$1" = "gles" ]; then
    ac2 pack --manifest "$2" --binary "$BIN/$3" --file crates/plugins/gles/res/gles.html:res/gles.html --out "$OUT/packages/$1.apkg" >/dev/null
  else
    ac2 pack --manifest "$2" --binary "$BIN/$3" --out "$OUT/packages/$1.apkg" >/dev/null
  fi
done
ac2 repo init --dir "$OUT/repo" >/dev/null
ac2 repo publish --dir "$OUT/repo" "$OUT/packages/echo.apkg" "$OUT/packages/repeater.apkg" "$OUT/packages/ai_news.apkg" "$OUT/packages/help.apkg" "$OUT/packages/gles.apkg" "$OUT/packages/welcome.apkg" "$OUT/packages/keyword_guard.apkg" "$OUT/packages/anti_recall.apkg" "$OUT/packages/stats.apkg" "$OUT/packages/channel_info.apkg" "$OUT/packages/group_title.apkg" "$OUT/packages/essence.apkg" "$OUT/packages/sticker.apkg" "$OUT/packages/recall.apkg" "$OUT/packages/autoreply.apkg" "$OUT/packages/live_remind.apkg" "$OUT/packages/media.apkg" "$OUT/packages/image_split.apkg" "$OUT/packages/gif.apkg" "$OUT/packages/lurker.apkg" "$OUT/packages/wordcloud.apkg" "$OUT/packages/qr_scan.apkg" "$OUT/packages/markdown.apkg" "$OUT/packages/webshot.apkg" "$OUT/packages/video_parse.apkg" "$OUT/packages/song.apkg" "$OUT/packages/oai.apkg" "$OUT/packages/ambient.apkg" > "$OUT/repo-report.json"
ac2 assets pack --dir res/console-v2 --out "$OUT/console-assets" --version "2.1.1" > "$OUT/assets-report.json"
echo "built $OUT/repo and $OUT/console-assets with $BIN"
