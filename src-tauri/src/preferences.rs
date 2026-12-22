//! Preferences: what they hold, how they load, and how they change.
//!
//! Callers read with `read`/`get` and change with `update` (or `update_then`
//! when the change also has an effect outside the file, such as registering a
//! shortcut). Every change is read-modify-write under one lock, saved before it
//! takes effect, and rolled back if its effect fails. A file that cannot be read
//! is kept, never silently overwritten.

use crate::locks::Lock;
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};
use serde_json::Value;
use spellcraft_core::prompt::{self, Mode, Profile};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, OnceLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use ts_rs::TS;

/// Version 1 added this field and dropped `connected`, which is now read from
/// the keychain. Files without a version are version 0.
pub const VERSION: u32 = 1;

/// Key under which a destination override is stored in `Prefs::overrides`.
/// Uses `"{bundle}@{host}"` when a site host is known, otherwise `bundle`.
pub fn override_key(bundle: &str, host: &str) -> String {
    let bundle = bundle.trim();
    let host = host.trim();
    if bundle.is_empty() {
        String::new()
    } else if host.is_empty() {
        bundle.to_owned()
    } else {
        format!("{bundle}@{host}")
    }
}

/// The destination the user picked for an app (or app+site), remembered by override key.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, TS)]
pub struct Override {
    pub profile: Profile,
    #[serde(default)]
    pub app: String,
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

#[derive(Serialize, Deserialize, Clone, Debug, TS)]
#[serde(default)]
pub struct Prefs {
    #[serde(default)]
    pub version: u32,
    pub model: String,
    pub shortcut: String,
    /// Replaces the selected text with its rewrite, without opening the popup.
    pub replace_shortcut: String,
    pub floating: bool,
    pub onboarded: bool,
    /// Spellcraft has asked for accessibility access since it last had it.
    pub access_asked: bool,
    /// Ask the model for open questions after the rewrite.
    pub gaps: bool,
    /// Show the remaining OpenRouter balance whenever Settings opens.
    /// Off by default: the balance stays masked until the user asks for it.
    pub credits: bool,
    /// Background notes sent with every rewrite.
    pub spellbook: String,
    /// Background notes sent only for one destination.
    #[serde(deserialize_with = "lenient")]
    pub notes: BTreeMap<Profile, String>,
    /// The last mode picked for each destination.
    #[serde(deserialize_with = "lenient")]
    pub modes: BTreeMap<Profile, Mode>,
    /// Destinations the user chose for apps, by bundle id.
    #[serde(deserialize_with = "lenient")]
    pub overrides: BTreeMap<String, Override>,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            version: VERSION,
            model: "deepseek/deepseek-v4.1-flash-1214".into(),
            shortcut: crate::native::DEFAULT_SHORTCUT.into(),
            replace_shortcut: crate::native::DEFAULT_REPLACE_SHORTCUT.into(),
            floating: false,
            onboarded: false,
            access_asked: false,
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
    /// A remembered destination for the app (or app+site) wins over the built-in guess.
    /// Checks `bundle@host` first, then `bundle`, then `prompt::profile_for(bundle, host)`.
    pub fn profile_for(&self, bundle: &str, host: &str) -> Profile {
        if !bundle.is_empty() {
            if !host.is_empty() {
                let scoped = override_key(bundle, host);
                if let Some(o) = self.overrides.get(&scoped) {
                    return o.profile;
                }
            }
            if let Some(o) = self.overrides.get(bundle) {
                return o.profile;
            }
        }
        prompt::profile_for(bundle, host)
    }
    pub fn mode_for(&self, profile: Profile) -> Mode {
        self.modes
            .get(&profile)
            .copied()
            .unwrap_or_else(|| Mode::default_for(profile))
    }
    /// The global notes and this destination's notes, trimmed, non-empty ones joined.
    pub fn spellbook_for(&self, profile: Profile) -> String {
        let note = self.notes.get(&profile).map_or("", |n| n.trim());
        [self.spellbook.trim(), note]
            .into_iter()
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
    fn migrated(mut self) -> Self {
        if self.version > VERSION {
            log::warn!(
                "Preferences were saved by a newer Spellcraft (version {}); settings it added are dropped on the next save",
                self.version
            );
        }
        self.version = VERSION;
        self
    }
}

pub fn check_note(value: &str) -> Result<(), String> {
    if value.chars().count() > prompt::SPELLBOOK_LIMIT {
        return Err("Keep notes under 600 characters.".into());
    }
    Ok(())
}

pub fn check_model(value: &str) -> Result<(), String> {
    if value.len() > 160
        || !value.contains('/')
        || !value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_/.:".contains(c))
    {
        return Err("Use a provider/model identifier.".into());
    }
    Ok(())
}

/// How `load` went.
#[derive(Debug, PartialEq)]
pub enum Loaded {
    /// No file yet: defaults.
    Fresh,
    Read,
    /// The file did not parse. It was moved aside to this path and defaults loaded.
    Recovered(PathBuf),
    /// The file could not be read or moved aside. Defaults are in use, and
    /// saving is off so the file is not overwritten.
    Unreadable,
}

const NOT_READY: &str = "Spellcraft is still starting. Try again.";
const PROTECTED: &str =
    "Spellcraft couldn’t read its saved settings, so it won’t overwrite them. Check the log.";
const SAVE_FAILED: &str = "Could not save preferences.";

#[derive(Default)]
pub struct Preferences {
    path: OnceLock<PathBuf>,
    current: Mutex<Prefs>,
    protected: AtomicBool,
}

impl Preferences {
    /// Reads the file at `path` and saves there from now on. Call once.
    pub fn load(&self, path: PathBuf) -> Loaded {
        let (prefs, loaded) = match fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Prefs::default(), Loaded::Fresh),
            Err(e) => {
                log::error!("Could not read preferences: {e}");
                (Prefs::default(), Loaded::Unreadable)
            }
            Ok(raw) => match serde_json::from_slice::<Prefs>(&raw) {
                Ok(p) => (p.migrated(), Loaded::Read),
                Err(e) => {
                    log::error!("Preferences are damaged ({e}); keeping a copy and using defaults");
                    match set_aside(&path) {
                        Ok(backup) => (Prefs::default(), Loaded::Recovered(backup)),
                        Err(e) => {
                            log::error!("Could not keep a copy of the damaged preferences: {e}");
                            (Prefs::default(), Loaded::Unreadable)
                        }
                    }
                }
            },
        };
        self.protected
            .store(loaded == Loaded::Unreadable, Ordering::SeqCst);
        if self.path.set(path).is_err() {
            log::warn!("Preferences were loaded twice; keeping the first path");
        }
        *self.current.guard() = prefs;
        loaded
    }

    pub fn get(&self) -> Prefs {
        self.current.guard().clone()
    }

    pub fn read<T>(&self, f: impl FnOnce(&Prefs) -> T) -> T {
        f(&self.current.guard())
    }

    /// Changes preferences and saves them. Nothing changes if `change` or the save fails.
    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut Prefs) -> Result<T, String>,
    ) -> Result<T, String> {
        self.update_then(change, |_, _| Ok(()))
    }

    /// Like `update`, then runs `effect(old, new)` once the new preferences are
    /// saved. If the effect fails, the old preferences are saved again and kept.
    pub fn update_then<T>(
        &self,
        change: impl FnOnce(&mut Prefs) -> Result<T, String>,
        effect: impl FnOnce(&Prefs, &Prefs) -> Result<(), String>,
    ) -> Result<T, String> {
        let mut current = self.current.guard();
        let mut next = current.clone();
        let out = change(&mut next)?;
        self.save(&next)?;
        if let Err(e) = effect(&current, &next) {
            if let Err(restore) = self.save(&current) {
                log::error!("Could not restore preferences after a failed change: {restore}");
            }
            return Err(e);
        }
        *current = next;
        Ok(out)
    }

    /// Whether to ask for accessibility access now, given whether Spellcraft has
    /// it. True once, then false until access has been on and is lost again (an
    /// update can do that). Never true if the answer could not be saved.
    pub fn should_ask_access(&self, trusted: bool) -> bool {
        let asked = !trusted;
        if self.read(|p| p.access_asked) == asked {
            return false;
        }
        let saved = self.update(|p| {
            p.access_asked = asked;
            Ok(())
        });
        asked && saved.is_ok()
    }

    fn save(&self, prefs: &Prefs) -> Result<(), String> {
        if self.protected.load(Ordering::SeqCst) {
            return Err(PROTECTED.into());
        }
        let target = self.path.get().ok_or(NOT_READY)?;
        write_atomically(target, prefs).map_err(|e| {
            log::error!("Could not save preferences: {e}");
            SAVE_FAILED.into()
        })
    }
}

fn write_atomically(target: &Path, prefs: &Prefs) -> io::Result<()> {
    let tmp = target.with_extension("tmp");
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(&tmp, serde_json::to_vec(prefs)?)?;
    fs::rename(tmp, target)
}

/// Moves a damaged file to `preferences.json.damaged-<seconds>`, or copies it
/// there when it cannot be moved.
fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".damaged-{stamp}"));
    let backup = path.with_file_name(name);
    fs::rename(path, &backup).or_else(|_| fs::copy(path, &backup).map(|_| ()))?;
    Ok(backup)
}

#[cfg(test)]
pub fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "spellcraft-test-{}-{name}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_contain_no_prompt_or_credentials() {
        let p = serde_json::to_value(Prefs::default()).unwrap();
        let keys = [
            "version",
            "shortcut",
            "replace_shortcut",
            "model",
            "onboarded",
            "access_asked",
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
        assert_eq!(p["version"], VERSION);
        assert_eq!(p["gaps"], true);
        assert_eq!(p["credits"], false);
    }

    #[test]
    fn old_preferences_still_load() {
        let old = r#"{"model":"a/b","shortcut":"Alt+Space","floating":true,"connected":true,"onboarded":true}"#;
        let p: Prefs = serde_json::from_str(old).unwrap();
        assert_eq!(p.version, 0);
        assert_eq!(
            (p.model.as_str(), p.shortcut.as_str()),
            ("a/b", "Alt+Space")
        );
        assert_eq!(p.replace_shortcut, crate::native::DEFAULT_REPLACE_SHORTCUT);
        assert!(p.floating && p.onboarded && p.gaps && !p.credits);
        assert!(
            p.spellbook.is_empty()
                && p.notes.is_empty()
                && p.modes.is_empty()
                && p.overrides.is_empty()
        );
        let p = p.migrated();
        assert_eq!(p.version, VERSION);
        // `connected` is no longer stored.
        assert!(serde_json::to_value(&p).unwrap().get("connected").is_none());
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
    fn site_scoped_overrides_take_precedence_and_fall_back_to_bundle() {
        assert_eq!(
            override_key("com.google.Chrome", "chatgpt.com"),
            "com.google.Chrome@chatgpt.com"
        );
        assert_eq!(override_key("com.google.Chrome", ""), "com.google.Chrome");
        assert_eq!(override_key("", "chatgpt.com"), "");

        let mut p = Prefs::default();
        // Bundle-only override (backward-compatible v1 format) applies to any host.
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
        assert_eq!(
            p.profile_for("com.google.Chrome", "github.com"),
            Profile::Coding
        );

        // Site-scoped override wins for its host, while other hosts fall back to bundle.
        p.overrides.insert(
            override_key("com.google.Chrome", "chatgpt.com"),
            Override {
                profile: Profile::Human,
                app: "Google Chrome (chatgpt.com)".into(),
            },
        );
        assert_eq!(
            p.profile_for("com.google.Chrome", "chatgpt.com"),
            Profile::Human
        );
        assert_eq!(
            p.profile_for("com.google.Chrome", "github.com"),
            Profile::Coding
        );
        assert_eq!(p.profile_for("com.google.Chrome", ""), Profile::Coding);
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
    fn models_must_look_like_provider_ids() {
        assert!(check_model("anthropic/claude-sonnet-5.5").is_ok());
        assert!(check_model("openrouter/auto:free").is_ok());
        assert!(check_model("no-slash").is_err());
        assert!(check_model("a/b c").is_err());
        assert!(check_model(&format!("a/{}", "x".repeat(160))).is_err());
    }

    #[test]
    fn a_damaged_file_is_kept_and_defaults_load() {
        let dir = temp_dir("damaged");
        let path = dir.join("preferences.json");
        fs::write(&path, b"{not json").unwrap();
        let prefs = Preferences::default();
        let Loaded::Recovered(backup) = prefs.load(path.clone()) else {
            panic!("expected a recovered load");
        };
        assert_eq!(fs::read(&backup).unwrap(), b"{not json");
        assert!(!path.exists());
        assert_eq!(prefs.get().model, Prefs::default().model);
        // Saving works again, into a fresh file.
        prefs
            .update(|p| {
                p.gaps = false;
                Ok(())
            })
            .unwrap();
        let saved: Prefs = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(!saved.gaps);
        assert_eq!(saved.version, VERSION);
    }

    #[test]
    fn missing_and_existing_files_load() {
        let dir = temp_dir("load");
        let path = dir.join("preferences.json");
        assert_eq!(Preferences::default().load(path.clone()), Loaded::Fresh);
        fs::write(&path, br#"{"model":"a/b","connected":true}"#).unwrap();
        let prefs = Preferences::default();
        assert_eq!(prefs.load(path), Loaded::Read);
        assert_eq!(
            prefs.read(|p| (p.model.clone(), p.version)),
            ("a/b".into(), VERSION)
        );
    }

    #[test]
    fn changes_are_saved_before_they_take_effect_and_rolled_back_on_failure() {
        let dir = temp_dir("rollback");
        let path = dir.join("preferences.json");
        let prefs = Preferences::default();
        prefs.load(path.clone());
        prefs
            .update(|p| {
                p.shortcut = "Alt+Space".into();
                Ok(())
            })
            .unwrap();

        // The effect sees the new value already on disk.
        let on_disk =
            |path: &Path| -> Prefs { serde_json::from_slice(&fs::read(path).unwrap()).unwrap() };
        let result = prefs.update_then(
            |p| {
                p.shortcut = "Alt+K".into();
                Ok(())
            },
            |old, new| {
                assert_eq!(on_disk(&path).shortcut, "Alt+K");
                assert_eq!(
                    (old.shortcut.as_str(), new.shortcut.as_str()),
                    ("Alt+Space", "Alt+K")
                );
                Err("That shortcut is unavailable. Try another.".into())
            },
        );
        assert!(result.is_err());
        assert_eq!(prefs.get().shortcut, "Alt+Space");
        assert_eq!(on_disk(&path).shortcut, "Alt+Space");

        // A rejected change touches nothing.
        let before = fs::read(&path).unwrap();
        assert!(prefs
            .update(|p| {
                p.model = "x/y".into();
                Err::<(), _>("nope".into())
            })
            .is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_ne!(prefs.get().model, "x/y");
    }

    #[test]
    fn access_is_asked_for_once_until_it_is_granted_and_lost() {
        let path = temp_dir("access").join("preferences.json");
        let prefs = Preferences::default();
        // Without a place to remember the answer, do not ask.
        assert!(!prefs.should_ask_access(false));
        prefs.load(path.clone());
        assert!(prefs.should_ask_access(false));
        assert!(!prefs.should_ask_access(false));
        // Still remembered after a relaunch.
        let prefs = Preferences::default();
        prefs.load(path);
        assert!(!prefs.should_ask_access(false));
        // Granted, then dropped by macOS: ask once more.
        assert!(!prefs.should_ask_access(true));
        assert!(prefs.should_ask_access(false));
        assert!(!prefs.should_ask_access(false));
    }

    #[test]
    fn a_failed_save_keeps_the_old_preferences() {
        let dir = temp_dir("readonly");
        let prefs = Preferences::default();
        assert_eq!(
            prefs.load(dir.join("config/preferences.json")),
            Loaded::Fresh
        );
        // The config "directory" becomes a file, so the save cannot succeed.
        fs::write(dir.join("config"), b"").unwrap();
        assert_eq!(
            prefs.update(|p| {
                p.gaps = false;
                Ok(())
            }),
            Err(SAVE_FAILED.to_string())
        );
        assert!(prefs.get().gaps);
    }

    #[test]
    fn an_unreadable_file_is_never_overwritten() {
        let dir = temp_dir("unreadable");
        // A directory at the target path fails `fs::read` with a non-NotFound
        // error on both Unix (EISDIR) and Windows (ERROR_ACCESS_DENIED), just
        // like an unreadable file with restricted permissions.
        let path = dir.join("preferences.json");
        fs::create_dir(&path).unwrap();
        let sentinel = path.join("keep");
        fs::write(&sentinel, b"keep me").unwrap();
        let prefs = Preferences::default();
        assert_eq!(prefs.load(path.clone()), Loaded::Unreadable);
        assert_eq!(
            prefs.update(|p| {
                p.gaps = false;
                Ok(())
            }),
            Err(PROTECTED.to_string())
        );
        assert!(path.is_dir());
        assert_eq!(fs::read(&sentinel).unwrap(), b"keep me");
    }

    #[test]
    fn saving_waits_for_a_path() {
        assert_eq!(
            Preferences::default().update(|p| {
                p.gaps = false;
                Ok(())
            }),
            Err(NOT_READY.to_string())
        );
    }
}
