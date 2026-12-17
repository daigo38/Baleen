#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd -P)"

PROFILE=debug
if [[ "${1:-}" == "--release" ]]; then
  PROFILE=release
elif [[ -n "${1:-}" ]]; then
  echo "Usage: scripts/dev.sh [--release]" >&2
  exit 2
fi

WATCH_PID=""
function cleanup() {
  if [[ -n "$WATCH_PID" ]] && kill -0 "$WATCH_PID" 2>/dev/null; then
    kill "$WATCH_PID" 2>/dev/null || true
    wait "$WATCH_PID" 2>/dev/null || true
  fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

bun scripts/watch-ui.ts &
WATCH_PID=$!

if [[ "$PROFILE" == release ]]; then
  cargo build --release -p strata-app -p strata-agent -p strata-cli
else
  cargo build -p strata-app -p strata-agent -p strata-cli
fi

STRATA_UI_DIR="$ROOT/dist" STRATA_DEV=1 "target/$PROFILE/Strata"
