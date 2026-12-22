#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
# makensis crashes with std::bad_alloc on macOS without a UTF-8 locale.
export LC_ALL=en_US.UTF-8
target=x86_64-pc-windows-gnu

for tool in cargo rustup x86_64-w64-mingw32-gcc x86_64-w64-mingw32-windres makensis; do
  if ! command -v "$tool" >/dev/null; then
    echo "Missing $tool. See docs/windows.md for Mac build prerequisites." >&2
    exit 1
  fi
done
installed_targets=$(rustup target list --installed)
if ! grep -qx "$target" <<< "$installed_targets"; then
  echo "Run rustup target add $target first." >&2
  exit 1
fi

# Pass an absolute path since NSIS runs the uninstaller hook in its build folder.
config=$(node -p 'JSON.stringify({bundle:{windows:{signCommand:{cmd:"node",args:[require("path").resolve("scripts/sign-windows.mjs"),"%1"]}}}})')
npm run tauri -- build --target "$target" --bundles nsis --config "$config" -- --locked
out="src-tauri/target/$target/release"
test -s "$out/WebView2Loader.dll"
version=$(node -p "require('./src-tauri/tauri.conf.json').version")
installer="$out/bundle/nsis/Spellcraft_${version}_x64-setup.exe"
test -s "$installer"
shasum -a 256 "$installer"
