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
for arch in arm64 x86_64; do
  target="$arch-apple-macosx14.0"
  swift build -c release --triple "$target" -j "${STRATA_JOBS:-2}"
  lib="$(swift build -c release --triple "$target" --show-bin-path)"
  for tool in Strata strata-cli; do
    install -m 755 "$lib/$tool" "$STAGE/$tool-$arch"
  done
done
for tool in Strata strata-cli; do
  lipo -create "$STAGE/$tool-arm64" "$STAGE/$tool-x86_64" -output "$MACOS/$tool"
  strip -S "$MACOS/$tool"
  lipo "$MACOS/$tool" -verify_arch arm64 x86_64
done
cp Resources/Info.plist "$APP/Contents/"
plutil -lint "$APP/Contents/Info.plist"
cp dist/index.html dist/main.js dist/app.css "$RES/UI/"
cp node_modules/lucide/LICENSE "$RES/Lucide-LICENSE.txt"
swift scripts/icon.swift "$STAGE/AppIcon.iconset"
iconutil -c icns "$STAGE/AppIcon.iconset" -o "$RES/AppIcon.icns"
codesign --force --sign - --timestamp=none --identifier local.strata.cli "$MACOS/strata-cli"
codesign --force --sign - --timestamp=none "$APP"
codesign --verify --strict --deep "$APP"
"$MACOS/Strata" --self-test
if [[ "$MODE" == install ]]; then
  swift scripts/install-data.swift
  mkdir -p "$(dirname "$CLI")"
  mv -n "$APP" "$DEST"
  [[ ! -e "$APP" ]]
  ln -s "$DEST/Contents/MacOS/strata-cli" "$CLI"
elif [[ "$MODE" == update ]]; then
  checkStrataUpdate
  swift scripts/install-data.swift
  # On a failed verification swap the old application back before leaving the staging directory.
  function exchangeStrataApps() {
    swift -e 'import Darwin; if renamex_np(CommandLine.arguments[1],CommandLine.arguments[2],UInt32(RENAME_SWAP)) != 0 { perror("Strata update"); exit(1) }' "$APP" "$DEST"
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
