#!/usr/bin/env bash
# Atomic local host deployment with a binary rollback point and READY verification.
set -euo pipefail
ROOT=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
INSTANCE=${ACUMEN_HOME:-$HOME/dev/acumen3}
SERVICE=${ACUMEN_SERVICE:-acumen3}
PREFIX=${PREFIX:-/data/data/com.termux/files/usr}
BINARY=${ACUMEN_BIN:-$HOME/.cache/araea/acumen-target/release/acumen}
PACKAGES=()
ASSETS=""
while (($#)); do
  case "$1" in
    --root) INSTANCE=$2; shift 2 ;;
    --binary) BINARY=$2; shift 2 ;;
    --package) PACKAGES+=("$2"); shift 2 ;;
    --assets) ASSETS=$2; shift 2 ;;
    --service) SERVICE=$2; shift 2 ;;
    *) echo "usage: $0 [--root DIR] [--binary PATH] [--package FILE]... [--assets DIR] [--service NAME]" >&2; exit 2 ;;
  esac
done
[[ -x "$BINARY" ]] || { echo "missing executable: $BINARY" >&2; exit 1; }
[[ -d "$INSTANCE" ]] || { echo "missing instance: $INSTANCE" >&2; exit 1; }
mkdir -p "$INSTANCE/backups"
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
BACKUP="$INSTANCE/backups/architecture-upgrade-$STAMP"
mkdir -p "$BACKUP"
cp -p "$INSTANCE/bin/acumen" "$BACKUP/acumen.previous"
[[ -f "$INSTANCE/config.toml" ]] && cp -p "$INSTANCE/config.toml" "$BACKUP/config.toml"
if [[ -d "$INSTANCE/resources/console" ]]; then
  cp -a "$INSTANCE/resources/console" "$BACKUP/console.previous"
fi

install -m 0755 "$BINARY" "$INSTANCE/bin/acumen.new"
mv -f "$INSTANCE/bin/acumen.new" "$INSTANCE/bin/acumen"
for package in "${PACKAGES[@]}"; do
  "$INSTANCE/bin/acumen" install "$package" --root "$INSTANCE" >/dev/null
done
if [[ -n "$ASSETS" ]]; then
  "$INSTANCE/bin/acumen" assets install --src "$ASSETS" --root "$INSTANCE" >/dev/null
fi

if command -v sv >/dev/null 2>&1 && [[ -d "$PREFIX/var/service/$SERVICE" ]]; then
  SVDIR=${SVDIR:-$PREFIX/var/service} sv restart "$SERVICE" >/dev/null
fi

ready=0
for _ in $(seq 1 80); do
  token_file="$INSTANCE/state/console-token"
  if [[ -s "$token_file" && -s "$INSTANCE/state/console-url.txt" ]]; then
    if python3 - "$INSTANCE/state/console-url.txt" "$token_file" <<'PY' >/dev/null 2>&1
import json, sys, urllib.parse, urllib.request
raw = open(sys.argv[1]).read().strip()
token = open(sys.argv[2]).read().strip()
u = urllib.parse.urlsplit(raw)
url = f"{u.scheme}://{u.netloc}/api/state?t=" + urllib.parse.quote(token)
with urllib.request.urlopen(url, timeout=2) as response:
    state = json.loads(response.read().decode())
assert state.get("host", {}).get("pid")
PY
    then
      ready=1; break
    fi
  fi
  sleep 0.25
done
if [[ "$ready" -ne 1 ]]; then
  echo "new host did not become READY, rolling back" >&2
  install -m 0755 "$BACKUP/acumen.previous" "$INSTANCE/bin/acumen"
  if [[ -d "$BACKUP/console.previous" ]]; then
    rm -rf "$INSTANCE/resources/console"
    cp -a "$BACKUP/console.previous" "$INSTANCE/resources/console"
  fi
  if command -v sv >/dev/null 2>&1 && [[ -d "$PREFIX/var/service/$SERVICE" ]]; then
    SVDIR=${SVDIR:-$PREFIX/var/service} sv restart "$SERVICE" >/dev/null || true
  fi
  exit 1
fi
python3 - "$BACKUP/deployment.json" "$BINARY" "$INSTANCE" <<'PY'
import hashlib, json, sys, time
out, binary, instance = sys.argv[1:]
h = hashlib.sha256(open(binary, "rb").read()).hexdigest()
json.dump({"schema":"araea-local-deployment/v1", "at_unix":int(time.time()), "binary":binary, "sha256":h, "instance":instance, "ready":True}, open(out, "w"), ensure_ascii=False, indent=2)
open(out, "a").write("\n")
PY
echo "local deployment READY: $INSTANCE (rollback: $BACKUP)"
