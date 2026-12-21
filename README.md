# <img src="src/mark.svg" width="40" alt="" align="center"> Spellcraft for macOS and Windows

**Turn a $1 API key into ~12,500 sharper prompts—and noticeably better code—without leaving your editor.**

Spellcraft is a lightweight desktop app for macOS and Windows that rewrites a selected prompt in the app where you wrote it. Press **⌘⇧E** on Mac or **Ctrl+Shift+E** on Windows to get one streamed rewrite. If nothing is selected but the cursor is in a supported text box, Spellcraft rewrites everything in that box (up to 20,000 characters; never terminal scrollback). Choose **Replace** to update the original selection, **Copy** to put it on the clipboard, or **Retry** to rewrite the original again. Escape closes the popup and cancels an active request.

<img src="docs/welcome.png" width="680" alt="Spellcraft setup on macOS">

## Why $1 here saves hours in your codebase

Modern LLMs and coding agents are built around structured system-instruction prompts. When you send them a vague, off-the-cuff prompt (`"fix the broken checkout"`, `"code for login"`, `"why is it slow"`), the model is forced to guess your scope, skip reading existing code, invent assumptions, and generate bloated diffs you have to debug and rewrite.

The problem usually isn't the model—it's the gap between what you typed and the instructions that actually steer it. Spellcraft closes that gap before your prompt ever reaches your coding agent:

- **Before:** `code for login`
- **After (1 keystroke):** `Write the code for login, including the credential submission flow, success and failure handling, and a check that valid credentials succeed while invalid ones are rejected. State any assumptions about the stack or authentication approach.`

### What $1 actually buys you

Spellcraft uses your own [OpenRouter](https://openrouter.ai) API key. With the default model (`DeepSeek V4.1 Flash 1214`), rewrites cost roughly **$0.08 per 1,000 prompts** (see [model benchmarks](docs/vague-prompt-test.md)):

- **$1 ≈ 12,500 rewrites**—months of daily coding.
- **Fewer wasted agent turns:** A clear, scoped prompt on the first try avoids multiple rounds of expensive frontier-model retries, half-broken refactors, and review churn.
- **Built-in system-prompt engineering:** Spellcraft pairs your rough text with destination-aware system instructions tuned for where you're typing—giving you the leverage of well-crafted system prompts without writing boilerplate every time.

## Shape the rewrite

![A rewrite in dark mode with a choice of tone](docs/rewrite.png)

- **Destination.** Spellcraft guesses where the text is going from the app you're in (and on macOS, the browser site): a **Coding** agent, **Chat** assistant, **Image** generator, a **Human**, or **General**. Each destination uses tailored rewrite rules—for example, a Coding rewrite enforces scope, asks the agent to read relevant code first, defines how to verify the result, and never invents file names or frameworks, while a message to a person is polished rather than turned into a prompt. Click the destination in the popup to change it. Spellcraft remembers your choice for that app, and **Settings › App destinations** lists and forgets these choices.
- **Mode.** **Polish** only fixes wording, **Clarify** (the default) makes the request clear and checkable, **Spec** turns it into a short brief (goal, context, constraints, done when, out of scope), and **Shorten** tightens it. Press **⌘1**–**⌘4** on Mac or **Ctrl+1**–**Ctrl+4** on Windows in the popup. Spellcraft remembers the mode per destination.
- **Clarifying questions.** When missing details would change the result, chips under the rewrite suggest answers (for example *Audience: customers*). Click one, or choose **Other…**, to rewrite again with that detail. Turn this off in Settings.
- **Spellbook.** Optional notes about you, globally and per destination (up to 600 characters each), used only where they clearly apply.
- **Show changes.** Highlights what the rewrite added or removed, computed locally.

## Set up on Windows

Run the x64 setup executable, open Spellcraft from Start, and enter your OpenRouter key in the Windows password field. Windows Credential Manager stores it for your account. Look for the teal quill in the system tray. Choose **Settings…** or **New prompt…**. Direct Replace works in supported native edit controls. Other apps may offer selection capture and Copy only. See [Windows setup, signing, build and verification](docs/windows.md).

## Set up on macOS

1. Open the Apple silicon disk image and drag Spellcraft to Applications. This local development build is ad hoc signed. It has not been notarized for public distribution.
2. Open Spellcraft and choose **Add API Key…**. Paste a personal [OpenRouter key](https://openrouter.ai/settings/keys) in the secure macOS dialog. Requests use that account’s credits.
3. Choose **Grant Access…** to allow text selection through macOS Accessibility. If macOS requests a restart, quit Spellcraft from the menu bar and reopen it. You can also use **New Prompt…** without this permission.
4. Choose **Finish Setup**. In **Settings**, choose a model or enter a custom OpenRouter model ID. Click the shortcut keys to record a new combination with Command, Option, or Control and a letter, digit, or Space. Enable the floating **Enhance** button or launch at login if desired.
5. Close Settings. The quill in the menu bar offers **New Prompt…**, **Settings…**, and **Quit Spellcraft**.

## What leaves the device

Spellcraft sends the selected text (or the focused text box's contents when nothing is selected), or a submitted manual entry, and its rewrite instructions to OpenRouter for the chosen model. The instructions include the chosen destination's rules, any clarifying answers you clicked, and your Spellbook notes for that destination. They never include the app's name, its bundle identifier or the page address, which Spellcraft uses only on the device to pick the destination. Selecting text alone does not start a request. A retry makes another request. The eye beside **Remaining credits** in Settings turns showing your balance on or off, and Spellcraft remembers the choice. While it is on, opening Settings asks OpenRouter for your current balance. It is off by default, and while it is off the balance is never requested or shown. Settings stay local. Keys are stored in macOS Keychain or Windows Credential Manager. The app has no prompt history, analytics service, or Supabase dependency. Spellcraft keeps a small local log file for troubleshooting (`~/Library/Logs/com.spellcraft.desktop/` on Mac, `%LOCALAPPDATA%\com.spellcraft.desktop\logs\` on Windows). It records events and errors, never prompt text, rewrites or keys. If saved settings cannot be read, Spellcraft keeps the damaged file beside the new one as `preferences.json.damaged-<time>` instead of overwriting it.

On macOS, the optional floating button uses selection metadata. Some apps omit selection notifications or coordinates. The shortcut may still work there. If neither a selection nor the focused text box can be read, the popup opens with an empty text box. To see why, run `log stream --predicate 'subsystem == "com.spellcraft.desktop"'` while pressing the shortcut. Spellcraft logs only the reason and the text length, never the text. Type or paste a prompt, then click **Enhance** or press **⌘Return**.

On macOS, direct replacement requires a matching app, window, field, range, text, and writable Accessibility selection. If an editor accepts the edit of the selection but does not apply it, as rich editors in web views do, Spellcraft writes the field's whole text with only the selection replaced, and only while the field still holds the captured text. It then reads the field back and says so if the rewrite is not there. The app does not simulate typing or paste commands. For unverified targets, recognized terminal panes, a selection that changed, and **New Prompt…** entries, **Replace** never writes to another app: it puts the rewrite into the popup's own text box in place of your prompt, so you can edit it or enhance it again. Only an explicit Copy changes the clipboard. See [compatibility and test coverage](docs/verification.md).

## Develop on macOS

To build for Windows from this Mac, use [the Windows instructions](docs/windows.md) and `npm run package:windows`.

Use macOS with Xcode, the Rust toolchain, Node.js 24 and npm. Quit the installed copy first so it releases its shortcut. The development build uses the same Keychain service and preferences.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
npm ci
npm run tauri -- dev
```

The Tauri app uses a React and TypeScript interface. In `src-tauri/src/`:

- `session.rs` owns a popup session from Capture through the streamed rewrite to Replace: phases, request ids, cancellation, Retry and the Replace fallbacks.
- `desktop.rs` is the interface to the operating system. `macos.rs` (with the Objective-C bridge in `mac.m`) and `windows.rs` implement it; tests use an in-memory fake.
- `preferences.rs` loads, versions and saves `preferences.json`; `credentials.rs` validates and stores the OpenRouter key; `openrouter.rs` streams rewrites and reads credits.
- `commands.rs` and `ui.rs` are the thin Tauri layer; `main.rs` wires everything together.

`core/` holds the rewrite instructions (`prompt.rs`) and the OpenRouter stream rules (`sse.rs`), shared with the eval harness. The UI calls Rust only through `src/ipc.ts`, whose types in `src/bindings/` are generated from the Rust types. After changing a type the UI receives, run `UPDATE_BINDINGS=1 cargo test --manifest-path src-tauri/Cargo.toml`; the normal test run fails while they differ. Run these checks from the project directory (CI runs the same ones on every push, see `.github/workflows/ci.yml`).

```sh
npm run build
npx playwright install chromium --only-shell
npm test
cargo test --manifest-path core/Cargo.toml --all-features
cargo test --manifest-path src-tauri/Cargo.toml
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo test --manifest-path evals/Cargo.toml
npm run package
```

Before changing the rewrite instructions in [prompt.rs](core/src/prompt.rs), run the [eval harness](evals/README.md). `npm run eval -- --dry-run` shows the exact requests at no cost. A real run needs `OPENROUTER_API_KEY` and stops at a spending cap.

The package script creates and verifies the local app and disk image under `src-tauri/target/release/bundle/`. Rebuilding an ad hoc signed app may prompt macOS to request permissions again. Keep keys and machine configuration outside the repository.

See the [brand guide](docs/brand.md) for the artwork, colors, voice, and how to regenerate the desktop icons.

The [original project brief](Spellcraft%20%E2%80%94%20project%20brief.md) covers longer-term platform goals.
