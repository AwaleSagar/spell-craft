mod prompt;
mod router;
use prompt::{Clarification, Gap, Mode, Profile};
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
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
    fn sc_context() -> *mut c_char;
    fn sc_valid(editing: bool) -> bool;
    fn sc_replace(text: *const c_char) -> i32;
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

/// The destination the user picked for an app, remembered by bundle id.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Override {
    profile: Profile,
    #[serde(default)]
    app: String,
}

// A map entry that no longer parses (say, a profile from a newer version) is dropped
// instead of resetting every preference.
fn lenient<'de, D, K, V>(d: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: DeserializeOwned + Ord,
    V: DeserializeOwned,
{
    let Value::Object(map) = Value::deserialize(d)? else {
        return Ok(BTreeMap::new());
    };
    Ok(map
        .into_iter()
        .filter_map(|(k, v)| {
            Some((
                serde_json::from_value(Value::String(k)).ok()?,
                serde_json::from_value(v).ok()?,
            ))
        })
        .collect())
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Prefs {
    model: String,
    shortcut: String,
    floating: bool,
    connected: bool,
    onboarded: bool,
    /// Ask the model for open questions after the rewrite.
    gaps: bool,
    /// Show the remaining OpenRouter balance whenever Settings opens.
    /// Off by default: the balance stays masked until the user asks for it.
    credits: bool,
    /// Background notes sent with every rewrite.
    spellbook: String,
    /// Background notes sent only for one destination.
    #[serde(deserialize_with = "lenient")]
    notes: BTreeMap<Profile, String>,
    /// The last mode picked for each destination.
    #[serde(deserialize_with = "lenient")]
    modes: BTreeMap<Profile, Mode>,
    /// Destinations the user chose for apps, by bundle id.
    #[serde(deserialize_with = "lenient")]
    overrides: BTreeMap<String, Override>,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            model: "deepseek/deepseek-v4.1-flash-1214".into(),
            shortcut: "Command+Shift+E".into(),
            floating: false,
            connected: false,
            onboarded: false,
            gaps: true,
            credits: false,
            spellbook: String::new(),
            notes: BTreeMap::new(),
            modes: BTreeMap::new(),
            overrides: BTreeMap::new(),
        }
    }
}
impl Prefs {
    /// A remembered destination for the app wins over the built-in guess.
    fn profile_for(&self, bundle: &str, host: &str) -> Profile {
        match self.overrides.get(bundle) {
            Some(o) if !bundle.is_empty() => o.profile,
            _ => prompt::profile_for(bundle, host),
        }
    }
    fn mode_for(&self, profile: Profile) -> Mode {
        self.modes
            .get(&profile)
            .copied()
            .unwrap_or_else(|| Mode::default_for(profile))
    }
    /// The global notes and this destination's notes, trimmed, non-empty ones joined.
    fn spellbook_for(&self, profile: Profile) -> String {
        let note = self.notes.get(&profile).map_or("", |n| n.trim());
        [self.spellbook.trim(), note]
            .into_iter()
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

fn parse<T: DeserializeOwned>(value: &str) -> Option<T> {
    serde_json::from_value(Value::String(value.into())).ok()
}

fn check_note(value: &str) -> Result<(), String> {
    if value.chars().count() > prompt::SPELLBOOK_LIMIT {
        return Err("Keep notes under 600 characters.".into());
    }
    Ok(())
}

/// Adds the user's answer to an open question, replacing an earlier answer to the same one.
fn apply_clarification(list: &mut Vec<Clarification>, value: &str) -> Result<(), &'static str> {
    let c: Clarification = serde_json::from_str(value).map_err(|_| "Invalid answer.")?;
    let label = c.label.trim();
    let answer = c.answer.trim();
    if label.is_empty() || label.chars().count() > 40 {
        return Err("Questions need a label under 40 characters.");
    }
    if answer.is_empty() || answer.chars().count() > 200 {
        return Err("Answers must be 1 to 200 characters.");
    }
    let next = Clarification {
        label: label.into(),
        answer: answer.into(),
    };
    if let Some(existing) = list
        .iter_mut()
        .find(|c| c.label.eq_ignore_ascii_case(label))
    {
        *existing = next;
    } else if list.len() >= 6 {
        return Err("You can answer up to 6 questions.");
    } else {
        list.push(next);
    }
    Ok(())
}

/// What `sc_context` reports about the captured field.
#[derive(Default, Debug, PartialEq)]
struct Context {
    bundle: String,
    host: String,
    app: String,
}
fn parse_context(raw: &str) -> Context {
    let mut parts = raw.splitn(3, '\n').map(|p| p.trim().to_owned());
    Context {
        bundle: parts.next().unwrap_or_default(),
        host: parts.next().unwrap_or_default(),
        app: parts.next().unwrap_or_default(),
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
    /// The captured or typed input, for the popup's local diff.
    original: String,
    profile: Profile,
    mode: Mode,
    /// Open questions from the model; non-empty only when ready.
    gaps: Vec<Gap>,
    /// Answers applied to this rewrite so far.
    clarifications: Vec<Clarification>,
    /// Display name of the captured app; empty for manual input.
    app: String,
}
// The view holds profile, mode, clarifications and app; `bundle` stays private to Rust.
#[derive(Default)]
struct Session {
    view: View,
    input: String,
    bundle: String,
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
        self.bundle.clear();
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
    /// After a Replace that did not complete. Returns false when no rewrite is showing.
    fn mark_replace_failed(&mut self, unconfirmed: bool) -> bool {
        if self.view.manual || self.view.phase != "ready" {
            return false;
        }
        self.view.replace = false;
        self.view.lost = true;
        self.view.error = if unconfirmed { UNCONFIRMED_MESSAGE } else { NOT_REPLACED_MESSAGE }.into();
        true
    }
    /// Replace without a safe target field: the rewrite becomes the popup's own
    /// editable prompt, as a fresh manual entry that keeps destination and mode.
    /// Returns false (and changes nothing) unless a finished rewrite is showing.
    fn swap_into_input(&mut self) -> bool {
        if self.view.phase != "ready" || self.view.text.trim().is_empty() {
            return false;
        }
        let text = std::mem::take(&mut self.view.text);
        let (profile, mode) = (self.view.profile, self.view.mode);
        self.reset();
        self.view.phase = "input";
        self.view.manual = true;
        self.view.text = text;
        self.view.profile = profile;
        self.view.mode = mode;
        true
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
        "gaps" => p.gaps = value == "true",
        "credits" => p.credits = value == "true",
        "spellbook" => {
            check_note(&value)?;
            p.spellbook = value
        }
        "forget" => {
            p.overrides.remove(&value);
        }
        _ => match action.strip_prefix("note.").and_then(parse::<Profile>) {
            Some(profile) => {
                check_note(&value)?;
                if value.trim().is_empty() {
                    p.notes.remove(&profile);
                } else {
                    p.notes.insert(profile, value);
                }
            }
            None => return Err("Unknown setting.".into()),
        },
    }
    persist(&app, &p)?;
    *state.prefs.lock().unwrap() = p;
    Ok(current(&app))
}
#[tauri::command]
async fn credits(window: WebviewWindow) -> Result<router::Credits, String> {
    if window.label() != "main" {
        return Err("Open Settings to see your credits.".into());
    }
    router::credits().await.map_err(Into::into)
}
#[tauri::command]
fn status(app: AppHandle) -> View {
    app.state::<Runtime>().session.lock().unwrap().view.clone()
}

fn run_request(app: &AppHandle, s: &mut Session) {
    let state = app.state::<Runtime>();
    let (payload, wanted) = {
        let prefs = state.prefs.lock().unwrap();
        let spellbook = prefs.spellbook_for(s.view.profile);
        let request = prompt::Request {
            profile: s.view.profile,
            mode: s.view.mode,
            spellbook: &spellbook,
            clarifications: &s.view.clarifications,
            gaps: prefs.gaps,
            ..prompt::Request::new(&s.input)
        };
        (
            prompt::payload(&prefs.model, &request),
            request.wants_gaps(),
        )
    };
    let id = s.view.id;
    s.view.original = s.input.clone();
    s.view.phase = "streaming";
    s.view.text.clear();
    s.view.error.clear();
    s.view.gaps.clear();
    s.publish(app);
    let app = app.clone();
    s.task = Some(tauri::async_runtime::spawn(async move {
        let result = router::enhance(payload, |part| {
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
            Ok((text, gaps)) => {
                session.view.phase = "ready";
                session.view.text = text;
                session.view.gaps = if wanted {
                    open_gaps(gaps, &session.view.clarifications)
                } else {
                    vec![]
                };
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
/// Questions the user already answered are not asked again.
fn open_gaps(gaps: Vec<Gap>, answered: &[Clarification]) -> Vec<Gap> {
    gaps.into_iter()
        .filter(|g| {
            !answered
                .iter()
                .any(|c| c.label.eq_ignore_ascii_case(&g.label))
        })
        .collect()
}
/// Runs the same input again with a fresh id, keeping where it goes and how it is rewritten.
fn rerun(app: &AppHandle, s: &mut Session) {
    let input = std::mem::take(&mut s.input);
    let bundle = std::mem::take(&mut s.bundle);
    let v = s.view.clone();
    s.reset();
    s.input = input;
    s.bundle = bundle;
    s.view.replace = v.replace;
    s.view.manual = v.manual;
    s.view.lost = v.lost;
    s.view.profile = v.profile;
    s.view.mode = v.mode;
    s.view.clarifications = v.clarifications;
    s.view.app = v.app;
    run_request(app, s);
}
/// Changes preferences from the popup, saving them before they take effect.
fn remember(app: &AppHandle, change: impl FnOnce(&mut Prefs)) -> Result<(), String> {
    let state = app.state::<Runtime>();
    let mut prefs = state.prefs.lock().unwrap();
    let mut next = prefs.clone();
    change(&mut next);
    persist(app, &next)?;
    *prefs = next;
    Ok(())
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
    let context = text
        .as_ref()
        .and_then(|_| unsafe { take(sc_context()) })
        .map(|raw| parse_context(&raw))
        .unwrap_or_default();
    {
        let mut s = state.session.lock().unwrap();
        s.reset();
        if let Some(prompt) = text.filter(|t| !t.trim().is_empty()) {
            let prefs = state.prefs.lock().unwrap();
            s.view.profile = prefs.profile_for(&context.bundle, &context.host);
            s.view.mode = prefs.mode_for(s.view.profile);
            drop(prefs);
            s.input = prompt;
            s.bundle = context.bundle;
            s.view.app = context.app;
            s.view.replace = replace;
            run_request(app, &mut s);
        } else {
            unsafe { sc_clear() };
            s.view.profile = Profile::General;
            s.view.mode = state.prefs.lock().unwrap().mode_for(Profile::General);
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
// sc_replace results; keep in step with the enum in mac.m.
const REPLACED: i32 = 1;
const UNCONFIRMED: i32 = 2;
const NOT_REPLACED_MESSAGE: &str = "Couldn’t replace the text in the app. Copy the rewrite instead.";
const UNCONFIRMED_MESSAGE: &str =
    "Couldn’t confirm the change. Check the text in the app before pasting, or copy the rewrite.";

/// Replace did not finish: keep the rewrite on screen with Copy, and say what happened,
/// so a failed write is never mistaken for a successful one.
fn replace_failed(unconfirmed: bool) {
    if let Some(app) = APP.get() {
        let state = app.state::<Runtime>();
        let mut s = state.session.lock().unwrap();
        if s.mark_replace_failed(unconfirmed) {
            s.publish(app);
        }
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
/// After a mode or destination change: rewrite again if there is a rewrite, else just show it.
fn refresh(app: &AppHandle, s: &mut Session) {
    if matches!(s.view.phase, "streaming" | "ready" | "error") {
        rerun(app, s);
    } else {
        s.publish(app);
    }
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
            rerun(&app, &mut s);
        }
        "mode" => {
            let mode = parse::<Mode>(&value).ok_or("Unknown mode.")?;
            let profile = s.view.profile;
            remember(&app, |p| {
                p.modes.insert(profile, mode);
            })?;
            s.view.mode = mode;
            refresh(&app, &mut s);
        }
        "profile" => {
            let profile = parse::<Profile>(&value).ok_or("Unknown destination.")?;
            if !s.bundle.is_empty() {
                let (bundle, name) = (s.bundle.clone(), s.view.app.clone());
                remember(&app, |p| {
                    p.overrides.insert(bundle, Override { profile, app: name });
                })?;
            }
            s.view.profile = profile;
            s.view.mode = state.prefs.lock().unwrap().mode_for(profile);
            refresh(&app, &mut s);
        }
        "clarify" if s.view.phase == "ready" => {
            apply_clarification(&mut s.view.clarifications, &value)?;
            rerun(&app, &mut s);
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
            let outcome = unsafe { sc_replace(result.as_ptr()) };
            if outcome == REPLACED {
                close_panel(&app)
            } else {
                unsafe { sc_clear() };
                replace_failed(outcome == UNCONFIRMED)
            }
        }
        // Replace when there is no field Spellcraft may write to (manual entry,
        // terminals, or a selection that changed): edit the rewrite in the popup.
        // Nothing is written to another app and the clipboard is untouched.
        "swap" if s.view.id == id && !s.can_edit(id) && s.swap_into_input() => {
            unsafe { sc_clear() };
            s.publish(&app);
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
            credits,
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
    fn a_failed_replace_says_so_and_keeps_the_rewrite() {
        let mut s = Session::default();
        s.view.phase = "ready";
        s.view.replace = true;
        s.view.text = "Fix it.".into();
        assert!(s.mark_replace_failed(false));
        assert!(s.view.lost && !s.view.replace && !s.can_edit(0));
        assert_eq!(s.view.error, NOT_REPLACED_MESSAGE);
        assert_eq!(s.view.text, "Fix it.");
        assert!(s.mark_replace_failed(true));
        assert_eq!(s.view.error, UNCONFIRMED_MESSAGE);
        // A new request starts clean.
        s.reset();
        assert!(s.view.error.is_empty() && !s.view.lost);
        // Nothing to mark without a finished rewrite, or in a manual session.
        assert!(!s.mark_replace_failed(false));
        s.view.phase = "ready";
        s.view.manual = true;
        assert!(!s.mark_replace_failed(false));
    }
    #[test]
    fn replace_without_a_target_edits_the_rewrite_in_the_popup() {
        let mut s = Session::default();
        // Nothing to swap until a rewrite has finished.
        s.view.phase = "streaming";
        s.view.text = "Partial".into();
        assert!(!s.swap_into_input());
        assert_eq!(s.view.phase, "streaming");
        s.view.phase = "ready";
        s.view.text = "  ".into();
        assert!(!s.swap_into_input());
        // A finished rewrite becomes a fresh manual prompt, keeping destination and mode.
        s.input = "write something".into();
        s.bundle = "com.example.app".into();
        s.view.text = "Write a launch post.".into();
        s.view.profile = Profile::Coding;
        s.view.mode = Mode::Spec;
        s.view.app = "Cursor".into();
        s.view.lost = true;
        s.view.gaps = vec![Gap { label: "A".into(), options: vec!["b".into()] }];
        s.view.clarifications = vec![Clarification { label: "A".into(), answer: "b".into() }];
        let id = s.view.id;
        assert!(s.swap_into_input());
        assert_eq!(s.view.id, id + 1);
        assert_eq!(s.view.phase, "input");
        assert!(s.view.manual && !s.view.replace && !s.view.lost);
        assert_eq!(s.view.text, "Write a launch post.");
        assert_eq!((s.view.profile, s.view.mode), (Profile::Coding, Mode::Spec));
        assert!(s.view.app.is_empty() && s.view.gaps.is_empty() && s.view.clarifications.is_empty());
        assert!(s.input.is_empty() && s.bundle.is_empty());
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
        assert_eq!(
            fit_spacing(" 修正 ", "修正してください"),
            " 修正してください "
        );
        // An empty rewrite is left alone.
        assert_eq!(fit_spacing(" fix ", ""), "");
    }
    #[test]
    fn settings_contain_no_prompt_or_credentials() {
        let p = serde_json::to_value(Prefs::default()).unwrap();
        let keys = [
            "shortcut",
            "model",
            "onboarded",
            "connected",
            "floating",
            "gaps",
            "credits",
            "spellbook",
            "notes",
            "modes",
            "overrides",
        ];
        assert_eq!(p.as_object().unwrap().len(), keys.len());
        for k in keys {
            assert!(p.get(k).is_some())
        }
        assert_eq!(p["gaps"], true);
        assert_eq!(p["credits"], false);
    }
    #[test]
    fn old_preferences_still_load() {
        let old = r#"{"model":"a/b","shortcut":"Alt+Space","floating":true,"connected":true,"onboarded":true}"#;
        let p: Prefs = serde_json::from_str(old).unwrap();
        assert_eq!(
            (p.model.as_str(), p.shortcut.as_str()),
            ("a/b", "Alt+Space")
        );
        assert!(p.floating && p.connected && p.onboarded && p.gaps && !p.credits);
        assert!(
            p.spellbook.is_empty()
                && p.notes.is_empty()
                && p.modes.is_empty()
                && p.overrides.is_empty()
        );
    }
    #[test]
    fn preferences_round_trip_and_skip_unknown_entries() {
        let mut p = Prefs::default();
        p.notes.insert(Profile::Coding, "Rust".into());
        p.modes.insert(Profile::Human, Mode::Shorten);
        p.overrides.insert(
            "com.example.app".into(),
            Override {
                profile: Profile::Image,
                app: "Example".into(),
            },
        );
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(json["notes"]["coding"], "Rust");
        assert_eq!(json["modes"]["human"], "shorten");
        assert_eq!(json["overrides"]["com.example.app"]["profile"], "image");
        let back: Prefs = serde_json::from_value(json).unwrap();
        assert_eq!(back.notes, p.notes);
        assert_eq!(back.modes, p.modes);
        assert_eq!(back.overrides, p.overrides);
        // A newer or damaged entry is dropped without losing the other preferences.
        let mixed = r#"{"model":"a/b","notes":{"coding":"Rust","video":"x"},"modes":{"chat":"loud","image":"spec"},"overrides":{"x":{"profile":"robot"},"y":{"profile":"chat"}},"gaps":false}"#;
        let p: Prefs = serde_json::from_str(mixed).unwrap();
        assert_eq!(p.model, "a/b");
        assert!(!p.gaps);
        assert_eq!(p.notes.len(), 1);
        assert_eq!(p.modes.get(&Profile::Image), Some(&Mode::Spec));
        assert_eq!(p.modes.len(), 1);
        assert_eq!(p.overrides.keys().collect::<Vec<_>>(), ["y"]);
        assert_eq!(p.overrides["y"].app, "");
        let p: Prefs = serde_json::from_str(r#"{"notes":null,"modes":[1]}"#).unwrap();
        assert!(p.notes.is_empty() && p.modes.is_empty());
    }
    #[test]
    fn profile_and_mode_resolution() {
        let mut p = Prefs::default();
        assert_eq!(
            p.profile_for("com.google.Chrome", "chatgpt.com"),
            Profile::Chat
        );
        assert_eq!(
            p.profile_for("com.tinyspeck.slackmacgap", ""),
            Profile::Human
        );
        p.overrides.insert(
            "com.google.Chrome".into(),
            Override {
                profile: Profile::Coding,
                app: "Google Chrome".into(),
            },
        );
        assert_eq!(
            p.profile_for("com.google.Chrome", "chatgpt.com"),
            Profile::Coding
        );
        p.overrides.insert(
            "".into(),
            Override {
                profile: Profile::Image,
                app: "".into(),
            },
        );
        assert_eq!(p.profile_for("", ""), Profile::General);
        assert_eq!(p.mode_for(Profile::Human), Mode::Polish);
        assert_eq!(p.mode_for(Profile::Coding), Mode::Clarify);
        p.modes.insert(Profile::Coding, Mode::Spec);
        assert_eq!(p.mode_for(Profile::Coding), Mode::Spec);
    }
    #[test]
    fn spellbook_joins_global_and_destination_notes() {
        let mut p = Prefs::default();
        assert_eq!(p.spellbook_for(Profile::Coding), "");
        p.spellbook = "  I am a backend engineer. \n".into();
        assert_eq!(p.spellbook_for(Profile::Coding), "I am a backend engineer.");
        p.notes.insert(Profile::Coding, " Rust and Tauri. ".into());
        p.notes.insert(Profile::Human, "Sign as Sam.".into());
        assert_eq!(
            p.spellbook_for(Profile::Coding),
            "I am a backend engineer.\nRust and Tauri."
        );
        assert_eq!(p.spellbook_for(Profile::Chat), "I am a backend engineer.");
        p.spellbook = "   ".into();
        assert_eq!(p.spellbook_for(Profile::Human), "Sign as Sam.");
        assert!(check_note(&"é".repeat(600)).is_ok());
        assert!(check_note(&"é".repeat(601)).is_err());
    }
    #[test]
    fn clarifications_are_validated_and_replaced() {
        let mut list = vec![];
        let add = |list: &mut Vec<Clarification>, label: &str, answer: &str| {
            apply_clarification(
                list,
                &serde_json::json!({"label":label,"answer":answer}).to_string(),
            )
        };
        assert!(add(&mut list, " Audience ", " customers ").is_ok());
        assert_eq!(
            list,
            [Clarification {
                label: "Audience".into(),
                answer: "customers".into()
            }]
        );
        assert!(add(&mut list, "audience", "investors").is_ok());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].answer, "investors");
        assert!(add(&mut list, "Tone", "   ").is_err());
        assert!(add(&mut list, "Tone", &"a".repeat(201)).is_err());
        assert!(add(&mut list, "", "x").is_err());
        assert!(add(&mut list, &"L".repeat(41), "x").is_err());
        assert!(apply_clarification(&mut list, "not json").is_err());
        assert!(apply_clarification(&mut list, r#"{"label":"A"}"#).is_err());
        for i in 1..6 {
            assert!(add(&mut list, &format!("Q{i}"), "yes").is_ok());
        }
        assert_eq!(list.len(), 6);
        assert!(add(&mut list, "Q7", "yes").is_err());
        assert!(add(&mut list, "Q1", "no").is_ok());
        assert_eq!(list.len(), 6);
    }
    #[test]
    fn answered_gaps_are_not_asked_again() {
        let gaps = vec![
            Gap {
                label: "Audience".into(),
                options: vec!["a".into()],
            },
            Gap {
                label: "Tone".into(),
                options: vec!["b".into()],
            },
        ];
        let answered = [Clarification {
            label: "audience".into(),
            answer: "x".into(),
        }];
        let left = open_gaps(gaps, &answered);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].label, "Tone");
    }
    #[test]
    fn capture_context_is_parsed() {
        assert_eq!(
            parse_context("com.google.Chrome\nchatgpt.com\nGoogle Chrome"),
            Context {
                bundle: "com.google.Chrome".into(),
                host: "chatgpt.com".into(),
                app: "Google Chrome".into()
            }
        );
        assert_eq!(
            parse_context("com.apple.mail\n\nMail"),
            Context {
                bundle: "com.apple.mail".into(),
                host: "".into(),
                app: "Mail".into()
            }
        );
        assert_eq!(parse_context(""), Context::default());
        assert_eq!(parse_context("a\nb\nc\nd").app, "c\nd");
    }
    #[test]
    fn view_serializes_the_new_fields() {
        let v = serde_json::to_value(View::default()).unwrap();
        for k in [
            "original",
            "profile",
            "mode",
            "gaps",
            "clarifications",
            "app",
        ] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert_eq!(v["profile"], "general");
        assert_eq!(v["mode"], "clarify");
    }
    #[test]
    fn mode_and_profile_strings_parse() {
        assert_eq!(parse::<Mode>("spec"), Some(Mode::Spec));
        assert_eq!(parse::<Profile>("coding"), Some(Profile::Coding));
        assert_eq!(parse::<Mode>("Spec"), None);
        assert_eq!(parse::<Profile>("robot"), None);
    }
}
