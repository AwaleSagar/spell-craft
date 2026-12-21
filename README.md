# Spellcraft for macOS

Spellcraft rewrites a selected prompt in the app where you wrote it. Press **⌘⇧E** to get one streamed rewrite. If nothing is selected but the cursor is in a text box, Spellcraft rewrites everything in that box (up to 20,000 characters; never terminal scrollback). Choose **Replace** to update the original selection, **Copy** to put it on the clipboard, or **Retry** to rewrite the original again. Escape closes the popup and cancels an active request.

![First launch of Spellcraft](docs/welcome.png)

## Set up the app

1. Open the Apple silicon disk image and drag Spellcraft to Applications. This local development build is ad hoc signed. It has not been notarized for public distribution.
2. Open Spellcraft and choose **Add API key**. Paste a personal [OpenRouter key](https://openrouter.ai/settings/keys) in the secure macOS dialog. Requests use that account’s credits.
3. Choose **Grant access** to allow text selection through macOS Accessibility. If macOS requests a restart, quit Spellcraft from the menu bar and reopen it. You can also use **New prompt** without this permission.
4. In **Settings**, choose a model or enter a custom OpenRouter model ID. Click the shortcut keys to record a new combination with Command, Option, or Control and a letter, digit, or Space. Enable the floating **Enhance** button or launch at login if desired.
5. Click **Done**. The menu bar icon opens settings and manual input or quits Spellcraft.

## What leaves the Mac

Spellcraft sends the selected text (or the focused text box's contents when nothing is selected), or a submitted manual entry, and its rewrite instructions to OpenRouter for the chosen model. Selecting text alone does not start a request. A retry makes another request. Settings stay on this Mac and the key is stored in macOS Keychain. The app has no prompt history, analytics service, or Supabase dependency.

The optional floating button uses selection metadata. Some apps omit selection notifications or coordinates. The shortcut may still work there. If neither a selection nor the focused text box can be read, the popup opens with an empty text box. To see why, run `log stream --predicate 'subsystem == "com.spellcraft.desktop"'` while pressing the shortcut. Spellcraft logs only the reason and the text length, never the text. Type or paste a prompt, then click **Enhance** or press **⌘Return**.

Direct replacement requires a matching app, window, field, range, text, and writable Accessibility selection. The app does not simulate typing or paste commands. Unverified targets and recognized terminal panes use Copy. Only an explicit Copy changes the clipboard. See [compatibility and test coverage](docs/verification.md).

## Develop

Use macOS with Xcode, the Rust toolchain, Node.js 24 and npm. Quit the installed copy first so it releases its shortcut. The development build uses the same Keychain service and preferences.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
npm ci
npm run tauri -- dev
```

The Tauri app uses a React and TypeScript interface. Rust manages request state, cancellation, preferences, and OpenRouter. The Objective-C bridge handles Accessibility, Keychain, and native panels. Run these checks from the project directory.

```sh
npm run build
npx playwright install chromium --only-shell
npm test
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run package
```

The package script creates and verifies the local app and disk image under `src-tauri/target/release/bundle/`. Rebuilding an ad hoc signed app may prompt macOS to request permissions again. Keep keys and machine configuration outside the repository.

The [original project brief](Spellcraft%20%E2%80%94%20project%20brief.md) covers longer-term platform goals.
