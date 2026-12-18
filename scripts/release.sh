#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT="$(pwd -P)"

VERSION=""
REPO="${BALEEN_GITHUB_REPO:-}"
IDENTITY="${BALEEN_CODESIGN_IDENTITY:-Developer ID Application: AI-zen K.K. (DW5N293ZSK)}"
AD_HOC=0
SKIP_NOTARIZE=0
NOTARY_PROFILE="${BALEEN_NOTARY_PROFILE:-}"
NOTES=""
NOTES_FILE=""
PUBLISH=0
KEY_FILE=""

function usage() {
  cat >&2 <<'EOF'
Usage: scripts/release.sh [options]
  --version <X.Y.Z>          Release version (default: CFBundleShortVersionString)
  --repo <owner/repo>        GitHub repository (default: BALEEN_GITHUB_REPO, git origin, or daigo38/Baleen)
  --identity <identity>      Codesign identity (default: BALEEN_CODESIGN_IDENTITY or Developer ID)
  --ad-hoc                   Use ad-hoc signing and skip notarization (local dry run)
  --skip-notarize            Sign with Developer ID but skip notarytool
  --notary-profile <profile> Keychain profile for notarytool (default: BALEEN_NOTARY_PROFILE)
  --notes <text>             Release notes for latest.json
  --notes-file <path>        Read release notes from a file
  --key-file <path>          Ed25519 private key file (default: BALEEN_UPDATE_PRIVATE_KEY)
  --publish                  Upload artifacts with gh release create
EOF
  exit 2
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)
      [[ -n "${2:-}" ]] || usage
      VERSION="$2"
      shift 2
      ;;
    --repo)
      [[ -n "${2:-}" ]] || usage
      REPO="$2"
      shift 2
      ;;
    --identity)
      [[ -n "${2:-}" ]] || usage
      IDENTITY="$2"
      shift 2
      ;;
    --ad-hoc)
      AD_HOC=1
      shift
      ;;
    --skip-notarize)
      SKIP_NOTARIZE=1
      shift
      ;;
    --notary-profile)
      [[ -n "${2:-}" ]] || usage
      NOTARY_PROFILE="$2"
      shift 2
      ;;
    --notes)
      [[ -n "${2:-}" ]] || usage
      NOTES="$2"
      shift 2
      ;;
    --notes-file)
      [[ -n "${2:-}" ]] || usage
      NOTES_FILE="$2"
      shift 2
      ;;
    --key-file)
      [[ -n "${2:-}" ]] || usage
      KEY_FILE="$2"
      shift 2
      ;;
    --publish)
      PUBLISH=1
      shift
      ;;
    -h|--help)
      usage
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage
      ;;
  esac
done

if (( AD_HOC )); then
  IDENTITY="-"
fi

if [[ -z "$REPO" ]]; then
  remote="$(git remote get-url origin 2>/dev/null || true)"
  case "$remote" in
    git@github.com:*)
      REPO="${remote#git@github.com:}"
      REPO="${REPO%.git}"
      ;;
    https://github.com/*)
      REPO="${remote#https://github.com/}"
      REPO="${REPO%.git}"
      ;;
  esac
fi
if [[ -z "$REPO" ]]; then
  REPO="daigo38/Baleen"
fi

PLIST="Resources/Info.plist"
PLIST_VERSION="$(plutil -extract CFBundleShortVersionString raw "$PLIST")"
BUILD="$(plutil -extract CFBundleVersion raw "$PLIST")"
if [[ -n "$VERSION" && "$VERSION" != "$PLIST_VERSION" ]]; then
  echo "Version mismatch: --version ($VERSION) does not match CFBundleShortVersionString ($PLIST_VERSION) in $PLIST. Update $PLIST first." >&2
  exit 2
fi
VERSION="${VERSION:-$PLIST_VERSION}"
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Invalid version: $VERSION" >&2
  exit 2
fi
if [[ ! "$BUILD" =~ ^[0-9]+$ ]]; then
  echo "Invalid CFBundleVersion in $PLIST: $BUILD" >&2
  exit 2
fi

if [[ -n "$NOTES_FILE" ]]; then
  if [[ ! -f "$NOTES_FILE" ]]; then
    echo "Notes file not found: $NOTES_FILE" >&2
    exit 2
  fi
  NOTES="$(cat "$NOTES_FILE")"
fi

if [[ -n "$KEY_FILE" && ! -f "$KEY_FILE" ]]; then
  echo "Key file not found: $KEY_FILE" >&2
  exit 2
fi
HAS_PRIVATE_KEY=0
if [[ -n "$KEY_FILE" || -n "${BALEEN_UPDATE_PRIVATE_KEY:-}" ]]; then
  HAS_PRIVATE_KEY=1
fi

if (( ! AD_HOC )) && (( ! HAS_PRIVATE_KEY )); then
  echo "Set BALEEN_UPDATE_PRIVATE_KEY or pass --key-file (or use --ad-hoc for a local dry run)." >&2
  exit 2
fi

PUBKEY="${BALEEN_UPDATE_PUBKEY:-}"
if [[ -z "$PUBKEY" ]] && (( HAS_PRIVATE_KEY )); then
  if [[ -n "$KEY_FILE" ]]; then
    PUBKEY="$(bun scripts/update-sign.ts pubkey --key-file "$KEY_FILE")"
  else
    PUBKEY="$(bun scripts/update-sign.ts pubkey)"
  fi
fi
if [[ -z "$PUBKEY" ]]; then
  echo "Warning: BALEEN_UPDATE_PUBKEY is not set; the app bundle will not embed an update public key." >&2
fi

NOTARIZE=0
if (( ! AD_HOC )) && (( ! SKIP_NOTARIZE )); then
  if [[ -z "$NOTARY_PROFILE" ]]; then
    echo "Set BALEEN_NOTARY_PROFILE or pass --notary-profile <profile>, or use --skip-notarize." >&2
    exit 2
  fi
  NOTARIZE=1
fi

if (( PUBLISH )) && [[ -z "$REPO" ]]; then
  echo "--publish requires --repo <owner/repo> or BALEEN_GITHUB_REPO." >&2
  exit 2
fi

FEED_URL=""
if [[ -n "$REPO" ]]; then
  FEED_URL="https://github.com/$REPO/releases/latest/download/latest.json"
fi

echo "Packaging Baleen $VERSION (build $BUILD)"
BALEEN_CODESIGN_IDENTITY="$IDENTITY" \
BALEEN_UPDATE_FEED_URL="$FEED_URL" \
BALEEN_UPDATE_PUBKEY="$PUBKEY" \
scripts/package.sh

APP="$ROOT/.build/Baleen.app"
RELEASE_DIR="$ROOT/.build/release/$VERSION"
rm -rf "$RELEASE_DIR"
mkdir -p "$RELEASE_DIR"
ZIP_PATH="$RELEASE_DIR/Baleen-$VERSION-macos.zip"
DMG_PATH="$RELEASE_DIR/Baleen-$VERSION-macos.dmg"
STABLE_DMG_PATH="$RELEASE_DIR/Baleen-macos.dmg"
LATEST_JSON="$RELEASE_DIR/latest.json"

if (( NOTARIZE )); then
  echo "Submitting Baleen.app for notarization"
  NOTARIZE_ZIP="$RELEASE_DIR/Baleen-app-notarize.zip"
  ditto -c -k --keepParent "$APP" "$NOTARIZE_ZIP"
  xcrun notarytool submit "$NOTARIZE_ZIP" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$APP"
  xcrun stapler validate "$APP"
  rm -f "$NOTARIZE_ZIP"
fi

ditto -c -k --keepParent "$APP" "$ZIP_PATH"

DMG_STAGE="$RELEASE_DIR/.dmg-staging"
mkdir -p "$DMG_STAGE"
ditto "$APP" "$DMG_STAGE/Baleen.app"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create -volname "Baleen" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DMG_PATH" >/dev/null
rm -rf "$DMG_STAGE"

if (( NOTARIZE )); then
  echo "Submitting DMG for notarization"
  xcrun notarytool submit "$DMG_PATH" --keychain-profile "$NOTARY_PROFILE" --wait
  xcrun stapler staple "$DMG_PATH"
  xcrun stapler validate "$DMG_PATH"
fi
cp "$DMG_PATH" "$STABLE_DMG_PATH"

SHA256="$(shasum -a 256 "$ZIP_PATH" | awk '{print $1}')"
if [[ -n "$REPO" ]]; then
  DOWNLOAD_URL="https://github.com/$REPO/releases/download/v$VERSION/Baleen-$VERSION-macos.zip"
else
  DOWNLOAD_URL=""
  echo "Warning: GitHub repo is not configured; latest.json url will be empty." >&2
fi

SIGNATURE=""
if (( HAS_PRIVATE_KEY )); then
  if [[ -n "$KEY_FILE" ]]; then
    SIGNATURE="$(bun scripts/update-sign.ts sign --version "$VERSION" --sha256 "$SHA256" --url "$DOWNLOAD_URL" --key-file "$KEY_FILE")"
  else
    SIGNATURE="$(bun scripts/update-sign.ts sign --version "$VERSION" --sha256 "$SHA256" --url "$DOWNLOAD_URL")"
  fi
else
  echo "Warning: no signing key provided; writing latest.json with an empty signature (dry run only)." >&2
fi

PUB_DATE="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"
VERSION="$VERSION" BUILD="$BUILD" PUB_DATE="$PUB_DATE" NOTES="$NOTES" \
DOWNLOAD_URL="$DOWNLOAD_URL" SHA256="$SHA256" SIGNATURE="$SIGNATURE" LATEST_JSON="$LATEST_JSON" \
bun -e '
const { writeFileSync } = require("node:fs");
const data = {
  version: process.env.VERSION,
  build: Number(process.env.BUILD),
  pub_date: process.env.PUB_DATE,
  notes: process.env.NOTES ?? "",
  url: process.env.DOWNLOAD_URL ?? "",
  sha256: process.env.SHA256,
  signature: process.env.SIGNATURE ?? "",
};
writeFileSync(process.env.LATEST_JSON, JSON.stringify(data, null, 2) + "\n");
'

GH_CMD=(gh release create "v$VERSION" "$ZIP_PATH" "$DMG_PATH" "$STABLE_DMG_PATH" "$LATEST_JSON" --title "Baleen $VERSION")
if [[ -n "$NOTES" ]]; then
  GH_CMD+=(--notes "$NOTES")
else
  GH_CMD+=(--generate-notes)
fi
if [[ -n "$REPO" ]]; then
  GH_CMD+=(--repo "$REPO")
fi

echo "Release artifacts:"
echo "  ZIP:         $ZIP_PATH"
echo "  DMG:         $DMG_PATH"
echo "  DMG latest:  $STABLE_DMG_PATH"
echo "  latest.json: $LATEST_JSON"
echo "  SHA-256:     $SHA256"
echo "  Feed URL:    ${FEED_URL:-<not configured>}"
printf 'Publish command:\n  '
printf '%q ' "${GH_CMD[@]}"
printf '\n'

if (( PUBLISH )); then
  "${GH_CMD[@]}"
fi
