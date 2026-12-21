# Spellcraft — project brief

Dec 21, 2026 · @Sagar Awale

## Overview

Spellcraft is a desktop app that turns rough AI prompts into clear, well-structured ones, in any app. Select text, press a hotkey, and a popup offers an improved version you can drop back in place.

- **Name:** Spellcraft (formerly prompt-enhancer)
- **Platforms:** Windows, macOS, Linux
- **AI engine:** OpenRouter (required)

## Problem

Most people write short, vague prompts and get weak AI answers. Rewriting a prompt well takes skill and time, and switching to a separate tool breaks focus. Spellcraft fixes the prompt where it is written, with one keystroke.

## How it works

1. Write a rough prompt in any app: a browser, Slack, VS Code, Notes.
2. Select the text.
3. Press the Spellcraft hotkey (for example Ctrl+Shift+Space).
4. Spellcraft copies the selection, then restores whatever was on the clipboard.
5. It sends the text to OpenRouter with an “enhance this prompt” system prompt.
6. A popup next to the cursor shows the improved prompt as it streams in.
7. Choose Replace, Copy or Retry. Replace pastes the new prompt over the original.

## Core features (v1)

Version 1 does one job well: hotkey in, better prompt out.

- Global hotkey that works in any app, customizable
- Grab selected text from any app
- Floating popup with the streamed result
- Replace, Copy and Retry buttons
- Settings: OpenRouter API key, model picker, hotkey
- API key stored in the OS keychain
- Runs in the system tray and starts at login

Later: enhancement modes (more detailed, shorter, structured), prompt history, custom system prompts, auto-popup on selection.

## Tech stack

Tauri 2 gives one codebase for all three platforms, with installers of about 5–10 MB.

| Layer | Choice | Role |
| --- | --- | --- |
| App framework | Tauri 2 | Packages the app for Windows, macOS and Linux |
| Core | Rust | Hotkey, clipboard, simulated copy and paste, API calls |
| UI | TypeScript + React | Popup and settings screens |
| Clipboard | `arboard` crate | Read and restore the clipboard |
| Key presses | `enigo` crate | Simulate Ctrl/Cmd+C and Ctrl/Cmd+V |
| Key storage | `keyring` crate | Save the API key in the OS keychain |
| HTTP | `reqwest` crate | Streamed calls to OpenRouter |

*Diagram: The Rust core does the work; the API key never reaches the UI (Spellcraft architecture · 5 parts)*

Selected text goes from any app into the Rust core, out to OpenRouter, and back through the popup. The key comes only from the OS keychain.

Reference project: Pot (`pot-app/pot-desktop`), an open-source Tauri app with the same select, hotkey and popup flow.

## OpenRouter integration

Every enhancement goes through OpenRouter. One key gives access to many models (Claude, GPT, Gemini, Llama and more).

1. The user pastes an OpenRouter API key on first launch.
2. Spellcraft saves it in the OS keychain: Windows Credential Manager, macOS Keychain, or Linux Secret Service.
3. The Rust core makes the API call, so the key never touches the UI code.
4. The request goes to `POST https://openrouter.ai/api/v1/chat/completions`, an OpenAI-compatible format.
5. The response is streamed so the popup fills word by word.
6. The default model is a fast, low-cost one, and users can pick any OpenRouter model in settings.

Never ship a developer’s own key inside the app: anyone can pull it out of the installer. If Spellcraft supplies the key, requests must go through a small proxy server that holds it.

## Platform support

Windows and macOS get full support, and Linux depends on the display system.

| Platform | Support | Notes |
| --- | --- | --- |
| Windows | Full | Easiest: hotkeys, simulated keys and overlays just work |
| macOS | Full | Users grant Accessibility permission once |
| Linux (X11) | Full | Selected text can be read directly, without copying |
| Linux (Wayland) | Limited | Global hotkeys and simulated typing are restricted, so it needs workarounds |

## Build roadmap

Build the core loop first, then polish, then ship on every platform.

1. **Prototype:** hotkey, grab text, call OpenRouter, show the result. Windows or macOS only.
2. **Version 1:** popup UI, Replace/Copy/Retry, settings screen, keychain storage, tray icon.
3. **Cross-platform:** macOS permission flow, Linux X11, installers for all three platforms.
4. **Release:** publish on GitHub Releases, claim `spellcraft` on npm, add auto-update.
5. **Later:** enhancement modes, history, Wayland support, optional browser extension.

## Open decisions

- [ ] Whose OpenRouter key: each user’s own (simplest), or Spellcraft’s through a proxy server?
- [ ] Trigger: hotkey only, or also auto-popup on text selection?
- [ ] Output: one improved prompt, or several options per request?
- [ ] Business model: free and open source, or paid?
- [ ] Domain: spellcraft.com, .dev and .app are taken; .ai expires on 21 Dec 2026. Consider getspellcraft.dev or similar.
