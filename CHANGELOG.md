# Changelog

Add user-visible changes under **Unreleased**. The first dated section supplies the
GitHub release notes. Dates identify builds. See [Releases](https://github.com/AwaleSagar/spell-craft/releases)
for published downloads and [the release guide](docs/releasing.md) for the process.

## [Unreleased]

## [0.4.0] - 2026-12-23

### Added

- **Check for Updates** in the menu bar, tray and Settings. On macOS, Spellcraft installs a signed update when you choose to. On Windows it opens the download page or the Microsoft Store. An automatic check runs once a day and can be turned off.
- **About Spellcraft** with your version, links to release notes, privacy and support, and **Copy Version Info** for bug reports.
- Paste missing evidence (such as error output or failing tests) when rewriting Coding requests in Clarify or Spec mode. Evidence is attached word for word below the rewrite on Copy and Replace, and recognized credentials in pasted evidence stay masked everywhere.
- Listed assumptions under the rewrite (**Assumed: …**) that you can remove to leave the point open and rewrite, or restore later.
- Saved project notes (up to 20 projects) in Settings with a popup switcher when at least one project exists, plus a review date and a reminder after 90 days. Global, project and destination notes can all be sent together.
- A **Provider privacy** setting in Settings that defaults to denying data collection through OpenRouter, with options for zero data retention or allowing any provider. Errors explain when no provider meets the setting instead of falling back to a looser policy.
- Evaluation sets for right-sized rewriting (`evals/right-size.jsonl`, 60 cases) and evidence requests (`evals/evidence.jsonl`, 20 cases), plus cases for Coding + Shorten, Coding + Polish, Image + Spec and Image + Shorten in `evals/cases.jsonl`. The eval harness now checks `evidence` and `change` expectations and reports needless rewrites, missed rewrites and output length.

### Changed

- Right-sized rewriting: in Clarify for AI destinations and in Polish everywhere, Spellcraft can return a clear draft unchanged (**Looks good. No changes needed.** with **Copy** and **Rewrite anyway**) or mark small edits with a **Light edit** label. In Replace Instantly, an unchanged draft leaves your clipboard and selection untouched.
- Mode and destination rules no longer contradict each other on Coding + Polish/Shorten and Image + Spec/Shorten. Image + Spec now asks for one visual description instead of labeled brief sections.
- Mac releases are signed with a Developer ID certificate and notarized by Apple, so they open without **Open Anyway**. Updating from 0.3.0 or earlier needs Accessibility access once more because the certificate changed, and macOS may ask to let Spellcraft use your saved OpenRouter key.

### Installation and known limits

- macOS 12 or later on Apple silicon, or Windows 10 or 11 x64. Spellcraft 0.3.0 and earlier can't check for updates, so install this version yourself.
- The Windows installer is signed with a development certificate, so Windows may warn that the publisher is unknown.
- **Check for Updates** and the links in **About Spellcraft** work only for people who can open this repository. While it's private, a check reports that it couldn't check for updates.

## [0.3.0] - 2026-12-23

### Added

- **Replace Instantly:** select text and press **Cmd+Shift+U** on macOS or **Ctrl+Shift+U** on Windows to swap it for its rewrite without opening the popup. Press again to cancel. If the text can’t be replaced safely, the popup opens with the rewrite instead. You can record a different shortcut in Settings.
- Review individual edits in **Show changes**, apply several answers together, and remove answers to revise a rewrite.
- The popup flags missing details, offers **Fix**, and masks recognized credentials before sending drafts. Copy and Replace restore matching placeholders.
- Spellcraft can remember a different destination for each recognized website.
- The evaluation tool supports repeated trials, follow-up answers and comparisons of downstream model responses.
- On Windows, Spellcraft now works in text boxes on web pages in any major browser. It reads a selection or the whole box, recognizes the site, and Replace writes the rewrite back. It borrows the clipboard for a moment to do this and then restores it.
- Contributor setup, a pull request checklist and a release guide with checks for version consistency, release notes and installer checksums.

### Changed

- On macOS, Spellcraft asks for Accessibility access once and works across your apps from then on. **Grant Access…** opens the Accessibility page directly, and Spellcraft starts working as soon as you turn it on. It asks again only if macOS drops the access, which can happen after an update.
- On macOS 27.3 and later, Spellcraft asks for every app instead of a list, explains which button to choose, and shows when it's limited to chosen apps. It never contacts apps you haven't allowed.

### Fixed

- On macOS, closing the popup returns the keyboard to the app you were in.
- On macOS, Replace finds a selection that spans paragraphs even when a web editor counts the line breaks differently.
- On macOS, Spellcraft reads text in Chrome, ChatGPT and other Chromium apps that refused its earlier request and left the popup empty.
- On Windows, Replace in a standard text box waits for a briefly busy app to confirm the change instead of reporting that it couldn’t.
- On Windows, Firefox shares the text of the first text box you use, and a draft with several paragraphs keeps its line breaks.
- On Windows, the first try in a newly opened browser waits for the page’s text instead of opening an empty popup.
- On Windows, Replace skips fixed-size fields and checks the field’s character limit before writing so that controls cannot silently cut off a long rewrite.
- On macOS, Replace can now use Antigravity’s Paste command when the Agent input ignores both direct edits. Spellcraft verifies the selection first and restores the previous clipboard unless you copied something new.
- Spellcraft retries failed requests to enable editor accessibility after you grant access.

### Installation and limits

- **macOS 12+ on Apple silicon** — Open the DMG and drag Spellcraft to Applications. This build is signed with an Apple Development certificate and isn't notarized, so macOS may block the first launch. Choose **Open Anyway** in Privacy & Security. Updating from 0.2.0 needs Accessibility access once more because the signature changed.
- **Windows 10/11 x64** — Run the per-user setup EXE. The development certificate isn't publicly trusted, so Windows may show a publisher warning.
- **Replace Instantly** passed on Windows in Chrome, Edge, Brave and Firefox, and on macOS in TextEdit, Notes, ChatGPT and Safari. It isn't confirmed in Chrome on macOS, and Opera and Vivaldi haven't been tested.
- In some rich editors on macOS, a replacement can change the spacing between other paragraphs. Undo reverts it.
- If Firefox was already open with the cursor in a text box when Spellcraft started, click another field and back before the first rewrite.
- Bring an OpenRouter API key with credit. Rewrites and retries use that credit.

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
