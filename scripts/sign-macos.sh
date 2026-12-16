#!/usr/bin/env bash
# Run from the repository root after the universal --no-bundle build.
set -euo pipefail

: "${RUNNER_TEMP:?Missing runner temporary directory}"
for key in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY \
           APPLE_API_ISSUER APPLE_API_KEY APPLE_API_KEY_P8; do
  if [[ -z "${!key:-}" ]]; then
    echo "::error::Missing $key in the macos-signing environment." >&2
    exit 1
  fi
done
if [[ "$APPLE_SIGNING_IDENTITY" != "Developer ID Application: "* ]]; then
  echo "::error::Expected a Developer ID Application signing identity." >&2
  exit 1
fi

name=$(jq -er '.productName' src-tauri/tauri.conf.json)
version=$(jq -er '.version' src-tauri/tauri.conf.json)
if [[ "$GITHUB_REF_NAME" != "v$version" ]]; then
  echo "::error::Release tag does not match the Tauri version." >&2
  exit 1
fi

target=universal-apple-darwin
bundle="src-tauri/target/$target/release/bundle"
app="$bundle/macos/$name.app"
dmg="$bundle/dmg/${name}_${version}_universal.dmg"
work=$(mktemp -d "$RUNNER_TEMP/waiting-mac.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
export APPLE_API_KEY_PATH="$work/AuthKey.p8"
(umask 077 && printf '%s\n' "$APPLE_API_KEY_P8" > "$APPLE_API_KEY_PATH")
unset APPLE_API_KEY_P8

# Tauri imports the P12 into a temporary keychain, signs and staples the
# notarized app, then builds and signs the DMG containing that app.
node_modules/.bin/tauri bundle --ci --target "$target" --bundles app dmg \
  --config '{"bundle":{"macOS":{"hardenedRuntime":true}}}'
unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD

verify_signature() {
  local details
  codesign --verify --strict --verbose=2 "$1"
  details=$(codesign --display --verbose=4 "$1" 2>&1)
  if ! grep -Fxq "Authority=$APPLE_SIGNING_IDENTITY" <<< "$details"; then
    echo "::error::Unexpected signing authority for $1." >&2
    exit 1
  fi
}

verify_signature "$app"
lipo "$app/Contents/MacOS/waiting-game" -verify_arch arm64 x86_64
xcrun stapler validate "$app"
spctl --assess --type execute --verbose=2 "$app"
verify_signature "$dmg"

# The disk image is a separate download. Tauri 2.10 signs it but only
# submits the app to Apple, so wait for a ticket for the DMG itself.
xcrun notarytool submit "$dmg" --wait --output-format json \
  --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER" \
  > "$work/result.json"
jq '{id, status}' "$work/result.json"
jq -e '.status == "Accepted"' "$work/result.json" >/dev/null
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
hdiutil verify "$dmg"
spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"

# Preserve the existing download names and check the archive after extraction.
slug=${name// /.}
archive="$work/${slug}_universal.app.tar.gz"
tar -czf "$archive" -C "$bundle/macos" "$name.app"
tar -xzf "$archive" -C "$work"
codesign --verify --deep --strict "$work/$name.app"
xcrun stapler validate "$work/$name.app"
mkdir "$RUNNER_TEMP/mac-release"
mv "$archive" "$RUNNER_TEMP/mac-release/"
mv "$dmg" "$RUNNER_TEMP/mac-release/${slug}_${version}_universal.dmg"
