#!/data/data/com.termux/files/usr/bin/bash
# CI 反向断言：默认只构建宿主，宿主依赖图不包含业务插件与重依赖，旧代码不在工作区成员内。
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"; cd "$ROOT_DIR"
TREE=$(cargo tree -p acumen-host -e normal --prefix none --offline 2>/dev/null || cargo tree -p acumen-host -e normal --prefix none)
forbidden='^(plotters|plotters-bitmap|sea-orm|sea-query|sqlx|sqlx-sqlite|rig-core|rig-reqwest|lopdf|cdp-html-shot|rxing|qrcode|fontdb|ab_glyph|araea-wordcloud|acumen-echo|acumen-repeater|acumen-ai-news) '
if printf '%s\n' "$TREE" | grep -Eq "$forbidden"; then
  echo "forbidden crate leaked into acumen-host dependency graph:" >&2
  printf '%s\n' "$TREE" | grep -E "$forbidden" >&2
  exit 1
fi
DEFAULT=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys;d=json.load(sys.stdin);print(",".join(sorted(p["name"] for p in d["packages"] if p["name"] in d["workspace_default_members"] or p["id"] in d["workspace_default_members"])))')
if [ "$DEFAULT" != "acumen-host" ]; then
  echo "default workspace members must be acumen-host only, got: $DEFAULT" >&2
  exit 1
fi
echo "boundaries ok: default=$DEFAULT, host has no business or heavy media deps"
