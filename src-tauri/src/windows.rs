//! Windows adapter for `desktop::Desktop`. Replace writes to two kinds of field:
//! Win32 edit controls, through their own messages, and text boxes in web pages,
//! through Paste (see `uia`). Everything else is input-only.
use crate::desktop::{Capture, Context, Desktop, Events, ReplaceOutcome};
use crate::locks::Lock;
use crate::ui::MAIN;
use std::{
    mem::size_of,
    ptr::{null, null_mut},
    sync::{Arc, Mutex, OnceLock},
    thread::sleep,
    time::Duration,
};
use tauri::{tray::TrayIconBuilder, AppHandle, Manager, WebviewWindow, Wry};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Security::Credentials::*,
        Storage::Packaging::Appx::GetCurrentPackageFullName,
        System::Threading::*,
        UI::{
            Accessibility::{SetWinEventHook, HWINEVENTHOOK},
            Controls::{EM_GETLIMITTEXT, EM_GETPASSWORDCHAR, EM_GETSEL, EM_REPLACESEL, EM_SETSEL},
            Input::KeyboardAndMouse::*,
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
};

#[path = "clipboard.rs"]
mod clipboard;
#[path = "uia.rs"]
mod uia;

pub const DEFAULT_SHORTCUT: &str = "Control+Shift+E";
pub const DEFAULT_REPLACE_SHORTCUT: &str = "Control+Shift+U";
pub const NEW_PROMPT_LABEL: &str = "New prompt…";
pub const CHECK_UPDATES_LABEL: &str = "Check for updates…";
pub const RESTART_LABEL: &str = "Restart to update…";
pub fn update_label(version: &str) -> String {
    format!("Update to {version}…")
}

// Dialogs need an owner window and the clipboard needs our popup's handle.
static APP: OnceLock<AppHandle> = OnceLock::new();

pub struct Win;

pub fn adapter() -> Arc<dyn Desktop> {
    Arc::new(Win)
}

impl Desktop for Win {
    fn setup(&self, app: &AppHandle, _floating: bool, _events: Events) {
        let _ = APP.set(app.clone());
        watch_firefox();
    }
    fn tray_icon(&self, tray: TrayIconBuilder<Wry>) -> tauri::Result<TrayIconBuilder<Wry>> {
        Ok(tray.icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/32x32.png"
        ))?))
    }
    fn active(&self) -> bool {
        active()
    }
    fn place(&self, popup: &WebviewWindow, width: f64, height: f64) {
        place(popup, width, height)
    }
    fn show_unfocused(&self, popup: &WebviewWindow) {
        if let Ok(h) = popup.hwnd() {
            unsafe { ShowWindow(h.0, SW_SHOWNOACTIVATE) };
        }
    }
    fn hide(&self, popup: &WebviewWindow) {
        crate::ui::check("hide the popup", popup.hide());
        // Tauri does nothing for a window it did not show itself.
        if let Ok(h) = popup.hwnd() {
            unsafe { ShowWindow(h.0, SW_HIDE) };
        }
    }
    fn accent_colors(&self) -> Option<[String; 2]> {
        accent_colors()
    }
    fn open_url(&self, url: &str) {
        open_url(url)
    }
    fn store_page(&self) -> Option<&'static str> {
        packaged().then_some("ms-windows-store://pdp/?productid=9NRT9B00J5TC")
    }
    fn has_key(&self) -> bool {
        read_key().is_some()
    }
    fn read_key(&self) -> Option<String> {
        read_key()
    }
    fn ask_key(&self) -> Option<String> {
        ask_key()
    }
    fn confirm_remove_key(&self) -> bool {
        confirm_remove_key()
    }
    fn store_key(&self, key: &str) -> bool {
        save_key(key)
    }
    fn delete_key(&self) -> bool {
        delete_key()
    }
    fn capture(&self, _button: bool) -> Option<Capture> {
        capture()
    }
    fn valid(&self) -> bool {
        valid()
    }
    fn clear(&self) {
        clear()
    }
    fn copy(&self, text: &str) -> bool {
        copy(text)
    }
    fn replace(&self, text: &str) -> ReplaceOutcome {
        replace(text)
    }
}

// Use the user's contrasting accent shades for light and dark surfaces.
fn accent_colors() -> Option<[String; 2]> {
    use windows::UI::ViewManagement::{UIColorType, UISettings};
    let settings = UISettings::new().ok()?;
    let hex = |shade| {
        let color = settings.GetColorValue(shade).ok()?;
        Some(format!("#{:02x}{:02x}{:02x}", color.R, color.G, color.B))
    };
    Some([
        hex(UIColorType::AccentDark1)?,
        hex(UIColorType::AccentLight2)?,
    ])
}

fn owner() -> HWND {
    APP.get()
        .and_then(|a| a.get_webview_window(MAIN))
        .and_then(|w| w.hwnd().ok())
        .map_or(null_mut(), |h| h.0)
}
/// Whether this copy runs from an MSIX package, which only the Store distributes.
fn packaged() -> bool {
    let mut len = 0;
    unsafe { GetCurrentPackageFullName(&mut len, null_mut()) != APPMODEL_ERROR_NO_PACKAGE }
}

fn open_url(url: &str) {
    let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            owner(),
            w!("open"),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
    }
}

const TARGET: *const u16 = w!("com.spellcraft.desktop/OpenRouter");
fn read_key() -> Option<String> {
    unsafe {
        let mut raw = null_mut();
        if CredReadW(TARGET, CRED_TYPE_GENERIC, 0, &mut raw) == 0 {
            return None;
        }
        let c = &*raw;
        let result = if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
            None
        } else {
            String::from_utf8(
                std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
                    .to_vec(),
            )
            .ok()
        };
        CredFree(raw.cast());
        result
    }
}

fn save_key(key: &str) -> bool {
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: TARGET.cast_mut(),
        UserName: w!("OpenRouter").cast_mut(),
        CredentialBlob: key.as_ptr().cast_mut(),
        CredentialBlobSize: key.len() as u32,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    unsafe { CredWriteW(&credential, 0) != 0 }
}

fn confirm_remove_key() -> bool {
    unsafe {
        MessageBoxW(
            owner(),
            w!("Remove the OpenRouter API key from this PC?"),
            w!("Spellcraft"),
            MB_OKCANCEL | MB_DEFBUTTON2,
        ) == IDOK
    }
}

fn delete_key() -> bool {
    unsafe { CredDeleteW(TARGET, CRED_TYPE_GENERIC, 0) != 0 || GetLastError() == ERROR_NOT_FOUND }
}

// Only the native password dialog and Rust see the key. Returns the typed
// text (validated by `credentials`), or None when cancelled or failed.
fn ask_key() -> Option<String> {
    let hwnd = owner();
    unsafe {
        let info = CREDUI_INFOW {
            cbSize: size_of::<CREDUI_INFOW>() as u32, hwndParent: hwnd,
            pszCaptionText: w!("Connect Spellcraft to OpenRouter"),
            pszMessageText: w!("Paste your OpenRouter API key in the password field. Spellcraft saves it in Windows Credential Manager."),
            ..Default::default()
        };
        let mut user = [0u16; 514];
        for (slot, c) in user.iter_mut().zip("OpenRouter".encode_utf16()) {
            *slot = c;
        }
        let mut password = [0u16; 256];
        let result = CredUIPromptForCredentialsW(
            &info,
            TARGET,
            null(),
            0,
            user.as_mut_ptr(),
            user.len() as u32,
            password.as_mut_ptr(),
            password.len() as u32,
            null_mut(),
            CREDUI_FLAGS_GENERIC_CREDENTIALS
                | CREDUI_FLAGS_ALWAYS_SHOW_UI
                | CREDUI_FLAGS_DO_NOT_PERSIST
                | CREDUI_FLAGS_KEEP_USERNAME,
        );
        if result != ERROR_SUCCESS {
            if result != ERROR_CANCELLED {
                log::warn!("The credential dialog failed ({result})");
            }
            return None;
        }
        let typed = String::from_utf16_lossy(
            &password[..password
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(password.len())],
        );
        password.fill(0);
        Some(typed)
    }
}

#[cfg(test)]
static TEST_POPUP: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(null_mut());
fn popup() -> Option<HWND> {
    #[cfg(test)]
    return Some(TEST_POPUP.load(std::sync::atomic::Ordering::Relaxed)).filter(|p| !p.is_null());
    #[cfg(not(test))]
    {
        let popup = APP.get()?.get_webview_window(crate::ui::POPUP)?;
        popup.hwnd().ok().map(|h| h.0)
    }
}

fn copy(text: &str) -> bool {
    popup().is_some_and(|owner| clipboard::copy(owner, text))
}

fn place(w: &WebviewWindow, width: f64, height: f64) {
    let Ok(p) = w.cursor_position() else {
        return;
    };
    let Ok(Some(m)) = w.monitor_from_point(p.x, p.y) else {
        return;
    };
    let (Ok(hwnd), Ok(outer), Ok(inner)) = (w.hwnd(), w.outer_size(), w.inner_size()) else {
        return;
    };
    let area = m.work_area();
    let scaled = |logical: f64, outer: u32, inner: u32| {
        (logical * m.scale_factor()).round() as i32 + outer.saturating_sub(inner) as i32
    };
    let width = scaled(width, outer.width, inner.width);
    let height = scaled(height, outer.height, inner.height);
    let bound = |v: f64, start: i32, extent: u32, popup: i32| {
        (v as i32 + 12).clamp(start, start + (extent as i32 - popup).max(0))
    };
    let x = bound(p.x, area.position.x, area.size.width, width);
    let y = bound(p.y, area.position.y, area.size.height, height);
    // Twice: moving to a display with another scale makes Windows resize it.
    for _ in 0..2 {
        unsafe {
            SetWindowPos(
                hwnd.0,
                null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }
}

fn pid(hwnd: HWND) -> u32 {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut id);
    }
    id
}
fn active() -> bool {
    pid(unsafe { GetForegroundWindow() }) == std::process::id()
}

fn context(id: u32) -> Option<Context> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
    }
    let path = String::from_utf16_lossy(&path[..len as usize]);
    let exe = path.rsplit('\\').next()?;
    Some(Context {
        bundle: exe.to_ascii_lowercase(),
        app: exe.trim_end_matches(".exe").into(),
        host: String::new(),
    })
}

#[derive(PartialEq, Clone)]
struct Edit {
    root: usize,
    field: usize,
    process: u32,
    text: Vec<u16>,
    start: usize,
    end: usize,
    writable: bool,
}
static TARGET_EDIT: Mutex<Option<Edit>> = Mutex::new(None);

fn message(hwnd: HWND, msg: u32, w: usize, l: isize) -> Option<usize> {
    let mut result = 0;
    unsafe {
        (SendMessageTimeoutW(
            hwnd,
            msg,
            w,
            l,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            300,
            &mut result,
        ) != 0)
            .then_some(result)
    }
}

fn focus(root: HWND) -> Option<HWND> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let tid = GetWindowThreadProcessId(root, null_mut());
        if tid == 0
            || GetGUIThreadInfo(tid, &mut info) == 0
            || info.hwndFocus.is_null()
            || GetAncestor(info.hwndFocus, GA_ROOT) != root
        {
            return None;
        }
    }
    Some(info.hwndFocus)
}

fn gecko(class: &str) -> bool {
    class == "mozillawindowclass"
}

/// Firefox shares its text from the first request on, and until its focus next
/// changes it does not say which text box has it. So ask as soon as Firefox comes
/// to the front, not when the shortcut is pressed. Call on a thread with a
/// message loop.
fn watch_firefox() {
    static ASKED: Mutex<u32> = Mutex::new(0);
    fn look(window: HWND) {
        let process = pid(window);
        if gecko(&class_name(window)) && std::mem::replace(&mut *ASKED.guard(), process) != process
        {
            uia::wake(window as isize);
        }
    }
    unsafe extern "system" fn changed(
        _: HWINEVENTHOOK,
        _: u32,
        window: HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        look(window)
    }
    unsafe {
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_null() {
            log::warn!("Cannot see when Firefox comes to the front");
        }
        look(GetForegroundWindow());
    }
}

fn class_name(field: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(field, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase()
}
fn is_edit(field: HWND) -> bool {
    let name = class_name(field);
    matches!(
        name.as_str(),
        "edit" | "richedit50w" | "richedit20w" | "richeditd2dpt"
    ) || name.starts_with("windowsforms10.edit.")
}

// A fixed-size EDIT can silently truncate EM_REPLACESEL to its visible area,
// even below EM_GETLIMITTEXT. Undo can then truncate the original as well.
fn accepts_replacement(style: i32) -> bool {
    if style & ES_MULTILINE != 0 {
        style & ES_AUTOVSCROLL != 0
    } else {
        style & ES_AUTOHSCROLL != 0
    }
}

fn snapshot(root: HWND, field: HWND) -> Option<Edit> {
    let style = unsafe { GetWindowLongW(field, GWL_STYLE) };
    if !is_edit(field) || style & ES_PASSWORD != 0 || message(field, EM_GETPASSWORDCHAR, 0, 0)? != 0
    {
        return None;
    }
    let process = pid(root);
    if process == 0 || pid(field) != process {
        return None;
    }
    let len = message(field, WM_GETTEXTLENGTH, 0, 0)?;
    if len == 0 || len > 65534 {
        return None;
    }
    let mut text = vec![0u16; len + 1];
    if message(field, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize)? != len {
        return None;
    }
    text.truncate(len);
    // Rich Edit can report selection offsets using single CR separators
    // while WM_GETTEXT expands them to CRLF. Never splice ambiguous offsets.
    if class_name(field).starts_with("richedit") && text.contains(&10) {
        return None;
    }
    let range = message(field, EM_GETSEL, 0, 0)?;
    let (start, end) = (range & 0xffff, range >> 16);
    if start > end || end > len {
        return None;
    }
    Some(Edit {
        root: root as usize,
        field: field as usize,
        process,
        text,
        start,
        end,
        writable: style & (ES_READONLY | WS_DISABLED as i32) == 0,
    })
}

// The window whose web text box `uia` is holding for Replace.
static TARGET_PAGE: Mutex<Option<usize>> = Mutex::new(None);

fn clear() {
    *TARGET_EDIT.guard() = None;
    if TARGET_PAGE.guard().take().is_some() {
        uia::clear();
    }
}
fn capture() -> Option<Capture> {
    clear();
    let root = unsafe { GetForegroundWindow() };
    let process = pid(root);
    if process == 0 || process == std::process::id() {
        return None;
    }
    let mut ctx = context(process)?;
    let field = focus(root)?;
    let mut page = false;
    let selected;
    let (text, edit) = if let Some(e) = snapshot(root, field) {
        selected = e.start != e.end;
        let part = if !selected {
            if !e.writable || e.text.len() > 20000 {
                return None;
            }
            &e.text[..]
        } else {
            &e.text[e.start..e.end]
        };
        let text = String::from_utf16(part).ok()?;
        let style = unsafe { GetWindowLongW(field, GWL_STYLE) };
        (
            text,
            (e.writable && accepts_replacement(style)).then_some(e),
        )
    } else {
        if is_edit(field)
            && (unsafe { GetWindowLongW(field, GWL_STYLE) } & ES_PASSWORD != 0
                || message(field, EM_GETPASSWORDCHAR, 0, 0)? != 0)
        {
            return None;
        }
        let class = class_name(root);
        let found = uia::capture(process, uia::web_window(&class), gecko(&class))?;
        ctx.host = found.host;
        page = found.writable;
        selected = found.selected;
        (found.text, None)
    };
    if unsafe { GetForegroundWindow() } != root || focus(root)? != field || text.contains('\0') {
        return None;
    }
    let writable = edit.is_some() || page;
    *TARGET_EDIT.guard() = edit;
    *TARGET_PAGE.guard() = page.then_some(root as usize);
    Some(Capture {
        text,
        context: ctx,
        selected,
        writable,
    })
}

fn unchanged(e: &Edit) -> bool {
    let root = e.root as HWND;
    let foreground = unsafe { GetForegroundWindow() };
    let field = e.field as HWND;
    // Windows can clear hwndFocus on deactivation. While our popup is in
    // front, check the original child directly. Require focus again if the
    // user activates the editor, and reject any unrelated foreground app.
    let target = if foreground == root {
        focus(root) == Some(field)
    } else {
        active()
            && unsafe { GetAncestor(field, GA_ROOT) == root }
            && focus(root).is_none_or(|focused| focused == field)
    };
    target && snapshot(root, field).as_ref() == Some(e)
}
fn valid() -> bool {
    if let Some(root) = *TARGET_PAGE.guard() {
        return (active() || unsafe { GetForegroundWindow() } == root as HWND) && uia::unchanged();
    }
    TARGET_EDIT.guard().as_ref().is_none_or(unchanged)
}

fn replace(text: &str) -> ReplaceOutcome {
    use ReplaceOutcome::*;
    let page = *TARGET_PAGE.guard();
    if let Some(root) = page {
        let outcome = popup().map_or(NotReplaced, |owner| {
            paste(root as HWND, owner, text).unwrap_or_else(|why| {
                log::info!("Not replaced: {why}");
                NotReplaced
            })
        });
        if outcome != Replaced {
            if let Some(popup) = popup() {
                unsafe { SetForegroundWindow(popup) };
            }
        }
        return outcome;
    }
    let Some(e) = TARGET_EDIT.guard().take() else {
        return NotReplaced;
    };
    if !unchanged(&e) {
        return NotReplaced;
    }
    let outcome = write_edit(&e, text);
    if outcome == Replaced {
        unsafe {
            SetForegroundWindow(e.root as HWND);
        }
    }
    outcome
}

fn wait_until(tries: u32, done: impl Fn() -> bool) -> bool {
    (0..tries).any(|i| {
        if i > 0 {
            sleep(Duration::from_millis(20));
        }
        done()
    })
}

/// Writes to a web text box with Paste. It is the one edit that every browser and
/// rich editor treats as the user's own, so formatting nearby survives and one Undo
/// reverts it. The clipboard holds the rewrite only until the page has read it.
fn paste(root: HWND, owner: HWND, text: &str) -> Result<ReplaceOutcome, &'static str> {
    let in_front = || unsafe { GetForegroundWindow() } == root;
    let held = |key: u16| unsafe { GetAsyncKeyState(key.into()) } < 0;
    let modifier = || {
        [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(held)
    };
    if text.contains('\0') || !valid() {
        return Err("the text box changed");
    }
    unsafe { SetForegroundWindow(root) };
    // Our own window must be out of the way before asking what has focus: this
    // thread is busy here and could not answer for it.
    if !wait_until(50, in_front) {
        return Err("could not return to the browser");
    }
    if !uia::select_again() {
        return Err("could not select the original text again");
    }
    // A key the user still holds would turn Ctrl+V into another command.
    if !wait_until(50, || !modifier()) {
        return Err("a modifier key is held down");
    }
    let clipboard = clipboard::Borrowed::new(owner, text)?;
    if !uia::ready() || !in_front() || modifier() || !clipboard.ours() {
        return Err("the text box or clipboard changed");
    }
    let key = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let keys = [
        key(VK_CONTROL, 0),
        key(VK_V, 0),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    let sent = unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) };
    if sent == 0 {
        return Err("Windows blocked the Paste");
    }
    // `clipboard` gives the previous contents back when it is dropped.
    Ok(if uia::confirm(text) {
        ReplaceOutcome::Replaced
    } else {
        ReplaceOutcome::Unconfirmed
    })
}

fn write_edit(e: &Edit, text: &str) -> ReplaceOutcome {
    use ReplaceOutcome::*;
    let field = e.field as HWND;
    let style = unsafe { GetWindowLongW(field, GWL_STYLE) };
    if !e.writable
        || !accepts_replacement(style)
        || text.contains('\0')
        || (style & ES_MULTILINE == 0 && text.contains(['\r', '\n']))
    {
        return NotReplaced;
    }
    let (start, end) = if e.start == e.end {
        (0, e.text.len())
    } else {
        (e.start, e.end)
    };
    let mut replacement: Vec<_> = text
        .replace("\r\n", "\n")
        .replace('\n', "\r\n")
        .encode_utf16()
        .collect();
    let mut expected = e.text.clone();
    expected.splice(start..end, replacement.iter().copied());
    if expected.len() > 65534
        || message(field, EM_GETLIMITTEXT, 0, 0).is_none_or(|limit| expected.len() > limit)
        || snapshot(e.root as HWND, field).as_ref() != Some(e)
    {
        return NotReplaced;
    }
    if e.start == e.end {
        if message(field, EM_SETSEL, 0, end as isize).is_none() {
            return NotReplaced;
        }
        let selected = Edit {
            start,
            end,
            ..e.clone()
        };
        if !unchanged(&selected) {
            return NotReplaced;
        }
    }
    replacement.push(0);
    if message(field, EM_REPLACESEL, 1, replacement.as_ptr() as isize).is_none() {
        return Unconfirmed;
    }
    // An app can be busy for a moment with the edit it just received.
    let now = (0..6).find_map(|i| {
        if i > 0 {
            sleep(Duration::from_millis(50));
        }
        snapshot(e.root as HWND, field)
    });
    if now.is_some_and(|s| s.text == expected) {
        Replaced
    } else {
        Unconfirmed
    }
}

#[cfg(test)]
#[path = "browser_test.rs"]
mod browser_test;

#[cfg(test)]
mod tests {
    use super::*;

    // Hidden native controls exercise actual Windows message handling without
    // requiring a global shortcut, a clipboard change, or an OpenRouter key.
    fn edit(style: i32, check: impl FnOnce(HWND)) {
        unsafe {
            let field = CreateWindowExW(
                0,
                w!("EDIT"),
                w!("one ✨ two"),
                style as u32,
                0,
                0,
                200,
                40,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!field.is_null());
            check(field);
            DestroyWindow(field);
        }
    }

    #[test]
    fn edit_snapshot_tracks_range_and_text() {
        edit(0, |field| {
            message(field, EM_SETSEL, 4, 5).unwrap();
            let original = snapshot(field, field).unwrap();
            assert!(original.writable);
            assert_eq!(
                String::from_utf16(&original.text[original.start..original.end]).unwrap(),
                "✨"
            );
            message(field, EM_SETSEL, 0, 3).unwrap();
            assert!(snapshot(field, field).as_ref() != Some(&original));
            message(field, EM_REPLACESEL, 1, w!("first") as isize).unwrap();
            let changed = snapshot(field, field).unwrap();
            assert_eq!(String::from_utf16(&changed.text).unwrap(), "first ✨ two");
        });
    }

    #[test]
    fn replacement_preserves_markers_and_one_undo_restores_the_original() {
        for style in [ES_AUTOHSCROLL, ES_MULTILINE | ES_AUTOVSCROLL] {
            edit(style, |field| {
                message(field, EM_SETSEL, 4, 5).unwrap();
                let saved = snapshot(field, field).unwrap();
                assert_eq!(
                    write_edit(&saved, "Investigate login and verify the fix."),
                    ReplaceOutcome::Replaced
                );
                let after = snapshot(field, field).unwrap();
                assert_eq!(
                    String::from_utf16(&after.text).unwrap(),
                    "one Investigate login and verify the fix. two"
                );
                assert_ne!(message(field, WM_UNDO, 0, 0).unwrap(), 0);
                assert_eq!(snapshot(field, field).unwrap().text, saved.text);
                message(field, EM_SETSEL, 0, 3).unwrap();
                assert_eq!(write_edit(&saved, "stale"), ReplaceOutcome::NotReplaced);
                assert_eq!(snapshot(field, field).unwrap().text, saved.text);
            });
        }
    }

    #[test]
    fn refuses_truncating_edits_before_writing() {
        use windows_sys::Win32::UI::Controls::EM_SETLIMITTEXT;
        for style in [0, ES_MULTILINE, ES_AUTOHSCROLL] {
            edit(style, |field| {
                message(field, EM_SETSEL, 4, 5).unwrap();
                if style == ES_AUTOHSCROLL {
                    message(field, EM_SETLIMITTEXT, 12, 0).unwrap();
                }
                let saved = snapshot(field, field).unwrap();
                assert_eq!(
                    write_edit(&saved, "This rewrite will not fit in the control"),
                    ReplaceOutcome::NotReplaced
                );
                assert!(snapshot(field, field).as_ref() == Some(&saved));
            });
        }
    }

    #[test]
    fn excludes_passwords_and_prevents_read_only_writes() {
        edit(ES_PASSWORD, |field| {
            assert!(snapshot(field, field).is_none())
        });
        edit(ES_READONLY, |field| {
            assert!(!snapshot(field, field).unwrap().writable)
        });
    }
}
