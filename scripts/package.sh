#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd -P)"
MODE=build
case "${1:-}" in
  "") ;;
  --install) MODE=install ;;
  --update) MODE=update ;;
  *) echo "Usage: scripts/package.sh [--install|--update]" >&2; exit 2 ;;
esac
DEST="$ROOT/.build/Strata.app"
CLI="$HOME/.local/bin/strata"
function verifyStrataDestination() {
  [[ ! -L "$DEST" && -d "$DEST" ]] &&
    [[ "$(plutil -extract CFBundleIdentifier raw "$DEST/Contents/Info.plist")" == "local.strata.Strata" ]] &&
    [[ -O "$DEST" ]] && codesign --verify --strict --deep "$DEST"
}
function checkStrataUpdate() {
  if ! verifyStrataDestination || [[ ! -L "$CLI" ]] ||
      [[ "$(readlink "$CLI")" != "$DEST/Contents/MacOS/strata-cli" ]]; then
    echo "The installed app or CLI does not match the local installation." >&2
    exit 2
  fi
  if pgrep -x Strata >/dev/null || pgrep -x strata >/dev/null || pgrep -x strata-cli >/dev/null; then
    echo "Close Strata and wait for any CLI scans to finish before updating." >&2
    exit 2
  fi
}
if [[ "$MODE" != build ]]; then
  DEST="/Applications/Strata.app"
  if [[ "$MODE" == install && ( -e "$DEST" || -L "$DEST" || -e "$CLI" || -L "$CLI" ) ]]; then
    echo "Strata or strata already exists. Use --update for a local installation." >&2
    exit 2
  fi
  if [[ "$MODE" == update ]]; then checkStrataUpdate; fi
fi
mkdir -p "$ROOT/.build"
# The replacement lives on the destination volume so RENAME_SWAP also works for external source checkouts.
STAGE="$(mktemp -d "$(dirname "$DEST")/.strata-build.XXXXXXXX")"
trap 'rm -rf -- "$STAGE"' EXIT
APP="$STAGE/Strata.app"
MACOS="$APP/Contents/MacOS"
RES="$APP/Contents/Resources"
mkdir -p "$MACOS" "$RES/UI"
if [[ ! -x node_modules/.bin/tsc ]]; then
  bun install --frozen-lockfile --ignore-scripts
fi
bun run check
bun run build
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
    cargo build --release --target "$target" -j "${STRATA_JOBS:-2}" -p strata-app -p strata-cli
    for tool in Strata strata-cli; do
      install -m 755 "target/$target/release/$tool" "$STAGE/$tool-$arch"
    done
  done
  for tool in Strata strata-cli; do
    lipo -create "$STAGE/$tool-arm64" "$STAGE/$tool-x86_64" -output "$MACOS/$tool"
    lipo "$MACOS/$tool" -verify_arch arm64 x86_64
  done
else
  cargo build --release -j "${STRATA_JOBS:-2}" -p strata-app -p strata-cli
  for tool in Strata strata-cli; do
    install -m 755 "target/release/$tool" "$MACOS/$tool"
  done
fi
cp Resources/Info.plist "$APP/Contents/"
plutil -lint "$APP/Contents/Info.plist"
cp dist/index.html dist/main.js dist/app.css "$RES/UI/"
cp node_modules/lucide/LICENSE "$RES/Lucide-LICENSE.txt"
cp Resources/AppIcon.icns "$RES/AppIcon.icns"
codesign --force --sign - --timestamp=none --identifier local.strata.cli "$MACOS/strata-cli"
codesign --force --sign - --timestamp=none "$APP"
codesign --verify --strict --deep "$APP"
"$MACOS/Strata" --self-test
if [[ "$MODE" == install ]]; then
  "$MACOS/strata-cli" install-data
  mkdir -p "$(dirname "$CLI")"
  mv -n "$APP" "$DEST"
  [[ ! -e "$APP" ]]
  ln -s "$DEST/Contents/MacOS/strata-cli" "$CLI"
elif [[ "$MODE" == update ]]; then
  checkStrataUpdate
  "$MACOS/strata-cli" install-data
  # On a failed verification swap the old application back before leaving the staging directory.
  function exchangeStrataApps() {
    /usr/bin/python3 - "$APP" "$DEST" <<'PY'
import ctypes, os, sys
libc = ctypes.CDLL(None, use_errno=True)
renamex = libc.renamex_np
renamex.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint32]
renamex.restype = ctypes.c_int
if renamex(sys.argv[1].encode(), sys.argv[2].encode(), 0x2) != 0:
    err = ctypes.get_errno()
    print(f"Strata update: {os.strerror(err)}", file=sys.stderr)
    sys.exit(1)
PY
  }
  ditto -c -k --keepParent "$DEST" "$STAGE/previous.zip"
  mv "$STAGE/previous.zip" "$ROOT/.build/Strata-previous.zip"
  exchangeStrataApps
  if ! codesign --verify --strict --deep "$DEST" || ! "$DEST/Contents/MacOS/Strata" --self-test; then
    exchangeStrataApps
    exit 3
  fi
elif [[ -e "$DEST" || -L "$DEST" ]]; then
  if ! verifyStrataDestination; then echo "Unexpected build directory at $DEST" >&2; exit 3; fi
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
