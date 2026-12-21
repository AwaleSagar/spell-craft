mod router;
use serde::{Deserialize, Serialize};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    fs,
    sync::{Mutex, OnceLock},
};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, WebviewWindow,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

extern "C" {
    fn sc_setup(trigger: extern "C" fn(), lost: extern "C" fn());
    fn sc_trusted(prompt: bool) -> bool;
    fn sc_active() -> bool;
    fn sc_observe(enabled: bool);
    fn sc_position(w: *mut c_void);
    fn sc_clear();
    fn sc_capture(button: bool) -> *mut c_char;
    fn sc_valid(editing: bool) -> bool;
    fn sc_replace(text: *const c_char) -> bool;
    fn sc_copy(text: *const c_char) -> bool;
    fn sc_key() -> *mut c_char;
    fn sc_manage_key(remove: bool) -> i32;
    fn sc_link(key: bool);
    fn free(ptr: *mut c_void);
}

// Native strings are strdup allocations, consumed exactly once.
unsafe fn take(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    free(ptr.cast());
    Some(s)
}
fn read_key() -> Option<String> {
    unsafe { take(sc_key()) }
}
static APP: OnceLock<AppHandle> = OnceLock::new();

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Prefs {
    model: String,
    shortcut: String,
    floating: bool,
    connected: bool,
    onboarded: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            model: "deepseek/deepseek-v4.1-flash-1214".into(),
            shortcut: "Command+Shift+E".into(),
            floating: false,
            connected: false,
            onboarded: false,
        }
    }
}
#[derive(Serialize)]
struct Settings {
    #[serde(flatten)]
    prefs: Prefs,
    access: bool,
    login: bool,
    registered: bool,
}
#[derive(Serialize, Clone, Default)]
struct View {
    id: u32,
    revision: u32,
    phase: &'static str,
    text: String,
    error: String,
    replace: bool,
    lost: bool,
    manual: bool,
}
#[derive(Default)]
struct Session {
    view: View,
    input: String,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}
impl Session {
    fn reset(&mut self) {
        if let Some(t) = self.task.take() {
            t.abort();
        }
        let id = self.view.id.wrapping_add(1);
        self.view = View {
            id,
            ..Default::default()
        };
        self.input.clear();
    }
    fn publish(&mut self, app: &AppHandle) {
        self.view.revision += 1;
        let _ = app.emit_to("popup", "rewrite", &self.view);
    }
    fn accept(&self, id: u32) -> bool {
        self.view.id == id && self.view.phase == "streaming"
    }
    fn can_edit(&self, id: u32) -> bool {
        self.view.id == id && self.view.phase == "ready" && self.view.replace && !self.view.lost
    }
}
struct Runtime {
    prefs: Mutex<Prefs>,
    session: Mutex<Session>,
}

fn main_window(app: &AppHandle) -> WebviewWindow {
    app.get_webview_window("main").unwrap()
}
fn panel(app: &AppHandle) -> WebviewWindow {
    app.get_webview_window("popup").unwrap()
}
fn settings_window(app: &AppHandle) {
    let w = main_window(app);
    let _ = panel(app).set_always_on_top(false);
    let _ = w.show();
    let _ = w.unminimize();
    let _ = w.set_focus();
    let _ = w.emit("refresh", ());
}
fn path(app: &AppHandle) -> std::path::PathBuf {
    app.path()
        .app_config_dir()
        .unwrap()
        .join("preferences.json")
}
fn persist(app: &AppHandle, prefs: &Prefs) -> Result<(), String> {
    let target = path(app);
    let tmp = target.with_extension("tmp");
    fs::create_dir_all(target.parent().unwrap())
        .and_then(|_| fs::write(&tmp, serde_json::to_vec(prefs)?))
        .and_then(|_| fs::rename(tmp, target))
        .map_err(|_| "Could not save preferences.".into())
}
fn current(app: &AppHandle) -> Settings {
    let prefs = app.state::<Runtime>().prefs.lock().unwrap().clone();
    let registered = app.global_shortcut().is_registered(prefs.shortcut.as_str());
    Settings {
        prefs,
        access: unsafe { sc_trusted(false) },
        login: app.autolaunch().is_enabled().unwrap_or(false),
        registered,
    }
}
#[tauri::command]
fn settings(app: AppHandle) -> Settings {
    current(&app)
}
#[tauri::command]
fn configure(
    window: WebviewWindow,
    app: AppHandle,
    action: String,
    value: String,
) -> Result<Settings, String> {
    if window.label() != "main" {
        return Err("Open Settings to make changes.".into());
    }
    let state = app.state::<Runtime>();
    let mut p = state.prefs.lock().unwrap().clone();
    match action.as_str() {
        "access" => unsafe {
            if !sc_trusted(true) {
                sc_link(false)
            }
            sc_observe(p.floating)
        },
        "keys" => unsafe { sc_link(true) },
        "key" | "remove" => match unsafe { sc_manage_key(action == "remove") } {
            0 => return Ok(current(&app)),
            1 => p.connected = true,
            2 => p.connected = false,
            -2 => return Err("Enter a valid OpenRouter API key beginning with sk-or-.".into()),
            _ => return Err("Keychain could not save this change.".into()),
        },
        "model" => {
            if value.len() > 160
                || !value.contains('/')
                || !value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_/.:".contains(c))
            {
                return Err("Use a provider/model identifier.".into());
            }
            p.model = value
        }
        "shortcut" => {
            let next = value
                .parse::<Shortcut>()
                .map_err(|_| "Invalid keyboard shortcut.")?;
            if next.mods.is_empty() {
                return Err("Include a modifier key.".into());
            }
            if !app.global_shortcut().is_registered(next) {
                app.global_shortcut()
                    .register(next)
                    .map_err(|_| "That shortcut is unavailable. Try another.")?;
                let _ = app.global_shortcut().unregister(p.shortcut.as_str());
            }
            p.shortcut = value;
        }
        "login" => {
            let manager = app.autolaunch();
            if value == "true" {
                manager.enable()
            } else {
                manager.disable()
            }
            .map_err(|_| "Check Login Items in System Settings.")?;
        }
        "floating" => {
            p.floating = value == "true";
            unsafe { sc_observe(p.floating) }
        }
        "finish" => p.onboarded = true,
        _ => return Err("Unknown setting.".into()),
    }
    persist(&app, &p)?;
    *state.prefs.lock().unwrap() = p;
    Ok(current(&app))
}
#[tauri::command]
fn status(app: AppHandle) -> View {
    app.state::<Runtime>().session.lock().unwrap().view.clone()
}

fn run_request(app: &AppHandle, s: &mut Session) {
    let model = app.state::<Runtime>().prefs.lock().unwrap().model.clone();
    let input = s.input.clone();
    let id = s.view.id;
    s.view.phase = "streaming";
    s.publish(app);
    let app = app.clone();
    s.task = Some(tauri::async_runtime::spawn(async move {
        let result = router::enhance(model, input, |part| {
            let state = app.state::<Runtime>();
            let mut session = state.session.lock().unwrap();
            if session.accept(id) {
                session.view.text = part.into();
                session.publish(&app);
            }
        })
        .await;
        let state = app.state::<Runtime>();
        let mut session = state.session.lock().unwrap();
        if !session.accept(id) {
            return;
        }
        match result {
            Ok(text) => {
                session.view.phase = "ready";
                session.view.text = text;
            }
            Err(message) => {
                session.view.phase = "error";
                session.view.error = message.into();
                session.view.text.clear();
            }
        }
        session.publish(&app);
    }));
}
fn open(app: &AppHandle, button: bool, manual: bool) {
    let state = app.state::<Runtime>();
    let text = unsafe {
        if manual {
            sc_clear();
            None
        } else {
            take(sc_capture(button))
        }
    };
    let replace = text.is_some() && unsafe { sc_valid(true) };
    {
        let mut s = state.session.lock().unwrap();
        s.reset();
        if let Some(prompt) = text.filter(|t| !t.trim().is_empty()) {
            s.input = prompt;
            s.view.replace = replace;
            run_request(app, &mut s);
        } else {
            unsafe { sc_clear() };
            s.view.phase = "input";
            s.view.manual = true;
            s.publish(app);
        }
    }
    // Focusing the popup activates Spellcraft, and macOS then raises every open Spellcraft
    // window. Put away a Settings window left open in the background so only the popup
    // appears; keep it when the user is working in it (its New Prompt button).
    let settings = main_window(app);
    if settings.is_visible().unwrap_or(false)
        && !(unsafe { sc_active() } && settings.is_focused().unwrap_or(false))
    {
        let _ = settings.hide();
    }
    let w = panel(app);
    let _ = w.set_always_on_top(true);
    if let Ok(ptr) = w.ns_window() {
        unsafe { sc_position(ptr) }
    }
    let _ = w.show();
    let _ = w.set_focus();
}
extern "C" fn activate() {
    if let Some(app) = APP.get() {
        open(app, true, false)
    }
}
extern "C" fn invalidate() {
    if let Some(app) = APP.get() {
        let state = app.state::<Runtime>();
        let mut s = state.session.lock().unwrap();
        if !s.view.manual && !s.view.phase.is_empty() {
            s.view.replace = false;
            s.view.lost = true;
            s.publish(app);
        }
    }
}

/// Keeps the whitespace that surrounded the original selection, so replacing
/// " fix the bug " inside "alpha fix the bug omega" does not glue words together.
fn fit_spacing(original: &str, rewrite: &str) -> String {
    let body = rewrite.trim();
    if body.is_empty() {
        return rewrite.to_string();
    }
    let lead = &original[..original.len() - original.trim_start().len()];
    let trail = &original[original.trim_end().len()..];
    if original.trim().is_empty() {
        return format!("{lead}{body}");
    }
    format!("{lead}{body}{trail}")
}

fn close_panel(app: &AppHandle) {
    unsafe { sc_clear() };
    let state = app.state::<Runtime>();
    {
        let mut s = state.session.lock().unwrap();
        s.reset();
        s.publish(app);
    }
    let _ = panel(app).hide();
}
#[tauri::command]
fn act(app: AppHandle, id: u32, action: String, value: String) -> Result<(), String> {
    let state = app.state::<Runtime>();
    let mut s = state.session.lock().unwrap();
    if s.view.id != id {
        return Ok(());
    }
    match action.as_str() {
        "dismiss" => {
            drop(s);
            close_panel(&app);
        }
        "settings" => {
            drop(s);
            settings_window(&app);
        }
        "check" if !s.view.manual && !s.view.lost && !s.view.phase.is_empty() => {
            drop(s);
            if !unsafe { sc_valid(false) } {
                unsafe { sc_clear() };
                invalidate();
            }
        }
        "send" if s.view.phase == "input" && !value.trim().is_empty() => {
            s.input = value;
            run_request(&app, &mut s);
        }
        "retry" if (s.view.phase == "ready" && !s.view.lost) || s.view.phase == "error" => {
            let input = s.input.clone();
            let v = s.view.clone();
            s.reset();
            s.input = input;
            s.view.replace = v.replace;
            s.view.manual = v.manual;
            s.view.lost = v.lost;
            run_request(&app, &mut s);
        }
        "copy" if s.view.phase == "ready" => {
            let result = CString::new(s.view.text.as_str()).map_err(|_| "Invalid text.")?;
            if !unsafe { sc_copy(result.as_ptr()) } {
                return Err("Could not copy this rewrite.".into());
            }
        }
        "replace" if s.can_edit(id) => {
            let text = fit_spacing(&s.input, &s.view.text);
            let result = CString::new(text).map_err(|_| "Invalid text.")?;
            drop(s);
            if unsafe { sc_replace(result.as_ptr()) } {
                close_panel(&app)
            } else {
                unsafe { sc_clear() };
                invalidate()
            }
        }
        _ => (),
    }
    Ok(())
}
#[tauri::command]
fn manual(app: AppHandle) {
    open(&app, false, true)
}
#[tauri::command]
fn hide_settings(app: AppHandle) {
    let _ = main_window(&app).hide();
    let w = panel(&app);
    if w.is_visible().unwrap_or(false) {
        let _ = w.set_always_on_top(true);
        let _ = w.set_focus();
    }
}

fn main() {
    tauri::Builder::default()
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .macos_launcher(tauri_plugin_autostart::MacosLauncher::LaunchAgent)
                .arg("--login")
                .build(),
        )
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _, event| {
                    if event.state() == ShortcutState::Pressed {
                        let a = app.clone();
                        let _ = app.run_on_main_thread(move || open(&a, false, false));
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            settings,
            configure,
            status,
            act,
            manual,
            hide_settings
        ])
        .setup(|app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let a = app.handle();
            let prefs: Prefs = fs::read(path(a))
                .ok()
                .and_then(|raw| serde_json::from_slice(&raw).ok())
                .unwrap_or_default();
            let _ = APP.set(a.clone());
            a.manage(Runtime {
                prefs: Mutex::new(prefs.clone()),
                session: Mutex::default(),
            });
            unsafe {
                sc_setup(activate, invalidate);
                sc_observe(prefs.floating);
            }
            let registered = a
                .global_shortcut()
                .register(prefs.shortcut.as_str())
                .is_ok();
            let new = MenuItem::with_id(a, "new", "Enhance prompt…", true, None::<&str>)?;
            let settings = MenuItem::with_id(a, "settings", "Settings…", true, None::<&str>)?;
            let quit = MenuItem::with_id(a, "quit", "Quit Spellcraft", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(a)?;
            let menu = Menu::with_items(a, &[&new, &settings, &sep, &quit])?;
            TrayIconBuilder::new()
                .icon_templated(tauri::image::Image::from_bytes(include_bytes!(
                    "../icons/tray.png"
                ))?)
                .tooltip("Spellcraft")
                .menu(&menu)
                .on_menu_event(|app, e| match e.id().as_ref() {
                    "new" => open(app, false, true),
                    "settings" => settings_window(app),
                    "quit" => app.exit(0),
                    _ => (),
                })
                .build(a)?;
            if !prefs.onboarded || !registered || !std::env::args().any(|a| a == "--login") {
                settings_window(a)
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                if w.label() == "popup" {
                    close_panel(w.app_handle())
                } else {
                    hide_settings(w.app_handle().clone());
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Cannot start Spellcraft")
        .run(|app, event| {
            if matches!(event, tauri::RunEvent::Reopen { .. }) {
                settings_window(app)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_streams_and_actions_are_ignored() {
        let mut s = Session::default();
        s.view.phase = "streaming";
        s.view.replace = true;
        assert!(s.accept(0));
        assert!(!s.can_edit(0));
        s.view.phase = "ready";
        assert!(s.can_edit(0));
        s.view.lost = true;
        assert!(!s.can_edit(0));
        s.reset();
        s.view.phase = "streaming";
        assert!(!s.accept(0));
        assert!(s.accept(1));
    }
    #[test]
    fn replacement_keeps_surrounding_spacing() {
        // Leading space in the selection survives a trimmed rewrite.
        assert_eq!(fit_spacing(" fix the bug", "Fix it."), " Fix it.");
        // Trailing space too, and both together.
        assert_eq!(fit_spacing("fix the bug ", "Fix it."), "Fix it. ");
        assert_eq!(fit_spacing(" fix the bug ", "Fix it."), " Fix it. ");
        // Extra whitespace or newlines from the model are dropped.
        assert_eq!(fit_spacing("fix the bug", "\n  Fix it.\n"), "Fix it.");
        // Line breaks and tabs around the selection are kept exactly.
        assert_eq!(fit_spacing("\n\tfix\n\n", " Fix it. "), "\n\tFix it.\n\n");
        // Multi-byte text keeps working.
        assert_eq!(fit_spacing(" 修正 ", "修正してください"), " 修正してください ");
        // An empty rewrite is left alone.
        assert_eq!(fit_spacing(" fix ", ""), "");
    }
    #[test]
    fn settings_contain_no_prompt_or_credentials() {
        let p = serde_json::to_value(Prefs::default()).unwrap();
        assert_eq!(p.as_object().unwrap().len(), 5);
        for k in ["shortcut", "model", "onboarded", "connected", "floating"] {
            assert!(p.get(k).is_some())
        }
    }
}
