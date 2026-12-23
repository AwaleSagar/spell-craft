<p align="center">
  <img src="src/mark.svg" width="72" alt="Spellcraft logo">
</p>

<h1 align="center">Spellcraft</h1>

<p align="center">
  <strong>Like Grammarly, but for your prompts.</strong><br>
  Select a rough prompt in any app, press one shortcut, and get a clearer one back.
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="docs/guide.md">User guide</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="CONTRIBUTING.md">Contributing</a>
</p>

<p align="center">
  <!-- PLACEHOLDER: replace with a short demo GIF, such as docs/demo.gif -->
  <img src="docs/rewrite.png" width="438" alt="The Spellcraft popup showing a rewritten Slack message with tone suggestions and Replace, Copy and Retry buttons">
</p>

Spellcraft is a small desktop app for macOS and Windows. It turns quick, half-formed requests into prompts that coding agents, chatbots and image generators can act on, without leaving the app you're in.

**You type**

> code for login

**Spellcraft returns**

> Write the code for login, including the credential submission flow, success and failure handling, and a check that valid credentials succeed while invalid ones are rejected. State any assumptions about the stack or authentication approach.

## Features

- **Works where you write.** Rewrite selected text in place, or copy the result when an app doesn't allow direct edits.
- **Knows where the prompt is going.** Coding agents, chat assistants, image generators and people each get different rules.
- **Four levels of help.** Polish the wording, clarify the request, expand it into a spec, or shorten it.
- **Asks for what's missing.** Answer a suggested question, or attach an error log to a coding request.
- **Shows its assumptions.** Reject a guess and Spellcraft rewrites without it.
- **Remembers your project.** Save notes on your stack and conventions once, and add them to every relevant rewrite.
- **Leaves good prompts alone.** If a draft is already clear, it says so.

## Why it matters

AI tools build what you ask for, and they fill every gap with a guess. In a real project, those guesses become the wrong library, a skipped edge case or a change nobody wanted. Spellcraft helps you catch the gaps **before** the prompt is sent.

| In your project              | What Spellcraft adds                                   |
| :--------------------------- | :----------------------------------------------------- |
| **Building a feature**       | A clear scope, constraints and a definition of done    |
| **Fixing a bug**             | The actual error output, attached word for word        |
| **Keeping work consistent**  | Your stack and conventions, from saved project notes   |
| **Handing work to an agent** | A way to check the result, and assumptions you can see |

The aim is less back-and-forth, fewer surprises in review, and more of your time spent on decisions instead of rewording requests.

## Quick start

You need macOS 12+ on Apple silicon or Windows 10/11 (x64), and an [OpenRouter API key](https://openrouter.ai/settings/keys).

1. Download the installer from [Releases](https://github.com/AwaleSagar/spell-craft/releases) and open Spellcraft.
2. Add your OpenRouter key. On macOS, also grant Accessibility access.
3. Select some text and press a shortcut:

| Action                     | macOS                  | Windows                 |
| :------------------------- | :--------------------- | :---------------------- |
| Review the rewrite first   | <kbd>Cmd+Shift+E</kbd> | <kbd>Ctrl+Shift+E</kbd> |
| Replace the text instantly | <kbd>Cmd+Shift+U</kbd> | <kbd>Ctrl+Shift+U</kbd> |

You pay OpenRouter directly for what you use. With the default model, 1,000 rewrites cost about $0.08. The [user guide](docs/guide.md) covers installation, settings and troubleshooting.

## Privacy

- Your text stays on your device until you ask for a rewrite. The draft and any relevant notes and answers then go to OpenRouter.
- Recognized credentials are masked before sending. Detection can miss some, so remove sensitive text first.
- By default, Spellcraft only uses providers that don't collect your data.
- Your key stays in the macOS Keychain or Windows Credential Manager.
- There's no account, prompt history or analytics. A daily update check contacts GitHub, and you can turn it off.

[Full privacy details](docs/guide.md#privacy)

## Contributing

Built with Tauri, Rust, React and TypeScript. [Contributing](CONTRIBUTING.md) covers setup and tests, and [Issues](https://github.com/AwaleSagar/spell-craft/issues) is the place for bugs and ideas.

<!-- PLACEHOLDER: add a community link, such as Discord or GitHub Discussions -->

## License

`[LICENSE: to be chosen]`

<sub>Spellcraft is not affiliated with or endorsed by Grammarly.</sub>
