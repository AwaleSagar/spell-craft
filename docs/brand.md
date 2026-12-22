# Spellcraft on the desktop

<img src="../src/mark.svg" width="80" alt="Spellcraft quill with an underline">

The quill ends in a short editing stroke. Keep it recognizable at tray size. Use teal on the icon and let each operating system supply the accent for actions, selection and focus. Put the draft and its rewrite first. Reserve the full-size mark for setup.

## Native conventions

Spellcraft uses React inside Tauri. The Mac interface runs in WKWebView and the Windows interface runs in WebView2. Both keep native window management, tray menus and credential dialogs. Buttons, segmented controls and popup menus are styled web controls.

| Detail | macOS | Windows |
| --- | --- | --- |
| Type | System SF Pro, 13/16 body, 11/14 help, 22/28 semibold setup title | Segoe UI Variable with Segoe UI fallback, 14/20 body, 12/16 help, 28/36 semibold setup title |
| Settings | 20 px inset, 44 px minimum rows in grouped sections, hairlines | 24 px inset, 64 px minimum setting cards with 4 px gaps |
| Controls | WebKit switch when supported, native select, 24 px push buttons, segmented modes | Labeled On/Off switches, native select, 32 px buttons, underline on the selected mode |
| Color | Neutral window surfaces, WebKit system accent where supported, AppKit accent on the floating button | Neutral Fluent surfaces, light and dark accent shades from UISettings with blue fallbacks |
| Keyboard | ⌘⇧E, ⌘⇧U, ⌘1–4, ⌘Return | Ctrl+Shift+E, Ctrl+Shift+U, Ctrl+1–4, Ctrl+Enter |

Dimensions are Spellcraft layout choices for the existing 680 × 512 and 438 × 380 windows. Replace Instantly shows a 148 × 40 **Rewriting…** indicator that never takes focus. See [Apple typography](https://developer.apple.com/design/human-interface-guidelines/typography), [Microsoft typography](https://learn.microsoft.com/en-us/windows/apps/design/signature-experiences/typography) and [Windows app settings](https://learn.microsoft.com/en-us/windows/apps/design/app-settings/guidelines-for-app-settings).

## Why these details changed

The first Firecrawl review compared [Type Mac](https://typemac.com/), [WunderType](https://wundertype.com/) and [Raycast AI](https://www.raycast.com/ai/). The most useful idea was explaining what happens after selection and a shortcut. The serif headline, teal wash, sparkles and repeated wordmark borrowed too much from marketing pages. Their removal gives the action, shortcut and editable text more emphasis.

Use **New Prompt…** on Mac and **New prompt…** on Windows for the manual editor. **Enhance** sends a draft to OpenRouter. **Copy** changes the clipboard. **Replace** acts on a verified target or keeps editing in the popup. Explain the difference whenever replacement is unavailable.

## Visual check

Cover the icon and name. The OS should still be identifiable from the switches, typography and mode selector. The rewrite and its primary action should be easy to find. Arrow keys move focus between modes without starting a paid rewrite. Enter or Space activates a focused mode. Escape closes an open destination menu first.

| macOS WKWebView | Windows WebView2 |
| --- | --- |
| <img src="mac-popup.png" width="438" alt="Mac manual editor"> | <img src="windows-popup.png" width="438" alt="Windows manual editor"> |

[Mac setup](welcome.png) is rendered from the current interface with a simulated bridge. [Windows setup](windows-setup.png) shows a running 0.2.0 test build. The Windows capture illustrates an unavailable shortcut while another app holds it. The README rewrite example comes from a simulated bridge.

## Maintenance

Edit [the vector](../src/mark.svg), run `npm run icons`, and commit all five [desktop icons](../src-tauri/icons/) together. Keep the group named `glyph` for the monochrome Mac template. Windows uses the 32 px color tile for its tray and the ICO for its app, installer and uninstaller.

Keep common layout and Mac defaults in [style.css](../src/style.css) and WebView2 overrides in [windows.css](../src/windows.css). Run `npm test` and `npx playwright test --browser webkit` for the simulated platform and theme matrix. For native review, run each desktop build in a signed-in graphical session and check the system accent, keyboard navigation, settings scrolling, and short and long drafts.
