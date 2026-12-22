# Changelog

Add user-visible changes under **Unreleased**. The first dated section supplies the
GitHub release notes. Dates identify builds. See [Releases](https://github.com/AwaleSagar/spell-craft/releases)
for published downloads and [the release guide](docs/releasing.md) for the process.

## [Unreleased]

### Added

- Review individual edits in **Show changes**, apply several answers together, and remove answers to revise a rewrite.
- The popup flags missing details, offers **Fix**, and masks recognized credentials before sending drafts. Copy and Replace restore matching placeholders.
- Spellcraft can remember a different destination for each recognized website on macOS.
- The evaluation tool supports repeated trials, follow-up answers and comparisons of downstream model responses.

- Contributor setup, a pull request checklist and a release guide with checks for version consistency, release notes and installer checksums.

### Fixed

- On Windows, Replace skips fixed-size fields and checks the field’s character limit before writing so that controls cannot silently cut off a long rewrite.

- On macOS, Replace can now use Antigravity’s Paste command when the Agent input ignores both direct edits. Spellcraft verifies the selection first and restores the previous clipboard unless you copied something new.
- Spellcraft retries failed requests to enable editor accessibility after you grant access.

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
