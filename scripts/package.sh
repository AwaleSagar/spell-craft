#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
npm run tauri -- build --bundles app
out="$PWD/src-tauri/target/release/bundle"
app="$out/macos/Spellcraft.app"
codesign --verify --deep --strict "$app"
mkdir -p "$out/dmg"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
ditto "$app" "$stage/Spellcraft.app"
ln -s /Applications "$stage/Applications"
dmg="$out/dmg/Spellcraft-$(uname -m).dmg"
hdiutil create -ov -volname Spellcraft -srcfolder "$stage" -format UDZO "$dmg"
hdiutil verify "$dmg"
