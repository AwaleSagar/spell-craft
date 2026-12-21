//! macOS adapter for `desktop::Desktop`: Accessibility, Keychain and native
//! panels, implemented in `mac.m`. All AppKit and AX calls run on the main thread.

use crate::desktop::{parse_context, Capture, Desktop, DesktopEvent, Events, ReplaceOutcome};
use std::{
    ffi::{c_char, c_void, CStr, CString},
    sync::{Arc, OnceLock},
};
use tauri::{tray::TrayIconBuilder, AppHandle, WebviewWindow, Wry};

pub const DEFAULT_SHORTCUT: &str = "Command+Shift+E";
pub const NEW_PROMPT_LABEL: &str = "New Prompt…";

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
    fn sc_has_key() -> bool;
    fn sc_ask_key() -> *mut c_char;
    fn sc_confirm_remove_key() -> bool;
    fn sc_store_key(key: *const c_char) -> bool;
    fn sc_delete_key() -> bool;
    fn sc_link(key: bool);
    fn free(ptr: *mut c_void);
}

// sc_replace results, as defined by the enum in mac.m.
const SC_REPLACED: i32 = 1;
const SC_UNCONFIRMED: i32 = 2;

// Native strings are strdup allocations, consumed exactly once.
unsafe fn take(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let s = CStr::from_ptr(ptr).to_string_lossy().into_owned();
    free(ptr.cast());
    Some(s)
}

// mac.m calls back through plain C function pointers, which cannot capture, so
// the app's event handler is kept here.
static EVENTS: OnceLock<Events> = OnceLock::new();
extern "C" fn on_activate() {
    if let Some(events) = EVENTS.get() {
        events(DesktopEvent::Activate)
    }
}
extern "C" fn on_lost() {
    if let Some(events) = EVENTS.get() {
        events(DesktopEvent::Invalidate)
    }
}

pub struct Mac;

pub fn adapter() -> Arc<dyn Desktop> {
    Arc::new(Mac)
}

impl Desktop for Mac {
    fn setup(&self, app: &AppHandle, floating: bool, events: Events) {
        if EVENTS.set(events).is_err() {
            log::warn!("The macOS adapter was set up twice");
        }
        // A menu-bar app: no Dock icon.
        crate::ui::check(
            "set the activation policy",
            app.set_activation_policy(tauri::ActivationPolicy::Accessory),
        );
        unsafe {
            sc_setup(on_activate, on_lost);
            sc_observe(floating)
        }
    }
    fn tray_icon(&self, tray: TrayIconBuilder<Wry>) -> tauri::Result<TrayIconBuilder<Wry>> {
        Ok(
            tray.icon_templated(tauri::image::Image::from_bytes(include_bytes!(
                "../icons/tray.png"
            ))?),
        )
    }
    fn accessibility(&self) -> bool {
        unsafe { sc_trusted(false) }
    }
    fn request_access(&self, floating: bool) {
        unsafe {
            if !sc_trusted(true) {
                sc_link(false)
            }
            sc_observe(floating)
        }
    }
    fn supports_floating(&self) -> bool {
        true
    }
    fn observe(&self, enabled: bool) {
        unsafe { sc_observe(enabled) }
    }
    fn active(&self) -> bool {
        unsafe { sc_active() }
    }
    fn position(&self, popup: &WebviewWindow) {
        if let Ok(ptr) = popup.ns_window() {
            unsafe { sc_position(ptr) }
        }
    }
    fn open_key_page(&self) {
        unsafe { sc_link(true) }
    }
    fn has_key(&self) -> bool {
        unsafe { sc_has_key() }
    }
    fn read_key(&self) -> Option<String> {
        unsafe { take(sc_key()) }
    }
    fn ask_key(&self) -> Option<String> {
        unsafe { take(sc_ask_key()) }
    }
    fn confirm_remove_key(&self) -> bool {
        unsafe { sc_confirm_remove_key() }
    }
    fn store_key(&self, key: &str) -> bool {
        CString::new(key).is_ok_and(|k| unsafe { sc_store_key(k.as_ptr()) })
    }
    fn delete_key(&self) -> bool {
        unsafe { sc_delete_key() }
    }
    fn capture(&self, button: bool) -> Option<Capture> {
        unsafe {
            let text = take(sc_capture(button))?;
            let writable = sc_valid(true);
            let context = take(sc_context())
                .map(|raw| parse_context(&raw))
                .unwrap_or_default();
            Some(Capture {
                text,
                context,
                writable,
            })
        }
    }
    fn valid(&self) -> bool {
        unsafe { sc_valid(false) }
    }
    fn clear(&self) {
        unsafe { sc_clear() }
    }
    fn copy(&self, text: &str) -> bool {
        CString::new(text).is_ok_and(|s| unsafe { sc_copy(s.as_ptr()) })
    }
    fn replace(&self, text: &str) -> ReplaceOutcome {
        let code = CString::new(text).map_or(0, |s| unsafe { sc_replace(s.as_ptr()) });
        match code {
            SC_REPLACED => ReplaceOutcome::Replaced,
            SC_UNCONFIRMED => ReplaceOutcome::Unconfirmed,
            _ => ReplaceOutcome::NotReplaced,
        }
    }
}
