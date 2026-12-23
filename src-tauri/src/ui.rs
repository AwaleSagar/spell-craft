//! Window choreography for the Settings window and the popup.

use crate::commands::AppState;
use crate::session::{Finish, Trigger};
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
    refresh_settings(app);
}

/// Tells the Settings window to read the current settings again.
pub fn refresh_settings(app: &AppHandle) {
    if let Some(w) = window(app, MAIN) {
        check("refresh Settings", w.emit("refresh", ()));
    }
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

/// The popup's size in logical pixels, as in `tauri.conf.json`.
const POPUP_SIZE: (f64, f64) = (438.0, 380.0);
/// The indicator shown while the direct shortcut works.
const INDICATOR_SIZE: (f64, f64) = (148.0, 40.0);

/// Starts a popup session and shows the popup next to the selection.
pub fn open_popup(app: &AppHandle, trigger: Trigger) {
    let state = app.state::<AppState>();
    if !state.rewrites.open(trigger) {
        return;
    }
    let Some(w) = window(app, POPUP) else { return };
    if state.rewrites.direct() {
        check("raise the indicator", w.set_always_on_top(true));
        state.desktop.place(&w, INDICATOR_SIZE.0, INDICATOR_SIZE.1);
        state.desktop.show_unfocused(&w);
    } else {
        show_popup(app, &w, true);
    }
}

/// Shows the full popup. Without `focus`, the user's app keeps the keyboard.
fn show_popup(app: &AppHandle, w: &WebviewWindow, focus: bool) {
    let state = app.state::<AppState>();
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
    check("raise the popup", w.set_always_on_top(true));
    state.desktop.place(w, POPUP_SIZE.0, POPUP_SIZE.1);
    if focus {
        check("show the popup", w.show());
        check("focus the popup", w.set_focus());
    } else {
        state.desktop.show_unfocused(w);
    }
}

/// The direct shortcut: rewrites the selection in place. Pressed again, it cancels.
pub fn replace_selection(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.rewrites.direct() {
        log::info!("Direct replacement cancelled");
        close_popup(app);
    } else if !state.desktop.active() {
        open_popup(app, Trigger::Direct);
    }
}

/// The rewrite for direct replacement `id` arrived or failed.
pub fn finish_direct(app: &AppHandle, id: u32) {
    match app.state::<AppState>().rewrites.finish_direct(id) {
        Finish::Stale => (),
        Finish::Replaced => {
            log::info!("Replaced the selection directly");
            hide_popup(app)
        }
        Finish::Unchanged => {
            log::info!("Direct replacement needed no changes");
            hide_popup(app)
        }
        Finish::Review { focus } => {
            log::info!("Direct replacement needs review");
            if let Some(w) = window(app, POPUP) {
                show_popup(app, &w, focus);
            }
        }
    }
}

/// Ends the popup session and hides the popup.
pub fn close_popup(app: &AppHandle) {
    app.state::<AppState>().rewrites.close();
    hide_popup(app);
}

pub fn hide_popup(app: &AppHandle) {
    if let Some(w) = window(app, POPUP) {
        app.state::<AppState>().desktop.hide(&w);
    }
}
