# Spellcraft verification

## Checks performed

- Rust tests cover the outbound prompt, fragmented UTF-8 streams, server errors, incomplete output, stale actions, and preference fields.
- Playwright checks onboarding, shortcut recording, model and button preferences, manual input, progress, completed output, stale events, Replace without a safe target (Copy stays the default button and Replace moves the rewrite into the popup's text box), error recovery, Retry, Replace dispatch, dismissal, and the Remaining credits row (showing credits is a saved setting changed by the eye button; off by default, when the balance is neither fetched nor in the page; while on, refetched each time Settings reopens; a failed lookup on reopening keeps the setting on and shows the error; a failed reveal turns it back off) using a simulated Tauri bridge. These tests make no paid requests.
- Rust tests cover the request builder in `core/src/prompt.rs`: destination and mode rules, a stable instruction prefix, Spellbook notes and clarifying answers, hiding a partial gaps marker while streaming, lenient parsing of gap lines, and choosing a destination from the app or site. They also cover preferences saved by older versions, saved app destinations, the limits on clarifying answers, and that the gaps section never reaches the streamed or final text. Playwright covers the mode and destination controls, gap chips and **Other…**, **Show changes**, the vague-prompt tip, Spellbook saving and its 600-character limit, and forgetting app destinations. The OpenRouter stream rules in `core/src/sse.rs` have their own tests, shared with the [eval harness](../evals/README.md), which has 25 offline tests and a no-cost dry run. The popup lifecycle (capture, streaming, cancel, Retry, Replace and its fallbacks, mode and destination changes, clarifying answers), preference loading and rollback, and the key flows are tested in Rust against an in-memory desktop and rewriter. It has not been run against the live API, and host detection has not been tried in real browsers.
- The packaged app launched on Apple silicon. The native key dialog exposed a secure field. Manual input opened empty and a sample request without a key offered Settings and Retry. Shortcut registration succeeded. An automated keypress did not establish whether global activation works.
- The installed app used GPT-4.1 Mini through OpenRouter with the sample “fix the login bug”. The first response asked for information. After revising the rewrite instructions and relaunching the app, the response asked the recipient to investigate, fix, and verify login. The key remained available through Keychain. Escape dismissed a completed rewrite.
- The package script checked the app signature and verified the disk image checksum.
- Replace checks the captured text box itself while the popup is in front, because Chromium and Electron apps (Claude, Chrome, Slack, VS Code) report no focused element from the background. Before this, every selection in those apps was marked lost about a second after the popup opened. Before writing, Spellcraft brings the target app back to the front and selects the captured text again. Afterwards it reads the text box back and logs `replaced and confirmed`. When the write fails or cannot be confirmed, the popup stays open with a message and Copy. In the packaged app, Replace into a TextEdit selection between marker words kept both markers, logged `replaced and confirmed`, and one Undo restored the original.
- Rich editors in web views accept the standard Accessibility edit of the selected text but never apply it. Replace first tries that precise edit, which native text views apply (formatting elsewhere and the app's Undo stay intact). If the text box shows no change, Replace writes the box's whole text with the selection swapped for the rewrite. It does this only while the box still holds exactly the captured text at the captured place, then reads it back as before. In the ChatGPT app (26.1215), the precise edit left the box unchanged. The whole-text edit then replaced only the selected words between marker words, logged `replaced and confirmed with whole-text edit`, left the caret after the rewrite, survived moving focus away and back, and ⌘Z undid it. TextEdit still uses the precise edit. Replace has not been retried in Claude or in Chromium apps since this change.

## Compatibility matrix

For each app, use a disposable draft and select only “fix the login bug” between distinct marker words. Check both activation methods. Record whether input is captured, the floating button appears, and Replace preserves the markers. A working shortcut does not imply support for the button or replacement.

| App | Target fields | Cross-app verification |
| --- | --- | --- |
| ChatGPT | Prompt composer | Untested |
| Claude | Prompt composer | Untested |
| Gemini | Web prompt composer | Untested |
| Codex | Prompt composer | Untested |
| Cursor | Editor, chat, integrated terminal | Untested |
| VS Code | Editor, chat, integrated terminal | Untested |
| Terminal | Selected scrollback with an unsent command | Untested |
| Chrome | Textarea and rich editor | Untested |
| Safari | Textarea and rich editor | Untested |
| Notes | Plain and formatted text | Untested |
| Slack | Unsent message | Untested |

## Checks requiring a configured Mac

- In Antigravity's Agent input, enter `LEFT fix login bug RIGHT` without submitting it. Copy a disposable marker to the clipboard. Select only `fix login bug`, invoke Spellcraft, wait for the rewrite and press Replace once. Verify both markers survive, the rewrite appears exactly once, one Undo restores the original and pasting in a scratch document still gives the clipboard marker. Repeat after moving the selection while waiting. The original field must remain untouched. Use the [capture log](../README.md#troubleshooting) to distinguish a confirmed Paste from a direct edit.
- To exercise the fallback without Antigravity or API calls, run the macOS CI step for [tests/macos/replace.m](../tests/macos/replace.m). It simulates the editor's Accessibility responses and uses a private pasteboard.
- In a disposable editor, use the shortcut and a short sample. Check progress, final output, and Retry. Confirm that the original draft stays unchanged until Replace. Pasting a result into a terminal manually may execute a newline, so never paste during terminal tests.
- Select text including emoji and multiple lines. Change the selection or switch apps while waiting. Verify that only Copy remains and an unrelated clipboard update survives.
- Try an empty selection, a password field, multiple selections, and denied Accessibility access. No unrelated text should enter the prompt or leave the device.
- Check the optional button near display edges, in fullscreen, and on a second monitor. Turning the option off should hide it.
- Quit and reopen. Check persistence of the selected model, shortcut, floating button and key status. Verify launch at login separately when enabled.
