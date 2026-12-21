# Changelog

Add user-visible changes under **Unreleased**. The first dated section supplies the
GitHub release notes. Dates identify builds. See [Releases](https://github.com/AwaleSagar/spell-craft/releases)
for published downloads and [the release guide](docs/releasing.md) for the process.

## [Unreleased]

### Added

- Contributor setup, a pull request checklist and a release guide with checks for version consistency, release notes and installer checksums.

## [0.2.0] - 2026-12-21

### Added

- Spellcraft now runs on Windows 10 and 11 (x64). Press **Ctrl+Shift+E** to rewrite selected text. Windows Credential Manager stores your OpenRouter key.
- Choose a destination and switch between Polish, Clarify, Spec and Shorten. Spellcraft remembers your choices by app and destination.
- Answer clarifying questions, save reusable instructions in Spellbook and use **Show changes** to compare a rewrite with your draft.
- You can show your remaining OpenRouter credits in Settings. This stays off until you enable it.

### Fixed

- Replace now checks the original selection again and reports when it can't confirm a write. On macOS it can also update rich editors that ignore direct selection edits.
- Improved handling of interrupted OpenRouter streams and invalid responses.

### Installation and limits

- **macOS 12+ on Apple silicon** — Open the DMG and drag Spellcraft to Applications. This build is ad hoc signed and isn't notarized. Grant Accessibility access for selection and replacement.
- **Windows 10/11 x64** — Run the per-user setup EXE. The development certificate isn't publicly trusted. Windows may show a publisher warning. Direct Replace works in standard Windows text boxes. Use Copy in other apps.
- Bring an OpenRouter API key with credit. Rewrites and retries use that credit.

## [0.1.0] - 2026-12-21

### Added

- Initial macOS development build. Select a prompt and press **Cmd+Shift+E** to stream a rewrite, then Replace, Copy or Retry.
- Stored the OpenRouter key in Keychain and used Accessibility to read the selected text or focused field.
