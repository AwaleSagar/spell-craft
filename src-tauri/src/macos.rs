use super::{parse_context, Context};
use std::ffi::{c_char, c_void, CStr, CString};
use tauri::WebviewWindow;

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
pub fn read_key() -> Option<String> {
    unsafe { take(sc_key()) }
}

pub fn setup(floating: bool) {
    unsafe {
        sc_setup(super::activate, super::invalidate);
        sc_observe(floating)
    }
}
pub fn observe(enabled: bool) {
    unsafe { sc_observe(enabled) }
}
pub fn request_access(floating: bool) {
    unsafe {
        if !sc_trusted(true) {
            sc_link(false)
        }
        sc_observe(floating)
    }
}
pub fn trusted() -> bool {
    unsafe { sc_trusted(false) }
}
pub fn active() -> bool {
    unsafe { sc_active() }
}
pub fn keys() {
    unsafe { sc_link(true) }
}
pub fn manage_key(remove: bool) -> i32 {
    unsafe { sc_manage_key(remove) }
}
pub fn position(w: &WebviewWindow) {
    if let Ok(ptr) = w.ns_window() {
        unsafe { sc_position(ptr) }
    }
}
pub fn clear() {
    unsafe { sc_clear() }
}
pub fn capture(button: bool) -> Option<(String, Context, bool)> {
    unsafe {
        let text = take(sc_capture(button))?;
        let replace = sc_valid(true);
        let context = take(sc_context())
            .map(|raw| parse_context(&raw))
            .unwrap_or_default();
        Some((text, context, replace))
    }
}
pub fn valid() -> bool {
    unsafe { sc_valid(false) }
}
pub fn copy(text: &str) -> bool {
    CString::new(text).is_ok_and(|s| unsafe { sc_copy(s.as_ptr()) })
}
pub fn replace(text: &str) -> i32 {
    CString::new(text).map_or(0, |s| unsafe { sc_replace(s.as_ptr()) })
}
