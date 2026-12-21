//! Window choreography for the Settings window and the popup.

use crate::commands::AppState;
use crate::session::Trigger;
use std::fmt::Display;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

pub const MAIN: &str = "main";
pub const POPUP: &str = "popup";

/// Logs a window operation that failed instead of discarding the error.
pub fn check<T, E: Display>(what: &str, result: Result<T, E>) {
    if let Err(e) = result {
        log::warn!("Could not {what}: {e}");
    }
}

fn window(app: &AppHandle, label: &str) -> Option<WebviewWindow> {
    let w = app.get_webview_window(label);
    if w.is_none() {
        log::error!("The {label} window is missing");
    }
    w
}

pub fn show_settings(app: &AppHandle) {
    let Some(w) = window(app, MAIN) else { return };
    if let Some(p) = window(app, POPUP) {
        check("lower the popup", p.set_always_on_top(false));
    }
    check("show Settings", w.show());
    check("restore Settings", w.unminimize());
    check("focus Settings", w.set_focus());
    check("refresh Settings", w.emit("refresh", ()));
}

pub fn hide_settings(app: &AppHandle) {
    if let Some(w) = window(app, MAIN) {
        check("hide Settings", w.hide());
    }
    if let Some(p) = window(app, POPUP) {
        if p.is_visible().unwrap_or(false) {
            check("raise the popup", p.set_always_on_top(true));
            check("focus the popup", p.set_focus());
        }
    }
}

/// Starts a popup session and shows the popup next to the selection.
pub fn open_popup(app: &AppHandle, trigger: Trigger) {
    let state = app.state::<AppState>();
    state.rewrites.open(trigger);
    // Focusing the popup activates Spellcraft, and macOS then raises every open Spellcraft
    // window. Put away a Settings window left open in the background so only the popup
    // appears; keep it when the user is working in it (its New Prompt button).
    if let Some(settings) = window(app, MAIN) {
        if settings.is_visible().unwrap_or(false)
            && !(state.desktop.active() && settings.is_focused().unwrap_or(false))
        {
            check("hide Settings", settings.hide());
        }
    }
    let Some(w) = window(app, POPUP) else { return };
    check("raise the popup", w.set_always_on_top(true));
    state.desktop.position(&w);
    check("show the popup", w.show());
    check("focus the popup", w.set_focus());
}

/// Ends the popup session and hides the popup.
pub fn close_popup(app: &AppHandle) {
    app.state::<AppState>().rewrites.close();
    hide_popup(app);
}

pub fn hide_popup(app: &AppHandle) {
    if let Some(w) = window(app, POPUP) {
        check("hide the popup", w.hide());
    }
}
