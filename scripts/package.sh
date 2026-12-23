#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

# A Developer ID build is for other people's Macs, so it is always notarized.
identity="${APPLE_SIGNING_IDENTITY:-}"
profile="${APPLE_NOTARY_PROFILE:-spellcraft-notary}"
public=false
# Signs updates, so that installed copies accept only ours. Kept outside the repository.
update_key="${TAURI_SIGNING_PRIVATE_KEY_PATH:-$HOME/.tauri/spellcraft-updater.key}"
if [[ "$identity" == "Developer ID Application: "* ]]; then
  public=true
  # Check both credentials now rather than after a long build.
  if ! security find-identity -v -p codesigning | grep -qF "\"$identity\""; then
    echo "error: no valid certificate named '$identity' in your keychain" >&2
    echo "       List yours with: security find-identity -v -p codesigning" >&2
    exit 1
  fi
  if [[ -z "$(node -p "require('./src-tauri/tauri.conf.json').plugins.updater.pubkey")" || ! -s "$update_key" ]]; then
    echo "error: Check for Updates needs a signing key, and the public half in src-tauri/tauri.conf.json" >&2
    echo "       See 'Create the update key' in docs/releasing.md. Looked for the private half at $update_key" >&2
    exit 1
  fi
  if ! xcrun notarytool history --keychain-profile "$profile" > /dev/null; then
    echo "error: can't reach Apple's notary service with the saved login '$profile'" >&2
    echo "       Save it with: xcrun notarytool store-credentials $profile" >&2
    exit 1
  fi
fi

# Send a file to Apple and wait. Read the status, since a rejected file
# doesn't always make notarytool exit with an error.
notarize() {
  local result id status
  echo "Notarizing $(basename "$1"). This usually takes a few minutes."
  result=$(xcrun notarytool submit "$1" --keychain-profile "$profile" --wait --output-format json) || true
  id=$(plutil -extract id raw -o - - <<< "$result" 2> /dev/null) || id=""
  status=$(plutil -extract status raw -o - - <<< "$result" 2> /dev/null) || status="no answer from Apple"
  if [[ "$status" != "Accepted" ]]; then
    echo "error: notarization of $(basename "$1") ended as '$status'" >&2
    if [[ -n "$id" ]]; then
      xcrun notarytool log "$id" --keychain-profile "$profile" >&2 || true
    fi
    exit 1
  fi
}

npm run tauri -- build --bundles app -- --locked
out="$PWD/src-tauri/target/release/bundle"
app="$out/macos/Spellcraft.app"
codesign --verify --deep --strict "$app"
codesign_info=$(codesign -dv --verbose=2 "$app" 2>&1)
if ! grep -q "flags=.*runtime" <<< "$codesign_info"; then
  echo "error: Hardened Runtime is not enabled on $app" >&2
  exit 1
fi
if grep -q "^Signature=adhoc" <<< "$codesign_info"; then
  echo "note: ad hoc signed. macOS drops Accessibility access each time this app is replaced by a new build." >&2
  echo "      Set APPLE_SIGNING_IDENTITY to a certificate name to keep it (see CONTRIBUTING.md)." >&2
fi
mkdir -p "$out/dmg"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
if $public; then
  if ! grep -qF "Authority=$identity" <<< "$codesign_info" || ! grep -q "^Timestamp=" <<< "$codesign_info"; then
    echo "error: $app needs a Developer ID signature with a secure timestamp" >&2
    exit 1
  fi
  # Staple the app as well as the disk image, so that the copy in Applications
  # opens without a network connection.
  ditto -c -k --keepParent "$app" "$stage/notarize.zip"
  notarize "$stage/notarize.zip"
  rm "$stage/notarize.zip"
  xcrun stapler staple "$app"
  spctl --assess --type execute --verbose=2 "$app"
  # What Check for Updates downloads. Made after stapling, so updates carry it too.
  archive="$out/macos/Spellcraft.app.tar.gz"
  rm -f "$archive" "$archive.sig"
  COPYFILE_DISABLE=1 tar -czf "$archive" -C "$out/macos" Spellcraft.app
  version=$(node -p "require('./src-tauri/tauri.conf.json').version")
  npm run tauri -- signer sign --private-key-path "$update_key" --app-version "$version" "$archive"
  test -s "$archive.sig"
fi
ditto "$app" "$stage/Spellcraft.app"
ln -s /Applications "$stage/Applications"
dmg="$out/dmg/Spellcraft-$(uname -m).dmg"
hdiutil create -ov -volname Spellcraft -srcfolder "$stage" -format UDZO "$dmg"
hdiutil verify "$dmg"
if $public; then
  codesign --sign "$identity" --timestamp "$dmg"
  notarize "$dmg"
  xcrun stapler staple "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$dmg"
fi
shasum -a 256 "$dmg"
