# Spellcraft on Windows x64

Run the signed `Spellcraft_<version>_x64-setup.exe` from [Releases](https://github.com/AwaleSagar/spell-craft/releases) as the Windows user who will run the app. Setup installs under `%LOCALAPPDATA%\Spellcraft`, creates a Start menu shortcut and includes the WebView2 loader. It may need internet access to install the WebView2 runtime. Launch Spellcraft from Start in the signed-in desktop session.

## Using the app

- Enter an OpenRouter API key in the native password dialog. Windows Credential Manager stores the key for this Windows account. Preferences live in `%APPDATA%\com.spellcraft.desktop\preferences.json`.
- Select a draft and press **Ctrl+Shift+E**. Use the teal quill in the system tray for **Settings…**, **New prompt…**, or **Quit Spellcraft**. Change the shortcut, model, launch at login and rewrite options in Settings.
- Use **Ctrl+1** through **Ctrl+4** for modes, **Ctrl+Enter** to submit manual input, and **Escape** to cancel. Retry asks for a different version. Fix asks the model to address warnings. Both can send the previous attempt and use more credits. Only Copy writes to the clipboard.
- Standard Win32 edit controls with automatic scrolling support direct Replace when Spellcraft can confirm the same window, field, text and selection. An empty selection in a supported writable field sends the whole field up to 20,000 UTF-16 units. Password controls are excluded. A changed selection disables direct replacement. For fixed-size fields or rewrites that exceed the field’s character limit, use Copy and check that the result fits.
- Other apps can supply an explicit selection through Windows UI Automation. When a target cannot be verified, Replace moves the rewrite into the popup for editing. Use Copy to paste it yourself. If no text can be read, type or paste in the popup. Destination guesses on Windows use the executable name. Browser site detection and the optional floating selection button are macOS features.

## Rebuild from macOS

Use Node.js 24, npm, Homebrew, Rust via rustup and an authenticated OpenSSH connection to the Windows signing PC. The frontend and x64 binaries build on the Mac. SignTool runs on the PC. GitHub Actions and a local VM are unnecessary.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
brew install mingw-w64 makensis
rustup target add x86_64-pc-windows-gnu
npm ci
npm run package:windows
```

The signing PC needs the Windows SDK x64 SignTool and a code-signing certificate with a private key accessible to the SSH user in `CurrentUser\My`. Verify the SSH host key in advance. The signing helper expects Windows OpenSSH with its default cmd shell. Set these in the project’s ignored `.env.local` or in the environment.

```dotenv
WINDOWS_IP=<signing PC IPv4 address>
WINDOWS_USER=<Windows account>
WINDOWS_SDK_VERSION=<installed SDK version, e.g. 10.0.26100.0>
WINDOWS_SIGN_THUMBPRINT=<40 hexadecimal characters>
```

The package command checks prerequisites, signs the bundled app, NSIS plugins, uninstaller and setup through Tauri’s custom signing command, and verifies each signature with [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool). It keeps Microsoft’s signature on WebView2Loader.dll. Only the files being signed cross SSH. The key stays on Windows. Use the installer in `src-tauri/target/x86_64-pc-windows-gnu/release/bundle/nsis/`. The raw Cargo executable is a build intermediate that Tauri restores after bundling.

### Local trust

This development certificate is self-signed, non-exportable and limited to code signing. Its public certificate is trusted only in the test account’s Trusted Root Certification Authorities and Trusted Publishers stores. There is no public timestamp. Renew the certificate and rebuild before expiration. For distribution to other machines, use a publicly trusted code-signing identity and timestamping. [SmartScreen reputation](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation) is separate from signature validation.

To remove the local trust later, open `certmgr.msc` as that Windows user. Match the **Spellcraft Local Development** thumbprint against the local configuration before removing that certificate from both trust stores. Keep the private key in Personal if it is still needed for signing. Removing trust affects existing builds.

## Verify a build

Use Windows PowerShell to compare the download hash with `SHA256SUMS` from the same release. Check the installer signature before running it and the installed files afterwards. Substitute the downloaded filename.

```powershell
$installer = "$HOME\Downloads\Spellcraft_0.2.0_x64-setup.exe"
Get-FileHash -Algorithm SHA256 $installer
Get-AuthenticodeSignature $installer |
  Select-Object Status, SignerCertificate
Get-ChildItem "$env:LOCALAPPDATA\Spellcraft" -File |
  Get-AuthenticodeSignature | Select-Object Path, Status, SignerCertificate
```

Expect Valid for each file on the signing test account. Other computers may report an untrusted certificate. Launch from Start, verify that the saved key and shortcut survived a restart, and try a disposable selection between distinct words in a standard Windows text box. Check the streamed result, Retry, Copy, Show changes and Replace. Confirm the surrounding words survive, then Undo. Repeat after changing the selection and confirm the original field stays unchanged. For manual input, check Ctrl+Enter and Escape. Live requests use the configured OpenRouter account.

## Earlier local build verification on 21 December 2026

This record covers an earlier local 0.2.0 x64 NSIS build. Its SHA-256 matched after transfer to Windows. Use the release’s own `SHA256SUMS` for the download.

```text
c2c134805ee5be9e2b890531195099bd9ba7a449594ba53af6365be445c82414
```

- The signed installer exited with code 0. Windows reported Valid for the downloaded setup, installed executable, uninstaller and Microsoft WebView2 loader. The development signing certificate expires on 21 December 2027.
- Direct launch in the signed-in Windows desktop succeeded. The process stayed responsive, started WebView2, showed Settings and the model picker, and received the global shortcut. A separate scheduled PowerShell launcher had been blocked with 0x800700E1. The app and Start menu shortcut require no launcher script. No security settings were disabled.
- Before signing, a Windows test with the user's key captured the selected sample, streamed a live rewrite from OpenRouter and copied it to the clipboard. A follow-up Windows build with a local response verified Retry, replacement between markers, changed-selection protection, manual submission and Escape. The signed build's automated check timed out before Retry and Replace. Those two actions remain unconfirmed end to end on the signed package.
- 30 Rust tests passed on Windows, including native edit-control selection, read-only and password checks. 28 Rust tests passed on macOS and 12 Playwright tests passed with the simulated bridge. Clippy passed on both targets. Launch at login and direct replacement in third-party editors were not tested.
