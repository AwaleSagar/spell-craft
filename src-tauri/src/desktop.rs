//! The seam between Spellcraft and the operating system.
//!
//! Everything platform-specific (reading the selection, writing it back, the
//! keychain, native dialogs, the tray icon) sits behind `Desktop`. There are two
//! adapters, `macos.rs` and `windows.rs`, selected at compile time in `main.rs`,
//! and a fake for tests. Adapters are leaf modules: they never call back into
//! the rest of the app except through the `Events` callback given to `setup`.

use std::sync::Arc;
use tauri::{tray::TrayIconBuilder, AppHandle, WebviewWindow, Wry};

/// Where captured text came from. Used only on the device, to pick a destination.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Context {
    /// The app's bundle id on macOS, its lowercase executable name on Windows.
    pub bundle: String,
    /// The page host in a browser (never the full URL); empty elsewhere.
    pub host: String,
    /// The app's display name.
    pub app: String,
}

/// Text read from another app.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    pub text: String,
    pub context: Context,
    /// True when the user selected the text, false when it is the whole text box.
    pub selected: bool,
    /// True when `replace` may later write a rewrite back into the same field.
    pub writable: bool,
}

/// What happened to a Replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReplaceOutcome {
    /// Nothing was written.
    #[default]
    NotReplaced,
    /// The field now holds the rewrite.
    Replaced,
    /// A write was attempted, but reading the field back did not show the rewrite.
    Unconfirmed,
}

/// Things the OS reports outside a command. Only the macOS adapter sends them
/// today (the floating button and selection tracking are macOS features).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub enum DesktopEvent {
    /// The floating Enhance button was clicked.
    Activate,
    /// The captured selection changed, so Replace may no longer write to it.
    Invalidate,
    /// The user turned on accessibility access.
    AccessGranted,
}

pub type Events = Arc<dyn Fn(DesktopEvent) + Send + Sync>;

pub trait Desktop: Send + Sync {
    /// Called once, after the app's windows exist.
    fn setup(&self, app: &AppHandle, floating: bool, events: Events);
    /// Sets the platform's tray or menu-bar icon.
    fn tray_icon(&self, tray: TrayIconBuilder<Wry>) -> tauri::Result<TrayIconBuilder<Wry>>;

    /// Whether Spellcraft may read and write text in every other app.
    fn accessibility(&self) -> bool {
        true
    }
    /// Whether the user allowed only some apps.
    fn some_apps_only(&self) -> bool {
        false
    }
    /// Whether the system lets the user choose between every app and some apps.
    fn scoped_access(&self) -> bool {
        false
    }
    /// Shows the system's own request for accessibility access, where there is
    /// one. It also lists Spellcraft in the system's Accessibility settings.
    fn ask_access(&self) {}
    /// Opens the system's Accessibility settings, where there are any.
    fn open_access_settings(&self) {}
    /// Whether this platform offers the floating Enhance button.
    fn supports_floating(&self) -> bool {
        false
    }
    /// Turns the floating Enhance button on or off.
    fn observe(&self, _enabled: bool) {}
    /// True while one of Spellcraft's own windows is in front.
    fn active(&self) -> bool;
    /// Resizes the popup (in logical pixels) and moves it next to the pointer.
    fn place(&self, popup: &WebviewWindow, width: f64, height: f64);
    /// Shows the popup and leaves keyboard focus in the app the user is in.
    fn show_unfocused(&self, popup: &WebviewWindow);
    /// Hides the popup, however it was shown, and gives the keyboard back to the user's app.
    fn hide(&self, popup: &WebviewWindow);
    /// The user's accent shades for light and dark surfaces, where the OS has them.
    fn accent_colors(&self) -> Option<[String; 2]> {
        None
    }

    /// Opens a web page in the browser, or a page in a system app.
    fn open_url(&self, url: &str);
    /// The app's Microsoft Store page, when the Store installed this copy.
    fn store_page(&self) -> Option<&'static str> {
        None
    }
    /// Opens OpenRouter's key page in the browser.
    fn open_key_page(&self) {
        self.open_url("https://openrouter.ai/settings/keys")
    }
    /// Whether a key is saved. Never reads the key itself.
    fn has_key(&self) -> bool;
    /// The saved key. Slow on some systems: call off the main thread.
    fn read_key(&self) -> Option<String>;
    /// Shows the native password dialog. None when cancelled.
    fn ask_key(&self) -> Option<String>;
    /// Asks the user to confirm removing the key.
    fn confirm_remove_key(&self) -> bool;
    fn store_key(&self, key: &str) -> bool;
    /// True when no key remains, including when there was none.
    fn delete_key(&self) -> bool;

    /// Reads the selection, or the focused text box when nothing is selected.
    /// `button` says the floating button, not the shortcut, asked for it.
    fn capture(&self, button: bool) -> Option<Capture>;
    /// Whether the captured field is still the one Replace would write to.
    fn valid(&self) -> bool;
    /// Forgets the captured field.
    fn clear(&self);
    fn copy(&self, text: &str) -> bool;
    /// Writes `text` over the captured selection, only if it is unchanged.
    fn replace(&self, text: &str) -> ReplaceOutcome;
}

/// Parses `sc_context`'s "bundle\nhost\napp" string.
#[cfg(any(test, target_os = "macos"))]
pub fn parse_context(raw: &str) -> Context {
    let mut parts = raw.splitn(3, '\n').map(|p| p.trim().to_owned());
    Context {
        bundle: parts.next().unwrap_or_default(),
        host: parts.next().unwrap_or_default(),
        app: parts.next().unwrap_or_default(),
    }
}

#[cfg(test)]
pub mod fake {
    //! An in-memory desktop for tests. Set its state, then read what was done.
    use super::*;
    use crate::locks::Lock;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct State {
        pub capture: Option<Capture>,
        pub valid: bool,
        pub replace: ReplaceOutcome,
        pub copy_ok: bool,
        pub key: Option<String>,
        /// What the password dialog returns.
        pub typed: Option<String>,
        pub confirm: bool,
        pub store_ok: bool,
        pub delete_ok: bool,
        // Recorded calls.
        pub copied: Vec<String>,
        pub replaced: Vec<String>,
        pub clears: usize,
    }

    #[derive(Default)]
    pub struct FakeDesktop(pub Mutex<State>);

    impl FakeDesktop {
        pub fn new(change: impl FnOnce(&mut State)) -> Arc<Self> {
            let fake = Self::default();
            {
                let mut s = fake.0.guard();
                s.valid = true;
                s.copy_ok = true;
                s.store_ok = true;
                s.delete_ok = true;
                s.key = Some("sk-or-test-key-123".into());
                change(&mut s);
            }
            Arc::new(fake)
        }
        pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
            self.0.guard()
        }
    }

    impl Desktop for FakeDesktop {
        fn setup(&self, _: &AppHandle, _: bool, _: Events) {}
        fn tray_icon(&self, t: TrayIconBuilder<Wry>) -> tauri::Result<TrayIconBuilder<Wry>> {
            Ok(t)
        }
        fn active(&self) -> bool {
            false
        }
        fn place(&self, _: &WebviewWindow, _: f64, _: f64) {}
        fn show_unfocused(&self, _: &WebviewWindow) {}
        fn hide(&self, _: &WebviewWindow) {}
        fn open_url(&self, _: &str) {}
        fn has_key(&self) -> bool {
            self.state().key.is_some()
        }
        fn read_key(&self) -> Option<String> {
            self.state().key.clone()
        }
        fn ask_key(&self) -> Option<String> {
            self.state().typed.clone()
        }
        fn confirm_remove_key(&self) -> bool {
            self.state().confirm
        }
        fn store_key(&self, key: &str) -> bool {
            let mut s = self.state();
            if s.store_ok {
                s.key = Some(key.into());
            }
            s.store_ok
        }
        fn delete_key(&self) -> bool {
            let mut s = self.state();
            if s.delete_ok {
                s.key = None;
            }
            s.delete_ok
        }
        fn capture(&self, _: bool) -> Option<Capture> {
            self.state().capture.clone()
        }
        fn valid(&self) -> bool {
            self.state().valid
        }
        fn clear(&self) {
            self.state().clears += 1;
        }
        fn copy(&self, text: &str) -> bool {
            let mut s = self.state();
            s.copied.push(text.into());
            s.copy_ok
        }
        fn replace(&self, text: &str) -> ReplaceOutcome {
            let mut s = self.state();
            s.replaced.push(text.into());
            s.replace
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
