#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
npm run tauri -- build --bundles app -- --locked
out="$PWD/src-tauri/target/release/bundle"
app="$out/macos/Spellcraft.app"
codesign --verify --deep --strict "$app"
codesign_info=$(codesign -dv "$app" 2>&1)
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
ditto "$app" "$stage/Spellcraft.app"
ln -s /Applications "$stage/Applications"
dmg="$out/dmg/Spellcraft-$(uname -m).dmg"
hdiutil create -ov -volname Spellcraft -srcfolder "$stage" -format UDZO "$dmg"
hdiutil verify "$dmg"
shasum -a 256 "$dmg"
