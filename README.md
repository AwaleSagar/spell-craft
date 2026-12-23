<p align="center">
  <img src="src/mark.svg" width="72" alt="Spellcraft logo">
</p>

<h1 align="center">Spellcraft</h1>

<p align="center">
  <strong>Select a rough prompt in any app, press one shortcut, and get a clearer one back in place.</strong>
</p>

<p align="center">
  <img src="docs/rewrite.png" width="438" alt="The Spellcraft popup showing a rewritten Slack message with tone suggestions and Replace, Copy and Retry buttons">
</p>

Spellcraft is a small menu bar (macOS) and system tray (Windows) app. It rewrites the text you've selected so that coding agents, chatbots, image generators and people understand it the first time. It uses your own [OpenRouter](https://openrouter.ai) key. With the default model, 1,000 rewrites cost about $0.08.

**You type:** `code for login`

**Spellcraft returns:**

> Write the code for login, including the credential submission flow, success and failure handling, and a check that valid credentials succeed while invalid ones are rejected. State any assumptions about the stack or authentication approach.

## What you need

- macOS 12 or later, or Windows 10/11 (x64)
- An [OpenRouter API key](https://openrouter.ai/settings/keys) with a few dollars of credit

## Install

Check [GitHub Releases](https://github.com/AwaleSagar/spell-craft/releases) for published builds and see [what changed](CHANGELOG.md). If no release is visible to you, [build from source](#build-from-source).

Download the installer for your computer and `SHA256SUMS` from the same release. Before opening the installer, run `shasum -a 256 <file>` on macOS or `Get-FileHash -Algorithm SHA256 <file>` in PowerShell, replacing `<file>` with the download path. Check that the hash matches the line for your file. If it differs, stop and download again.

### macOS

1. On Apple silicon, open the `_arm64.dmg` download and drag **Spellcraft** to **Applications**.
2. Open it and confirm that you want to open an app downloaded from the internet. Releases after 0.3.0 are notarized by Apple. Version 0.3.0 isn't, so if macOS blocks it, go to **System Settings › Privacy & Security** and choose **Open Anyway**.
3. Choose **Add API Key…** and paste your OpenRouter key. It's stored in your Keychain.
4. Choose **Grant Access…** and give Spellcraft access to other apps. You do this once, and it then works across your Mac.
   - **macOS 27.3 or later:** under **System & App Protection Override**, click **+** and add Spellcraft. Click **Override System Protections**, not **Choose Apps**, and confirm each step. [Why macOS words it this way](#troubleshooting).
   - **Earlier versions:** turn **Spellcraft** on in the list.
5. Choose **Finish Setup**. The quill in the menu bar is how you reach Spellcraft from now on.

### Windows

1. Run the `_x64-setup.exe` download. It installs for your user only and may download the WebView2 runtime. Windows may warn about an unknown publisher because the current build uses a development certificate.
2. Open **Spellcraft** from Start and enter your OpenRouter key. It's stored in Windows Credential Manager.
3. Look for the teal quill in the system tray.

## Use it

1. Select some text in any app. If you select nothing, Spellcraft uses the whole text box you're typing in (up to 20,000 characters).
2. Press <kbd>Cmd+Shift+E</kbd> on macOS or <kbd>Ctrl+Shift+E</kbd> on Windows.
3. The rewrite streams into a popup. Then choose:
   - **Replace** to swap it into the original text
   - **Copy** to put it on the clipboard
   - **Retry** to get a different rewrite (this makes another paid request)

If Spellcraft can't read your selection, the popup opens empty. Type or paste your prompt and press <kbd>Cmd+Return</kbd> or <kbd>Ctrl+Enter</kbd>. You can also start from **New Prompt…** in the menu bar or tray.

| Action                                       | macOS                             | Windows                             |
| :------------------------------------------- | :-------------------------------- | :---------------------------------- |
| Rewrite the selection                        | <kbd>Cmd+Shift+E</kbd>            | <kbd>Ctrl+Shift+E</kbd>             |
| Replace the selection instantly              | <kbd>Cmd+Shift+U</kbd>            | <kbd>Ctrl+Shift+U</kbd>             |
| Switch mode (Polish, Clarify, Spec, Shorten) | <kbd>Cmd+1</kbd>–<kbd>Cmd+4</kbd> | <kbd>Ctrl+1</kbd>–<kbd>Ctrl+4</kbd> |
| Submit typed text                            | <kbd>Cmd+Return</kbd>             | <kbd>Ctrl+Enter</kbd>               |
| Close and cancel                             | <kbd>Esc</kbd>                    | <kbd>Esc</kbd>                      |

You can change the first two shortcuts in **Settings**.

### Replace instantly

Select text and press <kbd>Cmd+Shift+U</kbd> on macOS or <kbd>Ctrl+Shift+U</kbd> on Windows. Spellcraft rewrites it with the same model, destination and mode, and swaps it in without opening the popup. A small **Rewriting…** indicator shows while it works. Press the shortcut again to cancel, or undo in the app to get your original back.

The popup opens instead, and your text stays as it was, when:

- Nothing is selected, or the text is read-only
- You switch apps or change the selection before the rewrite arrives
- The rewrite dropped a detail from your text, such as a link, number or quoted name
- The request failed

The popup also opens if Spellcraft couldn't confirm that the text was replaced. Check the text box before you try again.

## Shape the rewrite

**Destination.** Spellcraft guesses where the text is going from the app or website you're in: **Coding agent**, **Chat assistant**, **Image generator**, **Person** or **General**. Each uses different rules. A coding prompt gets a clear scope, a "read the relevant code first" step and a way to check the result. A message to a person is only polished. Click the destination in the popup to change it. Spellcraft remembers your choice for that app, or for the current site in a browser.

**Mode.** Each destination remembers its mode.

| Mode    | What it does                                                                     |
| :------ | :------------------------------------------------------------------------------- |
| Polish  | Fixes wording only (default for Person)                                          |
| Clarify | Makes the request specific and checkable (default for everything else)           |
| Spec    | Turns it into a short brief: goal, context, constraints, done when, out of scope |
| Shorten | Tightens it                                                                      |

**Clarifying questions and evidence.** When a missing detail would change the result, suggested answers appear under the rewrite (for example _Audience: customers_). Choose a suggestion or type your own with **Other…**. For multiple questions, select the answers you want and click **Apply** to send them together. Remove an applied answer with × to rewrite without it. For Coding prompts in Clarify or Spec mode (when questions are on and not using Replace Instantly), Spellcraft can also ask for missing evidence such as an error log or failing test output. Click **Paste…**, paste the text into the multi-line field (Enter adds a line, <kbd>Cmd+Return</kbd> or <kbd>Ctrl+Enter</kbd> attaches, <kbd>Esc</kbd> closes the field), and click **Attach**. Evidence is attached word for word below the rewrite when you Copy or Replace, and recognized credentials in it stay masked. You can turn clarifying questions off in Settings.

**Leaving good drafts alone.** In Clarify for AI destinations and in Polish everywhere, Spellcraft checks how much change a draft needs. If it is already clear and complete, Spellcraft keeps it as written and shows **Looks good. No changes needed.** with **Copy** and **Rewrite anyway** (which requests a fresh rewrite). Small wording edits show a quiet **Light edit** label. In Replace Instantly, an unchanged draft leaves your selection and clipboard untouched.

**Assumptions.** When a rewrite relies on an interpretation you left open, Spellcraft lists it under the rewrite as **Assumed: …**. Remove an assumption to rewrite without it and leave that point open. Removed assumptions can be restored.

**Spellbook and project notes.** Short notes about you (up to 600 characters each), either for everything or for one destination, for example "I write Rust" for Coding. You can also save up to 20 named projects under **Projects** in Settings, switch between them from the popup when at least one exists, and see when a project note was last reviewed (with a reminder after 90 days). Spellcraft adds global, project and destination notes only where they apply.

**Show changes.** Click a highlighted change to revert it. Click it again to restore it. Copy and Replace use the edits you kept.

**Fix.** If Spellcraft flags a missing detail or a rewrite that missed a mode requirement, review the warning. Choose **Fix** to ask the model to correct it.

## Settings

Open **Settings…** from the menu bar or tray to:

- Pick a model, or enter any OpenRouter model ID such as `anthropic/claude-sonnet-5.5`. The built-in choices are DeepSeek V4.1 Flash (the default), Mistral 5 Flash, MiMo V2.6 Flash, Mistral 5 Nano and GLM-5.3 Flash. See the [model comparison](docs/vague-prompt-test.md) for quality, speed and cost.
- Record new shortcuts for the popup and for **Replace Instantly**
- Turn on **Launch at login**
- Turn on the **Floating Enhance button**, which appears next to selected text (macOS only)
- Show your remaining OpenRouter credits (off by default)
- Review or forget per-app destinations under **App destinations**
- Manage saved **Projects** in the **Spellbook** section
- Choose a **Provider privacy** setting for OpenRouter routing (defaults to denying data collection; can require zero data retention or allow any provider)

## Updates

Choose **Check for Updates…** from the menu bar or tray, or open **Settings**. Spellcraft also looks once a day and changes that menu item to **Update to…** when a new version is out. You can turn this off with **Check automatically**.

- **macOS:** Spellcraft downloads the update, checks its signature and installs it when you choose **Install Update**. Restart to start using it.
- **Windows:** Spellcraft opens the download page. A copy from the Microsoft Store is updated by the Store.

**About Spellcraft** shows your version and links to release notes, privacy and support. **Copy Version Info** gives you the details to include in a bug report. Version 0.3.0 and earlier can't check for updates, so install the next version yourself.

## Privacy

- A rewrite sends the draft, instructions, relevant Spellbook notes and clarifying answers to OpenRouter. Changing modes or destinations and applying answers can start another paid request. **Retry** and **Fix** can also send the previous attempt. Selecting text alone sends nothing.
- Spellcraft masks recognized credentials before sending a draft or pasted evidence. For your draft, Copy and Replace restore matching placeholders locally. For pasted evidence, credentials stay masked in what is sent, shown, copied and pasted. A warning appears if a draft placeholder is missing. Detection can miss secrets, so remove sensitive material before rewriting and check the result before sharing it.
- **Provider privacy** defaults to denying provider data collection via OpenRouter. You can switch to zero data retention or allow any provider in Settings. If no provider for the selected model meets your setting, Spellcraft shows an error and never falls back to a looser policy.
- The app name and web address are used on your device to pick a destination. They are never sent.
- Your key stays in the macOS Keychain or Windows Credential Manager.
- **Check for Updates** downloads a small file from GitHub, which sees your IP address as with any download. It sends nothing about you or your text. Turn off **Check automatically** in Settings to check only when you ask.
- There's no prompt history, account or analytics. A local log records errors, never your text or key:
  - macOS: `~/Library/Logs/com.spellcraft.desktop/`
  - Windows: `%LOCALAPPDATA%\com.spellcraft.desktop\logs\`

## Troubleshooting

**Replace put the rewrite in the popup instead of my app.**
Spellcraft only writes into another app when it can confirm the same field still holds the same selected text. If it can't, for example because the selection changed, the target is a terminal or the app doesn't allow it, the rewrite goes into the popup so you can edit it or Copy it. On Windows, direct Replace works in standard Windows text boxes and in text boxes on web pages. In web pages it pastes the rewrite, then restores your clipboard. Most other apps support Copy only.

**Replace in Antigravity on macOS.**
Select the words to change in the Agent input and leave the selection in place until Replace finishes. If Antigravity ignores both direct edits, Spellcraft can use Antigravity’s Paste command for that selection. This temporarily puts the rewrite on the Mac clipboard. Spellcraft saves the previous contents in memory and restores them unless the clipboard changes. If the clipboard can't be preserved or the edit can't be confirmed, check the original field before using Copy and pasting manually.

**The popup opens empty.**
Spellcraft couldn't read the selection. On macOS, check that Spellcraft's Settings shows **Allowed** next to Accessibility access. Some apps don't share their selection at all. Paste your text into the popup instead. To see the reason on macOS, run this command while you press the shortcut. It logs only the reason and the text length.

```bash
log stream --predicate 'subsystem == "com.spellcraft.desktop"'
```

**The shortcut does nothing.**
Another app may already use it. Record a different one in Settings. If you're running a development build, quit the installed copy first.

**The floating button doesn't appear.**
It needs Accessibility access. Some apps don't report selections, but the shortcut may still work in them.

**macOS asks for Accessibility access again after an update.**
macOS ties the grant to the app's signature. Version 0.2.0 was ad hoc signed, so updating from it needs access once more. Releases after 0.3.0 use a new certificate, so updating from 0.3.0 or earlier needs access once more. After that, the grant carries over while the certificate stays the same. Spellcraft asks again whenever macOS drops it. The switch may still look on. If so, select Spellcraft in the Accessibility list, remove it with **−**, then add it again with **+**. Local builds are ad hoc signed unless you [sign them with a certificate](CONTRIBUTING.md#keep-accessibility-access-between-builds).

**macOS asks me to choose apps, or warns about overriding protections.**
From macOS 27.3, macOS shows this sheet when you add an app like Spellcraft. Spellcraft can't hide it or answer it. **Choose Apps** limits Spellcraft to the apps you pick. **Override System Protections** covers every app. The warning is serious: macOS has no smaller permission that covers every app, so this one would also let an app read your data and keystrokes. Spellcraft uses it only to read the text you ask it to rewrite, write the rewrite back and, if you turn on the floating button, notice selections. If you'd rather limit it, choose your apps. Spellcraft then works in those and leaves the rest alone. To change from chosen apps to every app, remove Spellcraft with **−** and add it again. Apps you allowed before updating to 27.3 keep their access, so they never show this sheet.

**Access is on, but Spellcraft doesn't work in one app.**
If Settings shows **Allowed**, you don't need to grant access to that app. macOS and the apps themselves still set limits:

- Password fields are never read, and some apps don't share their text or don't accept edits. Use Copy there.
- Chrome, Slack, VS Code and similar apps share text only after another app asks. Spellcraft asks for you, so the first try may take a moment.
- macOS requires you to turn the switch on yourself. No app can grant itself access. On a managed Mac, your organization may control it.
- The grant applies to one user account on one Mac.

More detail: [app compatibility and test coverage](docs/verification.md) · [Windows notes](docs/windows.md)

## Build from source

See [Contributing](CONTRIBUTING.md) for setup and tests on both platforms. On a Mac with Rust, Node.js 24, npm and Xcode, run

```bash
npm ci
npm run package
```

This creates `src-tauri/target/release/bundle/dmg/Spellcraft-<arch>.dmg` for your Mac. On Windows, use `npm ci` and `npm run tauri -- build --bundles nsis -- --locked` for a local unsigned build. For development, run `npm run tauri -- dev`.

Maintainers can [build a signed Windows installer from macOS](docs/windows.md) and [prepare and verify a GitHub release](docs/releasing.md).
