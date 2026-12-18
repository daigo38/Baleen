#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd -P)"
MODE=build
FAST=0
RESTART=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --install) MODE=install ;;
    --update) MODE=update ;;
    --fast) FAST=1 ;;
    --restart) RESTART=1 ;;
    *) echo "Usage: scripts/package.sh [--install|--update] [--fast] [--restart]" >&2; exit 2 ;;
  esac
  shift
done
if (( RESTART )) && [[ "$MODE" != update ]]; then
  echo "--restart can only be used with --update." >&2
  exit 2
fi
SIGN_IDENTITY="${BALEEN_CODESIGN_IDENTITY:--}"
SIGN_ARGS=(--force --sign "$SIGN_IDENTITY")
if [[ "$SIGN_IDENTITY" == "-" ]]; then
  SIGN_ARGS+=(--timestamp=none)
else
  SIGN_ARGS+=(--options runtime --timestamp)
fi
DEST="$ROOT/.build/Baleen.app"
CLI="$HOME/.local/bin/baleen"
function verifyBaleenDestination() {
  [[ ! -L "$DEST" && -d "$DEST" ]] || return 1
  local bundle_id
  bundle_id="$(plutil -extract CFBundleIdentifier raw "$DEST/Contents/Info.plist" 2>/dev/null || true)"
  [[ "$bundle_id" == "jp.co.ai-zen.Baleen" ]] &&
    [[ -O "$DEST" ]] && codesign --verify --strict --deep "$DEST"
}
function quitBaleenProcesses() {
  local waited=0
  if pgrep -x Baleen >/dev/null; then
    osascript -e 'tell application id "jp.co.ai-zen.Baleen" to quit' >/dev/null 2>&1 || true
    while pgrep -x Baleen >/dev/null && (( waited < 10 )); do
      sleep 0.1
      waited=$((waited + 1))
    done
    if pgrep -x Baleen >/dev/null; then
      pkill -TERM -x Baleen 2>/dev/null || true
    fi
  fi
  pkill -TERM -x baleen-agent 2>/dev/null || true
  waited=0
  while { pgrep -x Baleen >/dev/null || pgrep -x baleen-agent >/dev/null; } && (( waited < 40 )); do
    sleep 0.1
    waited=$((waited + 1))
  done
  if pgrep -x Baleen >/dev/null || pgrep -x baleen-agent >/dev/null; then
    echo "Close Baleen and wait for background monitoring to finish before updating." >&2
    exit 2
  fi
}
function checkBaleenUpdate() {
  if ! verifyBaleenDestination || [[ ! -L "$CLI" ]] ||
      [[ "$(readlink "$CLI")" != "$DEST/Contents/MacOS/baleen-cli" ]]; then
    echo "The installed app or CLI does not match the local installation." >&2
    exit 2
  fi
  if pgrep -x baleen >/dev/null || pgrep -x baleen-cli >/dev/null; then
    echo "Wait for any CLI scans to finish before updating." >&2
    exit 2
  fi
  if (( RESTART )); then
    quitBaleenProcesses
  elif pgrep -x Baleen >/dev/null || pgrep -x baleen-agent >/dev/null; then
    echo "Close Baleen and wait for any CLI scans or background monitoring to finish before updating." >&2
    exit 2
  fi
}
if [[ "$MODE" != build ]]; then
  DEST="/Applications/Baleen.app"
  if [[ "$MODE" == install && ( -e "$DEST" || -L "$DEST" || -e "$CLI" || -L "$CLI" ) ]]; then
    echo "Baleen or baleen already exists. Use --update for a local installation." >&2
    exit 2
  fi
  if [[ "$MODE" == update ]]; then checkBaleenUpdate; fi
fi
mkdir -p "$ROOT/.build"
# The replacement lives on the destination volume so RENAME_SWAP also works for external source checkouts.
STAGE="$(mktemp -d "$(dirname "$DEST")/.baleen-build.XXXXXXXX")"
trap 'rm -rf -- "$STAGE"' EXIT
APP="$STAGE/Baleen.app"
MACOS="$APP/Contents/MacOS"
RES="$APP/Contents/Resources"
mkdir -p "$MACOS" "$RES/UI"
if [[ ! -x node_modules/.bin/tsc ]]; then
  bun install --frozen-lockfile --ignore-scripts
fi
bun run check
bun run build
if (( FAST )); then
  cargo build --profile dev-release -j "${BALEEN_JOBS:-2}" -p baleen-app -p baleen-cli -p baleen-agent
  for tool in Baleen baleen-cli baleen-agent; do
    install -m 755 "target/dev-release/$tool" "$MACOS/$tool"
  done
else
  arch_targets=()
  if command -v rustup >/dev/null 2>&1; then
    installed="$(rustup target list --installed 2>/dev/null || true)"
    if grep -qx 'aarch64-apple-darwin' <<<"$installed" && grep -qx 'x86_64-apple-darwin' <<<"$installed"; then
      arch_targets=(aarch64-apple-darwin x86_64-apple-darwin)
    fi
  fi
  if (( ${#arch_targets[@]} > 0 )); then
    for target in "${arch_targets[@]}"; do
      case "$target" in
        aarch64-apple-darwin) arch=arm64 ;;
        x86_64-apple-darwin) arch=x86_64 ;;
      esac
      cargo build --release --target "$target" -j "${BALEEN_JOBS:-2}" -p baleen-app -p baleen-cli -p baleen-agent
      for tool in Baleen baleen-cli baleen-agent; do
        install -m 755 "target/$target/release/$tool" "$STAGE/$tool-$arch"
      done
    done
    for tool in Baleen baleen-cli baleen-agent; do
      lipo -create "$STAGE/$tool-arm64" "$STAGE/$tool-x86_64" -output "$MACOS/$tool"
      lipo "$MACOS/$tool" -verify_arch arm64 x86_64
    done
  else
    cargo build --release -j "${BALEEN_JOBS:-2}" -p baleen-app -p baleen-cli -p baleen-agent
    for tool in Baleen baleen-cli baleen-agent; do
      install -m 755 "target/release/$tool" "$MACOS/$tool"
    done
  fi
fi
cp Resources/Info.plist "$APP/Contents/"
function setBaleenPlistString() {
  local key="$1" value="$2" plist="$3"
  if ! plutil -replace "$key" -string "$value" "$plist" 2>/dev/null; then
    plutil -insert "$key" -string "$value" "$plist"
  fi
}
if [[ -n "${BALEEN_UPDATE_FEED_URL:-}" ]]; then
  setBaleenPlistString BaleenUpdateFeedURL "$BALEEN_UPDATE_FEED_URL" "$APP/Contents/Info.plist"
fi
if [[ -n "${BALEEN_UPDATE_PUBKEY:-}" ]]; then
  setBaleenPlistString BaleenUpdatePublicKey "$BALEEN_UPDATE_PUBKEY" "$APP/Contents/Info.plist"
fi
plutil -lint "$APP/Contents/Info.plist"
cp dist/index.html dist/main.js dist/app.css "$RES/UI/"
cp node_modules/lucide/LICENSE "$RES/Lucide-LICENSE.txt"
cp Resources/AppIcon.icns "$RES/AppIcon.icns"
cp -R Resources/*.lproj "$RES/"
codesign "${SIGN_ARGS[@]}" --identifier jp.co.ai-zen.Baleen.cli "$MACOS/baleen-cli"
codesign "${SIGN_ARGS[@]}" --identifier jp.co.ai-zen.Baleen.agent "$MACOS/baleen-agent"
codesign "${SIGN_ARGS[@]}" --identifier jp.co.ai-zen.Baleen "$APP"
codesign --verify --strict --deep "$APP"
"$MACOS/Baleen" --self-test
"$MACOS/baleen-agent" --self-test
if [[ "$MODE" == install ]]; then
  "$MACOS/baleen-cli" install-data
  mkdir -p "$(dirname "$CLI")"
  mv -n "$APP" "$DEST"
  [[ ! -e "$APP" ]]
  ln -s "$DEST/Contents/MacOS/baleen-cli" "$CLI"
elif [[ "$MODE" == update ]]; then
  checkBaleenUpdate
  "$MACOS/baleen-cli" install-data
  # On a failed verification swap the old application back before leaving the staging directory.
  function exchangeBaleenApps() {
    /usr/bin/python3 - "$APP" "$DEST" <<'PY'
import ctypes, os, sys
libc = ctypes.CDLL(None, use_errno=True)
renamex = libc.renamex_np
renamex.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32]
renamex.restype = ctypes.c_int
if renamex(sys.argv[1].encode(), sys.argv[2].encode(), 0x2) != 0:
    err = ctypes.get_errno()
    print(f"Baleen update: {os.strerror(err)}", file=sys.stderr)
    sys.exit(1)
PY
  }
  ditto -c -k --keepParent "$DEST" "$STAGE/previous.zip"
  mv "$STAGE/previous.zip" "$ROOT/.build/Baleen-previous.zip"
  exchangeBaleenApps
  if ! codesign --verify --strict --deep "$DEST" || ! "$DEST/Contents/MacOS/Baleen" --self-test; then
    exchangeBaleenApps
    exit 3
  fi
elif [[ -e "$DEST" || -L "$DEST" ]]; then
  if ! verifyBaleenDestination; then echo "Unexpected build directory at $DEST" >&2; exit 3; fi
  mv "$DEST" "$STAGE/previous.app"
  mv "$APP" "$DEST" || { mv "$STAGE/previous.app" "$DEST"; exit 1; }
else
  mv "$APP" "$DEST"
fi
if [[ "$MODE" != build ]]; then
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$DEST"
fi
codesign --verify --strict --deep "$DEST"
echo "$DEST"
if [[ "$MODE" == update ]] && (( RESTART )); then
  open "$DEST"
fi
