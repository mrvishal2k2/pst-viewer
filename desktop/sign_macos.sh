#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

APP="dist/PST Viewer.app"
IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
if [[ -z "$IDENTITY" ]]; then
  echo "Set APPLE_SIGNING_IDENTITY, e.g. 'Developer ID Application: Name (TEAMID)'." >&2
  exit 1
fi
if [[ ! -d "$APP" ]]; then
  echo "Build the app first: ./desktop/build.sh" >&2
  exit 1
fi

echo "Signing $APP with $IDENTITY"
codesign --force --deep --options runtime --timestamp \
  --entitlements desktop/entitlements.plist \
  --sign "$IDENTITY" "$APP"
codesign --verify --deep --strict --verbose=2 "$APP"

if [[ -n "${APPLE_NOTARY_PROFILE:-}" ]]; then
  ZIP="dist/PST-Viewer-notarize.zip"
  ditto -c -k --keepParent "$APP" "$ZIP"
  echo "Submitting for notarization with keychain profile $APPLE_NOTARY_PROFILE"
  xcrun notarytool submit "$ZIP" --keychain-profile "$APPLE_NOTARY_PROFILE" --wait
  xcrun stapler staple "$APP"
  spctl --assess --type execute --verbose=2 "$APP" || true
  echo "Notarized and stapled."
elif [[ -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
  ZIP="dist/PST-Viewer-notarize.zip"
  ditto -c -k --keepParent "$APP" "$ZIP"
  echo "Submitting for notarization as $APPLE_ID"
  xcrun notarytool submit "$ZIP" \
    --apple-id "$APPLE_ID" \
    --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD" \
    --wait
  xcrun stapler staple "$APP"
  spctl --assess --type execute --verbose=2 "$APP" || true
  echo "Notarized and stapled."
else
  echo "Signed. Set APPLE_NOTARY_PROFILE or APPLE_ID/APPLE_TEAM_ID/APPLE_APP_PASSWORD to notarize." >&2
fi
