//! The OpenRouter key: validation and the add/remove flows. The platform
//! supplies only the dialogs and the keychain (`Desktop`); the rules live here
//! once for every platform. The key never reaches the webview.

use crate::desktop::Desktop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyChange {
    /// The user cancelled the dialog.
    Unchanged,
    Saved,
    Removed,
}

pub const INVALID_KEY: &str = "Enter a valid OpenRouter API key beginning with sk-or-.";
pub const KEY_FAILED: &str = "Could not update the saved key.";

/// OpenRouter keys start with `sk-or-` and contain no whitespace.
pub fn valid_key(key: &str) -> bool {
    key.starts_with("sk-or-") && key.len() >= 15 && !key.contains(char::is_whitespace)
}

/// Asks for a key in the native dialog and saves it if valid.
pub fn add_key(desktop: &dyn Desktop) -> Result<KeyChange, &'static str> {
    let Some(typed) = desktop.ask_key() else {
        return Ok(KeyChange::Unchanged);
    };
    let key = typed.trim();
    if !valid_key(key) {
        return Err(INVALID_KEY);
    }
    if !desktop.store_key(key) {
        log::error!("Could not save the OpenRouter key");
        return Err(KEY_FAILED);
    }
    Ok(KeyChange::Saved)
}

/// Removes the key after the user confirms.
pub fn remove_key(desktop: &dyn Desktop) -> Result<KeyChange, &'static str> {
    if !desktop.confirm_remove_key() {
        return Ok(KeyChange::Unchanged);
    }
    if !desktop.delete_key() {
        log::error!("Could not remove the OpenRouter key");
        return Err(KEY_FAILED);
    }
    Ok(KeyChange::Removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::fake::FakeDesktop;

    #[test]
    fn keys_are_validated_before_saving() {
        assert!(valid_key("sk-or-v1-abcdef123"));
        assert!(!valid_key("sk-or-short"));
        assert!(!valid_key("sk-ant-abcdef1234567"));
        assert!(!valid_key("sk-or-v1 abcdef123"));

        let d = FakeDesktop::new(|s| {
            s.key = None;
            s.typed = Some("  sk-or-v1-abcdef123 \n".into());
        });
        assert_eq!(add_key(&*d), Ok(KeyChange::Saved));
        assert_eq!(d.read_key().as_deref(), Some("sk-or-v1-abcdef123"));

        d.state().typed = Some("not a key".into());
        assert_eq!(add_key(&*d), Err(INVALID_KEY));
        assert_eq!(d.read_key().as_deref(), Some("sk-or-v1-abcdef123"));

        d.state().typed = None;
        assert_eq!(add_key(&*d), Ok(KeyChange::Unchanged));

        d.state().typed = Some("sk-or-v1-abcdef999".into());
        d.state().store_ok = false;
        assert_eq!(add_key(&*d), Err(KEY_FAILED));
    }

    #[test]
    fn removing_needs_confirmation() {
        let d = FakeDesktop::new(|_| ());
        assert_eq!(remove_key(&*d), Ok(KeyChange::Unchanged));
        assert!(d.has_key());
        d.state().confirm = true;
        assert_eq!(remove_key(&*d), Ok(KeyChange::Removed));
        assert!(!d.has_key());
        d.state().delete_ok = false;
        assert_eq!(remove_key(&*d), Err(KEY_FAILED));
    }
}
