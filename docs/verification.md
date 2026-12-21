# Spellcraft verification

## Checks performed

- Rust tests cover the outbound prompt, fragmented UTF-8 streams, server errors, incomplete output, stale actions, and preference fields.
- Playwright checks onboarding, shortcut recording, model and button preferences, manual input, progress, completed output, stale events, Copy-only mode, error recovery, Retry, Replace dispatch, and dismissal using a simulated Tauri bridge. These tests make no paid requests.
- The packaged app launched on Apple silicon. The native key dialog exposed a secure field. Manual input opened empty and a sample request without a key offered Settings and Retry. Shortcut registration succeeded. An automated keypress did not establish whether global activation works.
- The installed app used GPT-4.1 Mini through OpenRouter with the sample “fix the login bug”. The first response asked for information. After revising the rewrite instructions and relaunching the app, the response asked the recipient to investigate, fix, and verify login. The key remained available through Keychain. Escape dismissed a completed rewrite.
- The package script checked the app signature and verified the disk image checksum.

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

- In a disposable editor, use the shortcut and a short sample. Check progress, final output, and Retry. Confirm that the original draft stays unchanged until Replace. Pasting a result into a terminal manually may execute a newline, so never paste during terminal tests.
- Select text including emoji and multiple lines. Change the selection or switch apps while waiting. Verify that only Copy remains and an unrelated clipboard update survives.
- Try an empty selection, a password field, multiple selections, and denied Accessibility access. No unrelated text should enter the prompt or leave the device.
- Check the optional button near display edges, in fullscreen, and on a second monitor. Turning the option off should hide it.
- Quit and reopen. Check persistence of the selected model, shortcut, floating button and key status. Verify launch at login separately when enabled.
