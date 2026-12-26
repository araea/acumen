#!/usr/bin/env bash
# Aliyun edge deployment wrapper. The cloud host is a static update mirror, so this never starts a
# QQ/WeChat bot daemon there. It delegates atomic publish + hash verification to publish_repo.py.
set -euo pipefail
ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
HOST=${ACUMEN_CLOUD_HOST:-bot}
REPO=${1:-}
[[ -n "$REPO" ]] || { echo "usage: $0 <repo-dir> [--dry-run|--apply]" >&2; exit 2; }
shift
MODE=--dry-run
if [[ "${1:-}" == --apply ]]; then MODE=; shift; fi
[[ $# -eq 0 ]] || { echo "unknown option: $1" >&2; exit 2; }
if [[ -n "$MODE" ]]; then
  python3 "$ROOT/scripts/publish_repo.py" "$HOST" "$REPO" --dry-run
else
  python3 "$ROOT/scripts/publish_repo.py" "$HOST" "$REPO" --skip-identical "${ACUMEN_CLOUD_BASELINE:-}" --allow-missing-targets
fi
