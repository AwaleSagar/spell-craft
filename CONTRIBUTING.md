# Contributing to Spellcraft

You can work on the UI, rewrite rules and tests without an OpenRouter key, desktop permissions or signing credentials.

## Start with a clean checkout

Install Git and Node.js 24 with npm. Use a fork URL if you don't have write access.
Run commands from the repository root after cloning.

```sh
git clone https://github.com/AwaleSagar/spell-craft.git
cd spell-craft
git switch -c fix/popup-focus
npm ci
npm run build
npm exec --no -- playwright install chromium --only-shell
npm test
npm run release:check
```

On Linux, add `--with-deps` after `install` if Chromium needs system libraries.
Playwright starts Vite on 127.0.0.1 port 1420 and simulates the Tauri bridge.
Close any running dev server first. Expect a build in `dist/`, passing UI tests
and a preview of the latest version's release notes. For a small first change,
edit a UI label in `src/`, check its assertions in `tests/app.spec.ts` and rerun
the build and tests. Check formatting with
`npm exec --no -- prettier --check "src/**/*.{ts,tsx,css}" tests`.

## Rust and desktop development

Install Rust via rustup. On macOS install Xcode and its command line tools.
On Windows use the MSVC Rust host, Visual Studio Build Tools with Desktop
development with C++, a Windows SDK and WebView2. Reopen your terminal after
installation. If zsh can't find Cargo, run `source "$HOME/.cargo/env"`.
Run `rustup install` at the repository root to install the toolchain and
components from [rust-toolchain.toml](rust-toolchain.toml).

Run the checks for the code you touched. The shared rewrite and stream rules
live in `core/`. The [eval harness](evals/README.md) uses those same rules.

```sh
cargo fmt --check --manifest-path core/Cargo.toml
cargo clippy --locked --manifest-path core/Cargo.toml --all-targets --all-features -- -D warnings
cargo test --locked --manifest-path core/Cargo.toml --all-features
cargo fmt --check --manifest-path evals/Cargo.toml
cargo clippy --locked --manifest-path evals/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path evals/Cargo.toml
cargo run --locked --manifest-path evals/Cargo.toml -- --dry-run
```

For prompt changes, include the affected eval cases and what changed in the
dry run. Live evals cost money and need a separate environment key.

For the native app in `src-tauri/`, build the UI first. On macOS or Windows run

```sh
npm run build
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml
npm run tauri -- dev
```

Quit any installed copy first so the shortcut is free. Look for the quill in
the menu bar or system tray. Quit from that menu when done. Use disposable
text for [manual tests](docs/verification.md). Live rewrites use your own
OpenRouter credit. If you changed Rust types exposed to the UI, rerun the
app tests with `UPDATE_BINDINGS=1` set for that command, review and commit
`src/bindings/`, then rerun without the variable.

### Keep Accessibility access between builds

macOS ties an Accessibility grant to the app's code signature. The default ad hoc
signature changes with every build, so each new build loses the grant. To keep it,
sign with the same certificate each time. A free Apple Development certificate
from Xcode works for your own Mac. List yours, then package with its name.

```sh
security find-identity -v -p codesigning
APPLE_SIGNING_IDENTITY="Apple Development: Your Name (TEAMID)" npm run package
```

You need to grant access once more after switching from ad hoc signing. macOS may
also ask to let the newly signed app use your saved OpenRouter key.

A **Developer ID Application** certificate makes the same command notarize the
build with Apple, for sharing with other people. See [the release guide](docs/releasing.md#build-and-test).

## Propose the change

- For a bug, include the OS, app version, steps, expected result and actual result. Remove private drafts and credentials from logs and screenshots. Never commit keys, certificates or `.env.local`.
- Add a regression test where possible. Put a plain-language bullet under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md) for user-visible changes. Group bullets under Added, Changed, Fixed, Removed or Security. Leave version numbers and dated entries to the [release process](docs/releasing.md).
- Review `git status` and `git diff --check`, commit the relevant files, then run `git push -u origin HEAD`. Open a pull request against `AwaleSagar/spell-craft` on `main`. Include test results, any untested platforms and screenshots for visible changes.
- Check [CI Gate](.github/workflows/ci.yml) on the pull request. It covers formatting, workflow lint, security audits, UI, core, evals and native tests on both desktops. A separate job tries the app in real Windows browsers. Open the failed job to find the exact command to reproduce.
