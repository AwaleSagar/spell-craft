//! The Tauri commands: a thin adapter from the webview to the deep modules.
//! Each command checks which window called it, turns its strings into typed
//! values, and delegates. The TypeScript types for what these return are
//! generated into `src/bindings/` (see the test at the bottom).

use crate::credentials;
use crate::desktop::Desktop;
use crate::openrouter::{Credits, OpenRouter};
use crate::preferences::{check_model, check_note, today_utc, Preferences, Prefs};
use crate::session::{parse_name, Action, Effect, Rewrites, Trigger, View};
use crate::ui::{self, MAIN, POPUP};
use crate::updates::{self, About};
use serde::{Deserialize, Serialize};
use spellcraft_core::prompt::{DataPolicy, Profile};
use std::sync::Arc;
use tauri::{AppHandle, State, WebviewWindow};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use ts_rs::TS;

pub struct AppState {
    pub desktop: Arc<dyn Desktop>,
    pub prefs: Arc<Preferences>,
    pub rewrites: Arc<Rewrites>,
    pub openrouter: Arc<OpenRouter>,
}

/// What the Settings window shows: the saved preferences plus live system state.
#[derive(Serialize, TS)]
pub struct Settings {
    #[serde(flatten)]
    prefs: Prefs,
    /// A key is saved in the keychain.
    connected: bool,
    /// Accessibility access is granted for every app.
    access: bool,
    /// Access is granted, but only for apps the user chose.
    access_some: bool,
    /// The system offers a choice between every app and some apps (macOS 27.3 and later).
    access_scoped: bool,
    /// Launch at login is on.
    login: bool,
    /// The saved shortcut is registered.
    registered: bool,
    /// The saved direct-replace shortcut is registered.
    replace_registered: bool,
    /// Current day as days since 1970-01-01 UTC.
    today: u32,
}

fn current(app: &AppHandle, state: &AppState) -> Settings {
    let mut prefs = state.prefs.get();
    if prefs.active_project_entry().is_none() {
        prefs.active_project.clear();
    }
    let shortcuts = app.global_shortcut();
    let registered = shortcuts.is_registered(prefs.shortcut.as_str());
    let replace_registered = !same(&prefs.shortcut, &prefs.replace_shortcut)
        && shortcuts.is_registered(prefs.replace_shortcut.as_str());
    Settings {
        prefs,
        connected: state.desktop.has_key(),
        access: state.desktop.accessibility(),
        access_some: state.desktop.some_apps_only(),
        access_scoped: state.desktop.scoped_access(),
        login: app.autolaunch().is_enabled().unwrap_or(false),
        registered,
        replace_registered,
        today: today_utc(),
    }
}

fn same(a: &str, b: &str) -> bool {
    match (a.parse::<Shortcut>(), b.parse::<Shortcut>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Saves and registers one of the two shortcuts.
fn record(app: &AppHandle, prefs: &Preferences, value: String, direct: bool) -> Result<(), String> {
    let next = value
        .parse::<Shortcut>()
        .map_err(|_| "Invalid keyboard shortcut.")?;
    if next.mods.is_empty() {
        return Err("Include a modifier key.".into());
    }
    let pick = |p: &Prefs, direct: bool| {
        if direct {
            p.replace_shortcut.clone()
        } else {
            p.shortcut.clone()
        }
    };
    if same(&value, &prefs.read(|p| pick(p, !direct))) {
        return Err("Your other Spellcraft shortcut uses those keys. Try another.".into());
    }
    let shortcuts = app.global_shortcut();
    prefs.update_then(
        |p| {
            if direct {
                p.replace_shortcut = value;
            } else {
                p.shortcut = value;
            }
            Ok(())
        },
        // Saved first; registered only once the save worked.
        |old, _| {
            if !shortcuts.is_registered(next) {
                shortcuts
                    .register(next)
                    .map_err(|_| "That shortcut is unavailable. Try another.")?;
                // Only keys that are ours, and not the other shortcut's.
                let last = pick(old, direct);
                if shortcuts.is_registered(last.as_str()) && !same(&last, &pick(old, !direct)) {
                    ui::check(
                        "release the old shortcut",
                        shortcuts.unregister(last.as_str()),
                    );
                }
            }
            Ok(())
        },
    )
}

#[derive(Deserialize, Debug, PartialEq, Eq)]
struct ProjectDraft {
    id: String,
    name: String,
    notes: String,
}

/// A change from the Settings window.
#[derive(Debug, PartialEq)]
enum PreferenceChange {
    Access,
    OpenKeyPage,
    AddKey,
    RemoveKey,
    Model(String),
    Shortcut(String),
    ReplaceShortcut(String),
    Login(bool),
    Floating(bool),
    Finish,
    Gaps(bool),
    Credits(bool),
    Spellbook(String),
    Forget(String),
    Note(Profile, String),
    ProjectAdd(String),
    ProjectSave(ProjectDraft),
    ProjectReviewed(String),
    ProjectRemove(String),
    ProjectUse(String),
    DataPolicy(DataPolicy),
    UpdateChecks(bool),
}

impl PreferenceChange {
    fn parse(action: &str, value: String) -> Result<Self, String> {
        let on = value == "true";
        Ok(match action {
            "access" => Self::Access,
            "keys" => Self::OpenKeyPage,
            "key" => Self::AddKey,
            "remove" => Self::RemoveKey,
            "model" => Self::Model(value),
            "shortcut" => Self::Shortcut(value),
            "replace_shortcut" => Self::ReplaceShortcut(value),
            "login" => Self::Login(on),
            "floating" => Self::Floating(on),
            "finish" => Self::Finish,
            "gaps" => Self::Gaps(on),
            "credits" => Self::Credits(on),
            "update_checks" => Self::UpdateChecks(on),
            "spellbook" => Self::Spellbook(value),
            "forget" => Self::Forget(value),
            "project.add" => Self::ProjectAdd(value),
            "project.save" => Self::ProjectSave(
                serde_json::from_str(&value).map_err(|_| "Invalid project data.")?,
            ),
            "project.reviewed" => Self::ProjectReviewed(value),
            "project.remove" => Self::ProjectRemove(value),
            "project.use" => Self::ProjectUse(value),
            "data_policy" => Self::DataPolicy(
                parse_name::<DataPolicy>(&value).ok_or("Unknown privacy setting.")?,
            ),
            _ => match action.strip_prefix("note.").and_then(parse_name::<Profile>) {
                Some(profile) => Self::Note(profile, value),
                None => return Err("Unknown setting.".into()),
            },
        })
    }
}

#[tauri::command]
pub fn settings(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
) -> Result<Settings, String> {
    if window.label() != MAIN {
        return Err("Open Settings to see your settings.".into());
    }
    Ok(current(&app, &state))
}

#[tauri::command]
pub fn configure(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    action: String,
    value: String,
) -> Result<Settings, String> {
    if window.label() != MAIN {
        return Err("Open Settings to make changes.".into());
    }
    let prefs = &state.prefs;
    match PreferenceChange::parse(&action, value)? {
        PreferenceChange::Access => state.desktop.open_access_settings(),
        PreferenceChange::OpenKeyPage => state.desktop.open_key_page(),
        // The key dialogs are modal: never hold a lock across them.
        PreferenceChange::AddKey => {
            credentials::add_key(&*state.desktop)?;
        }
        PreferenceChange::RemoveKey => {
            credentials::remove_key(&*state.desktop)?;
        }
        PreferenceChange::Model(model) => {
            check_model(&model)?;
            prefs.update(|p| {
                p.model = model;
                Ok(())
            })?
        }
        PreferenceChange::Shortcut(value) => record(&app, prefs, value, false)?,
        PreferenceChange::ReplaceShortcut(value) => record(&app, prefs, value, true)?,
        PreferenceChange::Login(on) => {
            let manager = app.autolaunch();
            if on {
                manager.enable()
            } else {
                manager.disable()
            }
            .map_err(|e| {
                log::warn!("Could not change launch at login: {e}");
                "Could not change the launch at login setting."
            })?;
        }
        PreferenceChange::Floating(on) => {
            if !state.desktop.supports_floating() {
                return Err("The floating button isn’t available on this platform.".into());
            }
            prefs.update(|p| {
                p.floating = on;
                Ok(())
            })?;
            state.desktop.observe(on);
        }
        PreferenceChange::Finish => prefs.update(|p| {
            p.onboarded = true;
            Ok(())
        })?,
        PreferenceChange::Gaps(on) => prefs.update(|p| {
            p.gaps = on;
            Ok(())
        })?,
        PreferenceChange::Credits(on) => prefs.update(|p| {
            p.credits = on;
            Ok(())
        })?,
        PreferenceChange::Spellbook(text) => {
            check_note(&text)?;
            prefs.update(|p| {
                p.spellbook = text;
                Ok(())
            })?
        }
        PreferenceChange::Forget(bundle) => prefs.update(|p| {
            p.overrides.remove(&bundle);
            Ok(())
        })?,
        PreferenceChange::Note(profile, text) => {
            check_note(&text)?;
            prefs.update(|p| {
                if text.trim().is_empty() {
                    p.notes.remove(&profile);
                } else {
                    p.notes.insert(profile, text);
                }
                Ok(())
            })?
        }
        PreferenceChange::ProjectAdd(name) => {
            let today = today_utc();
            prefs.update(|p| p.add_project(&name, today))?
        }
        PreferenceChange::ProjectSave(draft) => {
            let today = today_utc();
            prefs.update(|p| p.save_project(&draft.id, &draft.name, draft.notes, today))?
        }
        PreferenceChange::ProjectReviewed(id) => {
            let today = today_utc();
            prefs.update(|p| p.mark_project_reviewed(&id, today))?
        }
        PreferenceChange::ProjectRemove(id) => prefs.update(|p| {
            p.remove_project(&id);
            Ok(())
        })?,
        PreferenceChange::ProjectUse(id) => prefs.update(|p| p.use_project(&id))?,
        PreferenceChange::DataPolicy(policy) => prefs.update(|p| {
            p.data_policy = policy;
            Ok(())
        })?,
        PreferenceChange::UpdateChecks(on) => prefs.update(|p| {
            p.update_checks = on;
            Ok(())
        })?,
    }
    Ok(current(&app, &state))
}

#[tauri::command]
pub async fn credits(window: WebviewWindow, state: State<'_, AppState>) -> Result<Credits, String> {
    if window.label() != MAIN {
        return Err("Open Settings to see your credits.".into());
    }
    let desktop = state.desktop.clone();
    let key = tauri::async_runtime::spawn_blocking(move || desktop.read_key())
        .await
        .ok()
        .flatten()
        .ok_or("Add an OpenRouter key in Settings to see your credits.")?;
    state.openrouter.credits(&key).await.map_err(Into::into)
}

#[tauri::command]
pub fn status(window: WebviewWindow, state: State<AppState>) -> Result<View, String> {
    if window.label() != POPUP {
        return Err("Only the popup can do that.".into());
    }
    Ok(state.rewrites.view())
}

#[tauri::command]
pub fn act(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    id: u32,
    action: String,
    value: String,
) -> Result<(), String> {
    if window.label() != POPUP {
        return Err("Only the popup can do that.".into());
    }
    let action = Action::parse(&action, value)?;
    match state.rewrites.apply(id, action)? {
        Effect::None => (),
        Effect::HidePopup => ui::hide_popup(&app),
        Effect::ShowSettings => ui::show_settings(&app),
    }
    Ok(())
}

#[tauri::command]
pub fn manual(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    if window.label() != MAIN {
        return Err("Open Settings to start a manual prompt.".into());
    }
    ui::open_popup(&app, Trigger::Manual);
    Ok(())
}

#[tauri::command]
pub fn hide_settings(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    if window.label() != MAIN {
        return Err("Only Settings can close itself.".into());
    }
    ui::hide_settings(&app);
    Ok(())
}

const NOT_ABOUT: &str = "Open About in Settings to do that.";

#[tauri::command]
pub fn about(window: WebviewWindow, app: AppHandle) -> Result<About, String> {
    if window.label() != MAIN {
        return Err(NOT_ABOUT.into());
    }
    Ok(updates::about(&app))
}

/// The About page's buttons and links. Progress arrives as `update` events.
#[tauri::command]
pub fn about_action(
    window: WebviewWindow,
    app: AppHandle,
    state: State<AppState>,
    action: String,
) -> Result<(), String> {
    if window.label() != MAIN {
        return Err(NOT_ABOUT.into());
    }
    match action.as_str() {
        "check" => {
            tauri::async_runtime::spawn(updates::check(app, true));
        }
        "install" => {
            tauri::async_runtime::spawn(updates::install(app));
        }
        "restart" => {
            log::info!("Restarting to finish the update");
            app.request_restart()
        }
        "store" => {
            if let Some(page) = state.desktop.store_page() {
                state.desktop.open_url(page)
            }
        }
        "copy" => {
            if !state.desktop.copy(&updates::version_info(&app)) {
                return Err("Couldn’t copy the version information.".into());
            }
        }
        link => updates::open_link(&app, link)?,
    }
    Ok(())
}

/// The user's accent shades, on platforms that have them; null elsewhere.
#[tauri::command]
pub fn accent_colors(state: State<AppState>) -> Option<[String; 2]> {
    state.desktop.accent_colors()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path};

    #[test]
    fn preference_changes_parse() {
        let p = |a: &str, v: &str| PreferenceChange::parse(a, v.into());
        assert_eq!(p("gaps", "false"), Ok(PreferenceChange::Gaps(false)));
        assert_eq!(p("login", "true"), Ok(PreferenceChange::Login(true)));
        assert_eq!(
            p("update_checks", "false"),
            Ok(PreferenceChange::UpdateChecks(false))
        );
        assert_eq!(
            p("note.coding", "Rust"),
            Ok(PreferenceChange::Note(Profile::Coding, "Rust".into()))
        );
        assert_eq!(p("key", ""), Ok(PreferenceChange::AddKey));
        assert_eq!(
            p("replace_shortcut", "Alt+K"),
            Ok(PreferenceChange::ReplaceShortcut("Alt+K".into()))
        );
        assert!(same("Shift+Control+U", "Control+Shift+KeyU"));
        assert!(!same("Control+Shift+U", "Control+Shift+E"));
        assert!(p("note.robot", "x").is_err());
        assert_eq!(p("connected", "true"), Err("Unknown setting.".into()));
        assert_eq!(
            p("project.add", "Spellcraft"),
            Ok(PreferenceChange::ProjectAdd("Spellcraft".into()))
        );
        assert_eq!(
            p(
                "project.save",
                r#"{"id":"p-1","name":"App","notes":"Rust"}"#
            ),
            Ok(PreferenceChange::ProjectSave(ProjectDraft {
                id: "p-1".into(),
                name: "App".into(),
                notes: "Rust".into(),
            }))
        );
        assert!(p("project.save", r#"{"id":"p-1"}"#).is_err());
        assert_eq!(
            p("project.reviewed", "p-1"),
            Ok(PreferenceChange::ProjectReviewed("p-1".into()))
        );
        assert_eq!(
            p("project.remove", "p-1"),
            Ok(PreferenceChange::ProjectRemove("p-1".into()))
        );
        assert_eq!(
            p("project.use", ""),
            Ok(PreferenceChange::ProjectUse("".into()))
        );
        assert_eq!(
            p("data_policy", "zero_retention"),
            Ok(PreferenceChange::DataPolicy(DataPolicy::ZeroRetention))
        );
        assert_eq!(
            p("data_policy", "no_collection"),
            Ok(PreferenceChange::DataPolicy(DataPolicy::NoCollection))
        );
        assert_eq!(
            p("data_policy", "any"),
            Ok(PreferenceChange::DataPolicy(DataPolicy::Any))
        );
        assert!(p("data_policy", "loose").is_err());
    }

    /// The TypeScript types in `src/bindings/` must match the Rust types the
    /// commands return. Regenerate them with `UPDATE_BINDINGS=1 cargo test`.
    #[test]
    fn typescript_bindings_are_current() {
        let fresh = crate::preferences::temp_dir("bindings");
        let cfg = ts_rs::Config::new().with_out_dir(&fresh);
        Settings::export_all(&cfg).unwrap();
        View::export_all(&cfg).unwrap();
        Credits::export_all(&cfg).unwrap();
        About::export_all(&cfg).unwrap();
        let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/bindings");
        let files = |dir: &Path| -> Vec<(String, String)> {
            let mut out: Vec<_> = fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|e| {
                            let name = e.file_name().to_string_lossy().into_owned();
                            (name, fs::read_to_string(e.path()).unwrap_or_default())
                        })
                        .collect()
                })
                .unwrap_or_default();
            out.sort();
            out
        };
        let generated = files(&fresh);
        if std::env::var_os("UPDATE_BINDINGS").is_some() {
            let _ = fs::remove_dir_all(&committed);
            fs::create_dir_all(&committed).unwrap();
            for (name, text) in &generated {
                fs::write(committed.join(name), text).unwrap();
            }
        }
        assert_eq!(
            files(&committed),
            generated,
            "src/bindings is out of date. Run: UPDATE_BINDINGS=1 cargo test --manifest-path src-tauri/Cargo.toml"
        );
    }
}
