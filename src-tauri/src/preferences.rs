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
use spellcraft_core::prompt::{self, DataPolicy, Mode, Profile};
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

/// Maximum number of saved projects.
pub const MAX_PROJECTS: usize = 20;
/// Maximum character length of a project name.
pub const PROJECT_NAME_LIMIT: usize = 40;

/// Days since 1970-01-01 UTC.
pub fn today_utc() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 86_400) as u32)
}

/// A named project whose notes apply only when it is selected.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, TS)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub notes: String,
    /// Days since 1970-01-01 UTC when these notes were last reviewed.
    #[serde(default)]
    pub reviewed: u32,
}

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
    /// Named project notes; at most one is active at a time.
    #[serde(default)]
    pub projects: Vec<Project>,
    /// Id of the active project; empty (or unknown) means none.
    #[serde(default)]
    pub active_project: String,
    /// OpenRouter provider data handling requirement.
    #[serde(default)]
    pub data_policy: DataPolicy,
    /// Look for a new version once a day.
    pub update_checks: bool,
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
            projects: Vec::new(),
            active_project: String::new(),
            data_policy: DataPolicy::NoCollection,
            update_checks: true,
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
    /// The active project if its id exists; an unknown id counts as none.
    pub fn active_project_entry(&self) -> Option<&Project> {
        if self.active_project.is_empty() {
            return None;
        }
        self.projects.iter().find(|p| p.id == self.active_project)
    }
    /// The active project id, or empty when none is selected or the saved id is unknown.
    pub fn active_project_id(&self) -> &str {
        self.active_project_entry().map_or("", |p| p.id.as_str())
    }
    /// Global notes, active project notes, and this destination's notes, trimmed and joined.
    pub fn spellbook_for(&self, profile: Profile) -> String {
        let project = self.active_project_entry().map_or("", |p| p.notes.trim());
        let note = self.notes.get(&profile).map_or("", |n| n.trim());
        [self.spellbook.trim(), project, note]
            .into_iter()
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn add_project(&mut self, name: &str, today: u32) -> Result<(), String> {
        if self.projects.len() >= MAX_PROJECTS {
            return Err("You can save up to 20 projects.".into());
        }
        let name = check_project_name(name)?;
        check_project_unique(&self.projects, &name, None)?;
        let id = new_project_id(&self.projects);
        self.projects.push(Project {
            id,
            name,
            notes: String::new(),
            reviewed: today,
        });
        Ok(())
    }
    pub fn save_project(
        &mut self,
        id: &str,
        name: &str,
        notes: String,
        today: u32,
    ) -> Result<(), String> {
        let id = id.trim();
        let name = check_project_name(name)?;
        check_note(&notes)?;
        check_project_unique(&self.projects, &name, Some(id))?;
        let Some(project) = self.projects.iter_mut().find(|p| p.id == id) else {
            return Err("Project not found.".into());
        };
        project.name = name;
        project.notes = notes;
        project.reviewed = today;
        Ok(())
    }
    pub fn mark_project_reviewed(&mut self, id: &str, today: u32) -> Result<(), String> {
        let id = id.trim();
        let Some(project) = self.projects.iter_mut().find(|p| p.id == id) else {
            return Err("Project not found.".into());
        };
        project.reviewed = today;
        Ok(())
    }
    pub fn remove_project(&mut self, id: &str) {
        let id = id.trim();
        self.projects.retain(|p| p.id != id);
        if self.active_project == id {
            self.active_project.clear();
        }
    }
    pub fn use_project(&mut self, id: &str) -> Result<(), String> {
        let id = id.trim();
        if id.is_empty() {
            self.active_project.clear();
            return Ok(());
        }
        if !self.projects.iter().any(|p| p.id == id) {
            return Err("Project not found.".into());
        }
        self.active_project = id.to_owned();
        Ok(())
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

pub fn check_project_name(value: &str) -> Result<String, String> {
    let name = value.trim();
    let len = name.chars().count();
    if len == 0 || len > PROJECT_NAME_LIMIT {
        return Err("Project names must be 1 to 40 characters.".into());
    }
    Ok(name.to_owned())
}

fn check_project_unique(
    projects: &[Project],
    name: &str,
    ignore_id: Option<&str>,
) -> Result<(), String> {
    let wanted = name.to_lowercase();
    let exists = projects
        .iter()
        .any(|p| ignore_id != Some(p.id.as_str()) && p.name.to_lowercase() == wanted);
    if exists {
        return Err("A project with that name already exists.".into());
    }
    Ok(())
}

fn new_project_id(existing: &[Project]) -> String {
    let mut stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    loop {
        let candidate = format!("p-{stamp:x}");
        if !existing.iter().any(|p| p.id == candidate) {
            return candidate;
        }
        stamp = stamp.wrapping_add(1);
    }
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
            "projects",
            "active_project",
            "data_policy",
            "update_checks",
        ];
        assert_eq!(p.as_object().unwrap().len(), keys.len());
        for k in keys {
            assert!(p.get(k).is_some())
        }
        assert_eq!(p["version"], VERSION);
        assert_eq!(p["gaps"], true);
        assert_eq!(p["credits"], false);
        assert_eq!(p["projects"], serde_json::json!([]));
        assert_eq!(p["active_project"], "");
        assert_eq!(p["data_policy"], "no_collection");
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
                && p.projects.is_empty()
                && p.active_project.is_empty()
                && p.data_policy == DataPolicy::NoCollection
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
    fn projects_enforce_limits_join_notes_and_handle_unknown_active() {
        let mut p = Prefs {
            spellbook: "Global note.".into(),
            active_project: "missing".into(),
            ..Default::default()
        };
        p.notes.insert(Profile::Coding, "Coding note.".into());
        assert_eq!(p.active_project_id(), "");
        assert_eq!(
            p.spellbook_for(Profile::Coding),
            "Global note.\nCoding note."
        );

        p.add_project(" Alpha ", 20_000).unwrap();
        let id = p.projects[0].id.clone();
        assert_eq!(p.projects[0].name, "Alpha");
        assert_eq!(p.projects[0].reviewed, 20_000);
        assert!(p.add_project("alpha", 20_001).is_err());
        assert!(p.add_project("   ", 20_001).is_err());
        assert!(p.add_project(&"é".repeat(41), 20_001).is_err());
        assert!(p.add_project(&"é".repeat(40), 20_001).is_ok());

        p.save_project(&id, "Alpha 2", "Project note.".into(), 20_010)
            .unwrap();
        assert_eq!(p.projects[0].name, "Alpha 2");
        assert_eq!(p.projects[0].reviewed, 20_010);
        assert!(p
            .save_project(&id, "Alpha 2", "x".repeat(601), 20_011)
            .is_err());
        assert!(p
            .save_project("missing", "Other", "".into(), 20_011)
            .is_err());

        assert!(p.use_project("missing").is_err());
        p.use_project(&id).unwrap();
        assert_eq!(p.active_project_id(), id);
        assert_eq!(
            p.spellbook_for(Profile::Coding),
            "Global note.\nProject note.\nCoding note."
        );

        p.mark_project_reviewed(&id, 20_099).unwrap();
        assert_eq!(p.projects[0].reviewed, 20_099);
        assert!(p.mark_project_reviewed("missing", 20_099).is_err());

        p.remove_project(&id);
        assert!(p.active_project.is_empty());
        assert_eq!(p.projects.len(), 1);

        // Max 20 projects.
        for i in 1..MAX_PROJECTS {
            p.add_project(&format!("P{i}"), 20_000).unwrap();
        }
        assert_eq!(p.projects.len(), MAX_PROJECTS);
        assert!(p.add_project("Overflow", 20_000).is_err());

        // Data policy round-trips in snake_case.
        p.data_policy = DataPolicy::ZeroRetention;
        let json = serde_json::to_value(&p).unwrap();
        assert_eq!(json["data_policy"], "zero_retention");
        let back: Prefs = serde_json::from_value(json).unwrap();
        assert_eq!(back.data_policy, DataPolicy::ZeroRetention);
        assert_eq!(back.projects.len(), MAX_PROJECTS);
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
