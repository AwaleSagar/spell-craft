#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
target=x86_64-pc-windows-gnu

for tool in cargo rustup x86_64-w64-mingw32-gcc x86_64-w64-mingw32-windres makensis; do
  if ! command -v "$tool" >/dev/null; then
    echo "Missing $tool. See docs/windows.md for Mac build prerequisites." >&2
    exit 1
  fi
done
if ! rustup target list --installed | grep -qx "$target"; then
  echo "Run rustup target add $target first." >&2
  exit 1
fi

# Pass an absolute path since NSIS runs the uninstaller hook in its build folder.
config=$(node -p 'JSON.stringify({bundle:{windows:{signCommand:{cmd:"node",args:[require("path").resolve("scripts/sign-windows.mjs"),"%1"]}}}})')
npm run tauri -- build --target "$target" --bundles nsis --config "$config"
out="src-tauri/target/$target/release"
test -s "$out/WebView2Loader.dll"
version=$(node -p "require('./src-tauri/tauri.conf.json').version")
installer="$out/bundle/nsis/Spellcraft_${version}_x64-setup.exe"
test -s "$installer"
shasum -a 256 "$installer"
